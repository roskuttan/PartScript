//! Rounds and bevels at the corners of flat shapes, and shapes that are grown or pulled in.
//! Exact for straight and round sides: a round is an arc, and an arc stays one.
use crate::diag::{below, num};
use crate::flat::{Loop, NEAR, Side, bounds, combine, free, gather, length, meet, neighbours, point, rough, round, share, tidy};
use crate::kernel::{BoolOp, Seg2};
use crate::shape::{Bad, bad, reversed, seg_ends, show, signed_area};
use kern_math::{Point2, Vec2};
use std::f64::consts::PI;

/// Sides that turn less than this into the next one go on smoothly, as at the edges of a body.
const SMOOTH: f64 = 1e-3;
/// The direction of a free-form side is known only about.
const SMOOTH_FREE: f64 = 0.05;
/// A sharp corner reaches at most this many times as far out as the sides next to it.
const SHARPEST: f64 = 10.0;

/// Where a side of a loop ends and the side `side` starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub of: usize,
    pub side: usize,
    pub at: Point2,
    /// In radians, positive to the left, where the material is: an outside corner.
    pub turn: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cut { Round(f64), Bevel(f64) }

impl Cut {
    fn size(self) -> f64 { match self { Cut::Round(x) | Cut::Bevel(x) => x } }
    fn name(self) -> &'static str { match self { Cut::Round(_) => "r", Cut::Bevel(_) => "d" } }
    fn with(self, x: f64) -> Self { match self { Cut::Round(_) => Cut::Round(x), Cut::Bevel(_) => Cut::Bevel(x) } }
}

/// The directions in which a side starts and ends.
pub fn headings(s: &Seg2) -> Option<(Vec2, Vec2)> {
    match s {
        Seg2::Line { a, b } => { let d = (*b - *a).normalized()?; Some((d, d)) }
        Seg2::Arc { a, b, center, ccw } => {
            let at = |p: Point2| { let d = (p - *center).normalized()?.perp(); Some(if *ccw { d } else { -d }) };
            Some((at(*a)?, at(*b)?))
        }
        Seg2::Spline(_) => { let p = rough(s); let n = p.len(); Some(((p[1] - p[0]).normalized()?, (p[n - 1] - p[n - 2]).normalized()?)) }
        Seg2::Circle { .. } | Seg2::Ellipse { .. } => None,
    }
}

/// All corners, in the order of the loops and their sides.
pub fn corners(loops: &[Loop]) -> Vec<Corner> {
    let mut out = vec![];
    for (of, l) in loops.iter().enumerate() {
        for side in 0..l.len() {
            let (before, after) = (&l[(side + l.len() - 1) % l.len()], &l[side]);
            let (Some((_, u)), Some((v, _)), Some((at, _))) = (headings(before), headings(after), seg_ends(after)) else { continue };
            let mut turn = u.cross(v).atan2(u.dot(v));
            if PI - turn.abs() < SMOOTH {
                // The outline turns back on itself. Which way shows a little further on.
                let step = 0.01 * length(before).min(length(after));
                let (p, q) = (point(before, 1.0 - step / length(before)), point(after, step / length(after)));
                turn = PI.copysign(u.cross(q - p));
            }
            if turn.abs() >= if free(before) || free(after) { SMOOTH_FREE } else { SMOOTH } { out.push(Corner { of, side, at, turn }); }
        }
    }
    out
}

/// The points at one distance from a side, as if it went on for ever.
#[derive(Clone, Copy, Debug)]
enum Track { Line(Point2, Vec2), Circle(Point2, f64) }

/// The track at the distance `h` to the left. `None` if it would pass the centre of an arc.
fn track(s: &Seg2, h: f64) -> Option<Track> {
    match (s, round(s)) {
        (_, Some((c, r, _, turn))) => { let r = if turn > 0.0 { r - h } else { r + h }; (r > NEAR).then_some(Track::Circle(c, r)) }
        (Seg2::Line { a, b }, _) => { let u = (*b - *a).normalized()?; Some(Track::Line(*a + u.perp() * h, u)) }
        _ => None,
    }
}

fn crossings(a: Track, b: Track) -> Vec<Point2> {
    // Half the distance between two crossings, from its square. Two that touch have one.
    let half = |k: f64, size: f64| if k < -1e-9 * size * size { None } else { Some(k.max(0.0).sqrt()) };
    match (a, b) {
        (Track::Line(p, u), Track::Line(q, w)) => { let d = u.cross(w); if d.abs() < 1e-12 { vec![] } else { vec![p + u * ((q - p).cross(w) / d)] } }
        (Track::Line(p, u), Track::Circle(c, r)) | (Track::Circle(c, r), Track::Line(p, u)) => {
            let foot = p + u * (c - p).dot(u);
            let h = foot.dist(c);
            half((r - h) * (r + h), r).map_or(vec![], |k| vec![foot - u * k, foot + u * k])
        }
        (Track::Circle(c, r), Track::Circle(k, s)) => {
            let d = c.dist(k);
            if d < NEAR { return vec![]; }
            let u = (k - c) / d;
            let x = (d * d + (r - s) * (r + s)) / (2.0 * d);
            half((r - x) * (r + x), r).map_or(vec![], |h| vec![c + u * x - u.perp() * h, c + u * x + u.perp() * h])
        }
    }
}

/// The new side at a corner, and how much of the sides before and after it is left.
struct New { seg: Seg2, ends: f64, starts: f64 }

/// The circle that touches both sides, on the inside of the turn, nearest to the corner.
fn rounded(before: &Seg2, after: &Seg2, left: bool, r: f64) -> Option<New> {
    let h = if left { r } else { -r };
    // The nearest point of a side to the centre.
    let touch = |s: &Seg2, p: Point2| match (s, round(s)) {
        (_, Some((c, r, ..))) => Some(c + (p - c).normalized()? * r),
        (Seg2::Line { a, b }, _) => { let u = (*b - *a).normalized()?; Some(*a + u * (p - *a).dot(u)) }
        _ => None,
    };
    let (l, m) = (length(before), length(after));
    let fits = |t: f64, len: f64| t * len > -NEAR && (t - 1.0) * len < NEAR;
    crossings(track(before, h)?, track(after, h)?).into_iter().filter_map(|center| {
        let (a, b) = (touch(before, center)?, touch(after, center)?);
        let (ends, starts) = (share(before, a), share(after, b));
        (fits(ends, l) && fits(starts, m)).then_some(New { seg: Seg2::Arc { a, b, center, ccw: left }, ends, starts })
    }).min_by(|x, y| ((1.0 - x.ends) * l + x.starts * m).total_cmp(&((1.0 - y.ends) * l + y.starts * m)))
}

/// A straight side between the points that are `d` away from the corner.
fn beveled(before: &Seg2, after: &Seg2, d: f64) -> Option<New> {
    // How much of a side lies within that distance from one of its ends.
    let near = |s: &Seg2| {
        let t = match round(s) { Some((_, r, _, turn)) => { if d > 2.0 * r { return None; } 2.0 * (d / (2.0 * r)).asin() / turn.abs() } None => d / length(s) };
        ((t - 1.0) * length(s) < NEAR).then_some(t.min(1.0))
    };
    let (ends, starts) = (1.0 - near(before)?, near(after)?);
    let (a, b) = (point(before, ends), point(after, starts));
    (a.dist(b) > NEAR).then_some(New { seg: Seg2::Line { a, b }, ends, starts })
}

/// A size that does not fit, and where.
enum Miss { TooLarge(String), Other(Bad) }

fn cut(loops: &[Loop], chosen: &[Corner], how: Cut) -> Result<Vec<Loop>, Miss> {
    let size = format!("{}={}", how.name(), num(how.size()));
    let large = |c: &Corner| Miss::TooLarge(format!("{size} is too large for the corner at {}", show(c.at)));
    let mut out: Vec<Loop> = vec![];
    // The new sides: which loop, and where in it.
    let mut fresh: Vec<(usize, usize, Corner)> = vec![];
    for (of, l) in loops.iter().enumerate() {
        let own = &chosen[chosen.partition_point(|c| c.of < of)..chosen.partition_point(|c| c.of <= of)];
        if own.is_empty() { out.push(l.clone()); continue; }
        let n = l.len();
        let mut new: Vec<Option<(New, Corner)>> = (0..n).map(|_| None).collect();
        for c in own {
            let (before, after) = (&l[(c.side + n - 1) % n], &l[c.side]);
            if free(before) || free(after) { return Err(Miss::Other((format!("the corner at {} has a free-form side, which cannot be cut to length", show(c.at)), "extrude first and work on that edge of the body, or select only the other corners".into()))); }
            let side = match how { Cut::Round(r) => rounded(before, after, c.turn > 0.0, r), Cut::Bevel(d) => beveled(before, after, d) };
            new[c.side] = Some((side.ok_or_else(|| large(c))?, *c));
        }
        let mut sides: Loop = vec![];
        for i in 0..n {
            let s = &l[i];
            let next = &new[(i + 1) % n];
            if let Some((x, c)) = &new[i] { fresh.push((of, sides.len(), *c)); sides.push(x.seg.clone()); }
            if new[i].is_none() && next.is_none() { sides.push(s.clone()); continue; }
            let (from, to) = (new[i].as_ref().map_or(0.0, |x| x.0.starts), next.as_ref().map_or(1.0, |x| x.0.ends));
            let left = (to - from) * length(s);
            if left < -NEAR { return Err(Miss::TooLarge(format!("{size} is too large for the {} long side", num(length(s))))); }
            // Used up: the new sides meet.
            if left < NEAR { continue; }
            let Some((mut p, mut q)) = seg_ends(s) else { continue };
            if let Some((x, _)) = &new[i] && let Some(e) = seg_ends(&x.seg) { p = e.1; }
            if let Some((x, _)) = next && let Some(e) = seg_ends(&x.seg) { q = e.0; }
            sides.push(match s { Seg2::Arc { center, ccw, .. } => Seg2::Arc { a: p, b: q, center: *center, ccw: *ccw }, _ => Seg2::Line { a: p, b: q } });
        }
        // Sides must share their end points exactly.
        let k = sides.len();
        for i in 0..k {
            let Some((start, _)) = seg_ends(&sides[(i + 1) % k]) else { continue };
            if let Seg2::Line { b, .. } | Seg2::Arc { b, .. } = &mut sides[i] { *b = start; }
        }
        out.push(sides);
    }
    crossed(&out, &fresh, &size)?;
    Ok(out.into_iter().enumerate().map(|(of, l)| if fresh.iter().any(|f| f.0 == of) { tidy(l) } else { l }).collect())
}

/// An error if a new side runs into another one.
fn crossed(loops: &[Loop], fresh: &[(usize, usize, Corner)], size: &str) -> Result<(), Miss> {
    let side = |of: usize, seg| Side { seg, of, bounds: bounds(seg) };
    let new: Vec<Side> = fresh.iter().map(|(of, i, _)| side(*of, &loops[*of][*i])).collect();
    let all: Vec<Side> = loops.iter().enumerate().flat_map(|(of, l)| l.iter().map(move |s| side(of, s))).collect();
    let first: Vec<usize> = loops.iter().scan(0, |n, l| { let k = *n; *n += l.len(); Some(k) }).collect();
    for (x, y) in neighbours(&new, &all).map_err(Miss::Other)? {
        let (of, i, corner) = &fresh[x];
        if y == first[*of] + i { continue; }
        // The sides next to it share its ends.
        let ends = seg_ends(new[x].seg);
        let shared = |p: Point2| all[y].of == *of && ends.zip(seg_ends(all[y].seg)).is_some_and(|((a, b), (c, d))| (p.dist(a) < NEAR && a == d) || (p.dist(b) < NEAR && b == c));
        let hit = if free(all[y].seg) { crate::flat::touches(new[x].seg, all[y].seg) } else { meet(new[x].seg, all[y].seg).into_iter().any(|p| !shared(p)) };
        if hit { return Err(Miss::TooLarge(format!("{size} at the corner {} runs into another side", show(corner.at)))); }
    }
    Ok(())
}

/// Cuts the chosen corners of several shapes, each given by its loops. The loops keep their order.
pub fn cut_all(shapes: &[Vec<Loop>], chosen: &[Vec<Corner>], how: Cut) -> Result<Vec<Vec<Loop>>, Bad> {
    let all = |how: Cut| shapes.iter().zip(chosen).map(|(l, c)| cut(l, c, how)).collect::<Result<Vec<_>, Miss>>();
    match all(how) {
        Ok(v) => Ok(v),
        Err(Miss::Other(e)) => Err(e),
        Err(Miss::TooLarge(why)) => {
            let (mut lo, mut hi) = (0.0, how.size());
            while hi - lo > 1e-6 * hi.max(1.0) { let m = 0.5 * (lo + hi); if all(how.with(m)).is_ok() { lo = m; } else { hi = m; } }
            // A round number just above it, where a side is used up, may fit as well.
            let most = Some(below(lo + 2.0 * NEAR)).filter(|x| all(how.with(*x)).is_ok()).unwrap_or(below(lo));
            bad(why, if most > 0.0 { format!("use {} of at most {}", how.name(), num(most)) } else { "leave this corner out".into() })
        }
    }
}

fn turned_left(l: Loop) -> Loop { if signed_area(&l) < 0.0 { reversed(&l) } else { l } }

/// What a side covers when it moves by `d` to the right.
fn strip(s: &Seg2, d: f64) -> Vec<Loop> {
    let Some((c, r, _, turn)) = round(s) else {
        let (Some((a, b)), Some((u, _))) = (seg_ends(s), headings(s)) else { return vec![] };
        let n = -u.perp() * d;
        let p = [a, b, b + n, a + n];
        return vec![turned_left((0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect())];
    };
    let far = r + d.copysign(d * turn);
    let Some((a, b)) = seg_ends(s) else {
        let ring = |r: f64, ccw: bool| vec![Seg2::Circle { center: c, r, ccw }];
        return if far > NEAR { vec![ring(r.max(far), true), ring(r.min(far), false)] } else { vec![ring(r, true)] };
    };
    if far <= NEAR { return vec![turned_left(vec![s.clone(), Seg2::Line { a: b, b: c }, Seg2::Line { a: c, b: a }])]; }
    let (p, q) = (c + (a - c) * (far / r), c + (b - c) * (far / r));
    vec![turned_left(vec![s.clone(), Seg2::Line { a: b, b: q }, Seg2::Arc { a: q, b: p, center: c, ccw: turn < 0.0 }, Seg2::Line { a: p, b: a }])]
}

/// What is missing between two strips at a corner that opens up: the moved sides go on until they
/// meet, or an arc closes the gap if that is too far away.
fn wedge(before: &Seg2, after: &Seg2, c: &Corner, d: f64) -> Option<Loop> {
    let (u, v) = (headings(before)?.1, headings(after)?.0);
    let (p, q) = (c.at - u.perp() * d, c.at - v.perp() * d);
    let (s, t) = (track(before, -d).unwrap_or(Track::Line(p, u)), track(after, -d).unwrap_or(Track::Line(q, v)));
    // How far it is from `a` to `b` on a track, in its direction. Only the next half turn counts.
    let way = |t: Track, side: &Seg2, a: Point2, b: Point2| match t {
        Track::Line(_, u) => (b - a).dot(u),
        Track::Circle(k, r) => { let (x, y) = (a - k, b - k); r * x.cross(y).atan2(x.dot(y)) * round(side).map_or(1.0, |s| s.3.signum()) }
    };
    let go = |t: Track, side: &Seg2, a: Point2, b: Point2| match t {
        Track::Line(..) => Seg2::Line { a, b },
        Track::Circle(center, _) => Seg2::Arc { a, b, center, ccw: round(side).is_some_and(|s| s.3 > 0.0) },
    };
    let meeting = crossings(s, t).into_iter().map(|m| (m, way(s, before, p, m), way(t, after, m, q)))
        .filter(|(m, x, y)| *x > 0.0 && *y > 0.0 && m.dist(c.at) <= SHARPEST * d.abs()).min_by(|a, b| (a.1 + a.2).total_cmp(&(b.1 + b.2)));
    let edge = match meeting {
        Some((m, x, y)) => { if x < NEAR || y < NEAR { return None; } vec![go(s, before, p, m), go(t, after, m, q)] }
        None => { if p.dist(q) < NEAR { return None; } vec![Seg2::Arc { a: p, b: q, center: c.at, ccw: c.turn > 0.0 }] }
    };
    Some(turned_left([vec![Seg2::Line { a: c.at, b: p }], edge, vec![Seg2::Line { a: q, b: c.at }]].concat()))
}

/// A shape grown by `d`, or pulled in if it is negative. Sharp corners stay sharp.
pub fn offset(loops: &[Loop], d: f64) -> Result<Vec<Loop>, Bad> {
    if loops.iter().flatten().any(free) { return bad("a free-form side has no exact offset", "draw it with arcs, or extrude the shape and use .offset on the body"); }
    let all = corners(loops);
    let mut strips: Vec<Vec<Loop>> = vec![];
    for (of, l) in loops.iter().enumerate() {
        let mut own = all[all.partition_point(|c| c.of < of)..all.partition_point(|c| c.of <= of)].iter().peekable();
        for (i, s) in l.iter().enumerate() {
            if let Some(c) = own.next_if(|c| c.side == i) && (c.turn > 0.0) == (d > 0.0) { strips.extend(wedge(&l[(i + l.len() - 1) % l.len()], s, c, d).map(|w| vec![w])); }
            strips.push(strip(s, d));
        }
    }
    let moved = gather(strips)?;
    Ok(combine(loops, &moved, if d > 0.0 { BoolOp::Union } else { BoolOp::Difference })?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::Flat;
    use crate::shape::{self, Elem};
    use kern_math::Vec3;

    fn rect(w: f64, h: f64, r: f64) -> Vec<Loop> { vec![shape::rect(w, h, r).unwrap().outer] }
    fn circle(x: f64, y: f64, r: f64) -> Vec<Loop> { vec![vec![Seg2::Circle { center: Vec2::new(x, y), r, ccw: true }]] }
    fn poly(p: &[[f64; 2]]) -> Vec<Loop> { vec![shape::poly(&p.iter().map(|p| Elem::Point(Vec3::new(p[0], p[1], 0.0))).collect::<Vec<_>>(), 0.0).unwrap().outer] }
    fn area(l: &[Loop]) -> f64 { l.iter().map(|l| signed_area(l)).sum() }
    fn cut(l: &[Loop], how: Cut) -> Result<Vec<Loop>, Bad> { cut_all(&[l.to_vec()], &[corners(l)], how).map(|mut v| v.remove(0)) }
    fn near(a: f64, b: f64) { assert!((a - b).abs() < 1e-9 * b.abs().max(1.0), "{a} is not {b}"); }
    fn minus(a: &[Loop], b: &[Loop]) -> Vec<Loop> { combine(a, b, BoolOp::Difference).unwrap().0 }

    #[test]
    fn rounds_and_bevels_match_formulas() {
        let l = poly(&[[0., 0.], [20., 0.], [20., 10.], [8., 10.], [8., 16.], [0., 16.]]);
        let full = 20.0 * 10.0 + 8.0 * 6.0;
        assert_eq!(corners(&l).iter().map(|c| c.turn.signum() as i32).sum::<i32>(), 4);
        // Five outside corners lose what the one inside corner gains.
        near(area(&cut(&l, Cut::Round(2.0)).unwrap()), full - 4.0 * (4.0 - PI) * 4.0 / 4.0);
        near(area(&cut(&l, Cut::Bevel(2.0)).unwrap()), full - 4.0 * 2.0);
        // Rounds that use up a side meet, and those with one centre are one circle.
        assert!(matches!(&cut(&rect(10., 10., 0.), Cut::Round(5.0)).unwrap()[0][..], [Seg2::Circle { r, .. }] if (r - 5.0).abs() < 1e-12));
        let slot = cut(&rect(20., 10., 0.), Cut::Round(5.0)).unwrap();
        assert_eq!(slot[0].len(), 4);
        near(area(&slot), 100.0 + 25.0 * PI);
        // A half disc: the round touches the arc from inside. Its centre is at height 1 and 9 from the middle.
        let half = minus(&circle(0., 0., 10.), &vec![shape::rect(40., 20., 0.).unwrap().outer.iter().map(|s| if let Seg2::Line { a, b } = s { let v = Vec2::new(0., -10.); Seg2::Line { a: *a + v, b: *b + v } } else { s.clone() }).collect()]);
        let r = cut(&half, Cut::Round(1.0)).unwrap();
        let x = (81.0f64 - 1.0).sqrt();
        let tilt = (1.0 / x).atan();
        // Below the rounds a strip, between them a sector, and at each side a sector of the small circle.
        near(area(&r), 0.5 * 100.0 * (PI - 2.0 * tilt) + 2.0 * (0.5 * (PI / 2.0 + tilt) + 0.5 * x));
        assert_eq!(corners(&r), vec![]);
        for (l, how, why, fix) in [
            (rect(20., 10., 0.), Cut::Round(6.0), "r=6 is too large for the 10 long side", "use r of at most 5"),
            (rect(20., 10., 0.), Cut::Bevel(5.5), "d=5.5 is too large for the 10 long side", "use d of at most 5"),
            (poly(&[[0., 0.], [3., 0.], [0., 4.]]), Cut::Round(1.2), "r=1.2 is too large for the 3 long side", "use r of at most 1"),
        ] { assert_eq!(cut(&l, how).unwrap_err(), (why.into(), fix.into())); }
        // A hole close to a corner.
        let e = cut(&minus(&rect(20., 20., 0.), &circle(8., 8., 1.)), Cut::Round(9.0)).unwrap_err();
        assert!(e.0.starts_with("r=9 at the corner [10,10] runs into another side"), "{e:?}");
    }

    #[test]
    fn offsets_match_formulas() {
        near(area(&offset(&rect(20., 10., 0.), 2.0).unwrap()), 24.0 * 14.0);
        near(area(&offset(&rect(20., 10., 0.), -2.0).unwrap()), 16.0 * 6.0);
        // Arcs stay arcs, and rounds that are used up are sharp corners.
        near(area(&offset(&rect(20., 10., 2.), 3.0).unwrap()), 26.0 * 16.0 - (4.0 - PI) * 25.0);
        near(area(&offset(&rect(20., 10., 2.), -1.0).unwrap()), 18.0 * 8.0 - (4.0 - PI));
        for d in [-2.0, -3.0] { let l = offset(&rect(20., 10., 2.), d).unwrap(); near(area(&l), (20.0 + 2.0 * d) * (10.0 + 2.0 * d)); assert_eq!(l[0].len(), 4); }
        near(area(&offset(&circle(3., 1., 5.), -2.0).unwrap()), 9.0 * PI);
        near(area(&offset(&circle(3., 1., 5.), 2.0).unwrap()), 49.0 * PI);
        // A ring: both borders move, and the hole closes.
        let ring = minus(&circle(0., 0., 10.), &circle(0., 0., 4.));
        near(area(&offset(&ring, 1.0).unwrap()), (121.0 - 9.0) * PI);
        near(area(&offset(&ring, 5.0).unwrap()), 225.0 * PI);
        near(area(&offset(&ring, -2.0).unwrap()), (64.0 - 36.0) * PI);
        assert!(offset(&ring, -3.5).unwrap().is_empty());
        assert!(offset(&rect(20., 10., 0.), -5.5).unwrap().is_empty());
        // A neck that is too thin falls in two, and an inside corner stays sharp.
        let neck = combine(&combine(&at(rect(10., 10., 0.), -10., 0.), &at(rect(10., 10., 0.), 10., 0.), BoolOp::Union).unwrap().0, &rect(20., 2., 0.), BoolOp::Union).unwrap().0;
        assert_eq!(offset(&neck, -1.5).unwrap().len(), 2);
        near(area(&offset(&neck, -1.5).unwrap()), 2.0 * 49.0);
        near(area(&offset(&neck, 1.0).unwrap()), 2.0 * 144.0 + 8.0 * 4.0);
        // The point of a thin wedge would be 57 away.
        let thin = offset(&poly(&[[0., 0.], [40., 0.], [40., 2.]]), 1.0).unwrap();
        assert!(thin[0].iter().any(|s| matches!(s, Seg2::Arc { .. })));
    }

    fn at(l: Vec<Loop>, x: f64, y: f64) -> Vec<Loop> {
        let v = Vec2::new(x, y);
        l.into_iter().map(|l| l.into_iter().map(|s| match s {
            Seg2::Line { a, b } => Seg2::Line { a: a + v, b: b + v },
            Seg2::Arc { a, b, center, ccw } => Seg2::Arc { a: a + v, b: b + v, center: center + v, ccw },
            Seg2::Circle { center, r, ccw } => Seg2::Circle { center: center + v, r, ccw },
            s => s,
        }).collect()).collect()
    }

    /// A small generator, so that a failure can be repeated.
    struct Dice(u64);
    impl Dice {
        fn next(&mut self) -> f64 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((self.0 >> 33) as f64) / (1u64 << 31) as f64 }
        fn from(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.next() }
        fn pick(&mut self, n: usize) -> usize { (self.next() * n as f64) as usize % n }
    }

    /// Something with straight and round sides, inside and outside corners and maybe holes.
    fn shape(d: &mut Dice) -> Vec<Loop> {
        let mut all = vec![];
        for _ in 0..2 + d.pick(3) {
            let (x, y) = (d.from(-10., 10.), d.from(-10., 10.));
            let one = match d.pick(4) {
                0 => circle(0., 0., d.from(2., 8.)),
                1 => { let r = d.from(0.5, 2.0); rect(d.from(5., 18.), d.from(5., 18.), r) }
                2 => rect(d.from(4., 18.), d.from(4., 18.), 0.),
                _ => { let n = 3 + d.pick(5); let r = d.from(3., 9.); let t = d.from(0., 6.); poly(&(0..n).map(|i| { let a = t + 2.0 * PI * i as f64 / n as f64; [r * a.cos(), r * a.sin()] }).collect::<Vec<_>>()) }
            };
            all.push((at(one, x, y), d.pick(3) == 0));
        }
        let mut out = all[0].0.clone();
        for (l, away) in &all[1..] { if let Ok((l, _)) = combine(&out, l, if *away { BoolOp::Difference } else { BoolOp::Union }) && !l.is_empty() { out = l; } }
        out
    }

    fn closed(l: &[Loop]) -> bool { l.iter().all(|l| l.len() == 1 && seg_ends(&l[0]).is_none() || (0..l.len()).all(|i| seg_ends(&l[i]).unwrap().1 == seg_ends(&l[(i + 1) % l.len()]).unwrap().0)) }

    /// Distance to a border.
    fn far(l: &[Loop], p: Point2) -> f64 { l.iter().flatten().map(|s| point(s, share(s, p).clamp(0.0, 1.0)).dist(p).min(seg_ends(s).map_or(f64::INFINITY, |e| e.0.dist(p).min(e.1.dist(p))))).fold(f64::INFINITY, f64::min) }

    #[test]
    fn random_corners_are_cut_smoothly() {
        let (mut d, mut done, mut refused) = (Dice(7), 0, 0);
        for _ in 0..4000 {
            let l = shape(&mut d);
            let all = corners(&l);
            if all.is_empty() { continue; }
            let chosen: Vec<Corner> = if d.pick(2) == 0 { all.clone() } else { all.iter().copied().filter(|_| d.pick(2) == 0).collect() };
            let how = if d.pick(4) == 0 { Cut::Bevel(d.from(0.05, 1.5)) } else { Cut::Round(d.from(0.05, 1.5)) };
            let new = match cut_all(&[l.clone()], &[chosen.clone()], how) {
                Ok(mut v) => v.remove(0),
                Err(e) => {
                    refused += 1;
                    // What the message suggests must work.
                    if let Some(x) = e.1.strip_prefix("use r of at most ").or(e.1.strip_prefix("use d of at most ")).and_then(|x| x.parse::<f64>().ok()) { assert!(cut_all(&[l.clone()], &[chosen], how.with(x)).is_ok(), "{e:?}"); }
                    continue;
                }
            };
            done += 1;
            assert!(closed(&new) && new.len() == l.len());
            let left = corners(&new);
            if let Cut::Round(r) = how {
                // The chosen corners are gone and all others are where they were.
                assert_eq!(left.len(), all.len() - chosen.len(), "{how:?} {l:?}");
                assert!(left.iter().all(|c| all.iter().any(|a| a.at.dist(c.at) < 1e-9 && !chosen.contains(a))));
                assert!(new.iter().flatten().filter(|s| matches!(s, Seg2::Arc { a, center, .. } if (a.dist(*center) - r).abs() < 1e-9)).count() >= usize::from(!chosen.is_empty()));
            }
            // Outside corners lose material and inside corners gain some, and nothing else changes.
            let (old, now) = (Flat::new(&l), Flat::new(&new));
            for _ in 0..20 {
                let p = Vec2::new(d.from(-20., 20.), d.from(-20., 20.));
                if far(&l, p) < 1e-6 || far(&new, p) < 1e-6 { continue; }
                let (a, b) = (old.holds(p), now.holds(p));
                if a == b { continue; }
                let c = chosen.iter().min_by(|x, y| x.at.dist(p).total_cmp(&y.at.dist(p))).unwrap();
                assert!(chosen.iter().any(|c| (c.turn > 0.0) == a && c.at.dist(p) < 40.0), "{c:?}");
            }
            for c in &chosen {
                // Right at the corner it is known what has to change.
                let s = &l[c.of];
                let (u, v) = (headings(&s[(c.side + s.len() - 1) % s.len()]).unwrap().1, headings(&s[c.side]).unwrap().0);
                let Some(in_) = (v - u).normalized() else { continue };
                let p = c.at + in_ * 1e-4;
                if c.turn.abs() > 0.2 && c.turn.abs() < 2.9 && how.size() > 0.02 && far(&l, p) > 1e-6 { assert!(old.holds(p) == (c.turn > 0.0) && now.holds(p) != old.holds(p), "{c:?} {how:?}"); }
            }
        }
        assert!(done > 1500 && refused > 100, "{done} {refused}");
    }

    #[test]
    fn random_offsets_agree_with_distances() {
        let (mut d, mut inside, mut outside, mut unclean) = (Dice(11), 0, 0, 0);
        for k in 0..4000 {
            let l = shape(&mut d);
            let h = d.from(0.05, 3.0) * if d.pick(2) == 0 { 1.0 } else { -1.0 };
            let new = match offset(&l, h) { Ok(v) => v, Err(e) => { unclean += 1; if unclean < 4 { eprintln!("{k}: {h} {e:?}"); } continue; } };
            assert!(closed(&new), "{k}");
            let (old, now) = (Flat::new(&l), Flat::new(&new));
            // At corners that open up it may reach further than the distance.
            let open: Vec<Corner> = corners(&l).into_iter().filter(|c| (c.turn > 0.0) == (h > 0.0)).collect();
            for _ in 0..30 {
                let p = Vec2::new(d.from(-24., 24.), d.from(-24., 24.));
                let away = far(&l, p);
                if (away - h.abs()).abs() < 1e-6 || !new.is_empty() && far(&new, p) < 1e-6 { continue; }
                let was = old.holds(p);
                let is = !new.is_empty() && now.holds(p);
                let reached = away < h.abs();
                let must = if h > 0.0 { was || reached } else { was && !reached };
                if is == must { if is { inside += 1 } else { outside += 1 } continue; }
                // More than the distance says is right only in front of an open corner.
                assert!(is == (h > 0.0) && open.iter().any(|c| c.at.dist(p) <= SHARPEST * h.abs() + 1e-9), "{k}: {p:?} {h} is {is} must {must} away {away}");
            }
        }
        assert!(unclean == 0, "{unclean} without a clean outline");
        assert!(inside > 5_000 && outside > 20_000, "{inside} {outside}");
    }
}
