//! The closed outlines of a letter made heavier, for bold in a font that has none: every side moved
//! outwards, the sides of a counter into it. The curves stay curves of the same kind, few and
//! smooth, so what is made of them stays as simple as the letter was; how far a side moves is exact
//! for straight sides and close for curved ones.

use cad_values::{Loop2, Seg2, Vec2};

use crate::label_place::segments_meet;
use crate::prelude::*;
use crate::profile::Seg2Geom;
use crate::ring::Ring;

/// How much longer than the move itself the way of a corner may be. A corner sharper than about 60°
/// is held back to this, so the tip of an A or a W doesn't grow into a spike.
const MITRE: f64 = 2.0;
/// The same for the corner of a notch, past which its two sides are moved each on its own: a side
/// shorter than the corner's way would turn round.
const NOTCH_MITRE: f64 = 1.05;
/// A curve that turns within this part of its length beside one of its ends has become a corner.
const CORNER: f64 = 0.1;
/// How far such a curve may lie from the line that takes its place, as a part of the move.
const CORNER_OFF: f64 = 0.1;
/// The part of the move the outlines are flattened to where they are checked for crossings.
const FLATTEN: f64 = 0.02;
/// A glyph of more curves than this stays as it is: checking it for crossings would take long.
const MOST_CURVES: usize = 500;
/// How much looking for crossings one glyph may take, in chords looked at (see [`meetings`]): a worn
/// or stencilled letter of very many small pieces stays as it is, as the letters are made again with
/// every key pressed. Ordinary letters need a small part of it.
const MOST_WORK: usize = 6_000;
/// Pairs of chords compared in about the time one chord takes to be made and sorted in.
const PAIRS_PER_CHORD: usize = 16;

/// A control point of a contour, whether two of its curves meet there, and where it goes: as the end
/// of what comes before it and as the start of what comes after.
struct Moved {
    from: Vec2,
    joint: bool,
    to: [Vec2; 2],
}

/// The control points of `contour` in order, each once: a point that repeats the one before it
/// moves with it.
fn control_points(contour: &[Seg2]) -> Option<Vec<Moved>> {
    let mut points: Vec<Moved> = Vec::with_capacity(2 * contour.len());
    let mut add = |from: Vec2, joint: bool| match points.last_mut() {
        Some(last) if last.from == from => last.joint |= joint,
        _ => points.push(Moved {
            from,
            joint,
            to: [from; 2],
        }),
    };
    for segment in contour {
        add(segment.start(), true);
        match *segment {
            Seg2::Line { .. } => {}
            Seg2::Conic { apex, .. } => add(apex, false),
            Seg2::Cubic { p1, p2, .. } => {
                add(p1, false);
                add(p2, false);
            }
            Seg2::Arc { .. } | Seg2::Bezier { .. } | Seg2::Rational { .. } => return None,
        }
        add(segment.end(), true);
    }
    while points.len() > 1 && points.first().map(|p| p.from) == points.last().map(|p| p.from) {
        points.pop();
    }
    (points.len() > 2 && points.iter().all(|p| p.from.is_finite())).then_some(points)
}

/// Moves the sides of the closed polygon `points` `by` to their right: each point goes to the corner
/// of its two moved sides, or no more than [`MITRE`] times the move away. The sides of a notch end
/// each where it is moved to, past the other.
fn move_sides(points: &mut [Moved], by: f64) {
    let sides: Vec<Vec2> = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| (b.from - a.from) * (1.0 / a.from.dist(b.from)))
        .collect();
    let before = sides.iter().cycle().skip(sides.len().saturating_sub(1));
    for (p, (before, after)) in points.iter_mut().zip(before.zip(&sides)) {
        let right = |side: &Vec2| Vec2::new(side.y, -side.x);
        let across = right(before) + right(after);
        // `across` is twice the cosine of half the turn long, and the mitre is one over that cosine.
        let half = across.len();
        let notch = before.cross(*after) * by < 0.0;
        p.to = if p.joint && notch && half * NOTCH_MITRE < 2.0 {
            [p.from + right(before) * by, p.from + right(after) * by]
        } else if half > 1e-9 {
            [p.from + across * ((2.0 / half).min(MITRE) / half * by); 2]
        } else {
            // Sides that turn right back have no corner: the tip moves straight on.
            [p.from + *before * by.abs(); 2]
        };
    }
}

/// `contour` with its sides moved `by` to their right, a line across each notch whose sides moved
/// past each other.
fn moved(contour: &[Seg2], by: f64) -> Option<Vec<Seg2>> {
    let mut points = control_points(contour)?;
    move_sides(&mut points, by);
    let mut at = 0;
    // Where the next control point went; `points` has a repeated one once.
    let mut follow = |p: Vec2| -> Option<[Vec2; 2]> {
        if points.get(at).is_none_or(|now| now.from != p) {
            at = (at + 1) % points.len();
        }
        points.get(at).filter(|now| now.from == p).map(|now| now.to)
    };
    let mut out: Vec<Seg2> = Vec::with_capacity(contour.len());
    for segment in contour {
        let [_, a] = follow(segment.start())?;
        let segment = match *segment {
            Seg2::Line { b, .. } => Seg2::Line {
                a,
                b: follow(b)?[0],
            },
            Seg2::Conic { apex, b, w, .. } => Seg2::Conic {
                a,
                apex: follow(apex)?[1],
                b: follow(b)?[0],
                w,
            },
            Seg2::Cubic { p1, p2, p3, .. } => Seg2::Cubic {
                p0: a,
                p1: follow(p1)?[1],
                p2: follow(p2)?[0],
                p3: follow(p3)?[0],
            },
            Seg2::Arc { .. } | Seg2::Bezier { .. } | Seg2::Rational { .. } => return None,
        };
        across_to(&mut out, a);
        out.push(segment);
    }
    let start = out.first()?.start();
    across_to(&mut out, start);
    Some(out)
}

/// Ends `contour` at `to`, by a line where it ends elsewhere.
fn across_to(contour: &mut Vec<Seg2>, to: Vec2) {
    if let Some(end) = contour.last().map(Seg2Geom::end)
        && end != to
    {
        contour.push(Seg2::Line { a: end, b: to });
    }
}

/// A short straight piece of a flattened outline: the segment it belongs to, its place among all
/// pieces of its contour, and the parameters and points of its ends.
#[derive(Clone, Copy, Debug)]
struct Chord {
    segment: usize,
    place: usize,
    params: [f64; 2],
    ends: [Vec2; 2],
}

/// `contour` as chords that stay within `tol` of it.
fn chords(contour: &[Seg2], tol: f64) -> Vec<Chord> {
    let mut out = Vec::new();
    for (segment, s) in contour.iter().enumerate() {
        let count = if matches!(s, Seg2::Line { .. }) {
            1.0
        } else {
            s.chords(tol).ceil().clamp(2.0, 256.0)
        };
        let mut from = (0.0, s.start());
        let mut step = 1.0;
        while step <= count {
            let to = if step == count {
                (1.0, s.end())
            } else {
                (step / count, s.point_at(step / count))
            };
            out.push(Chord {
                segment,
                place: out.len(),
                params: [from.0, to.0],
                ends: [from.1, to.1],
            });
            from = to;
            step += 1.0;
        }
    }
    out
}

/// The pairs of chords of closed contours that meet, neighbours along one contour left out, as
/// (contour, chord) each, the earlier chord of one contour first. What it takes comes off `work`;
/// `None` once that is used up.
fn meetings(contours: &[Vec<Chord>], work: &mut usize) -> Option<Vec<[(usize, Chord); 2]>> {
    let count = contours.iter().map(Vec::len).sum();
    *work = work.checked_sub(count)?;
    let mut pairs = 0;
    let mut all: Vec<(usize, Chord)> = (contours.iter().enumerate())
        .flat_map(|(c, chords)| chords.iter().map(move |chord| (c, *chord)))
        .collect();
    let low = |c: &Chord| c.ends[0].x.min(c.ends[1].x);
    all.sort_by(|s, t| low(&s.1).total_cmp(&low(&t.1)));
    let mut met = Vec::new();
    for (n, one) in all.iter().enumerate() {
        let [a, b] = one.1.ends;
        for other in all
            .iter()
            .skip(n + 1)
            .take_while(|t| low(&t.1) <= a.x.max(b.x))
        {
            pairs += 1;
            if pairs % PAIRS_PER_CHORD == 0 {
                *work = work.checked_sub(1)?;
            }
            let apart = one.1.place.abs_diff(other.1.place);
            let count = contours.get(one.0).map_or(0, Vec::len);
            let neighbours = one.0 == other.0 && (apart <= 1 || apart + 1 == count);
            let [c, d] = other.1.ends;
            if !neighbours && segments_meet(a, b, c, d) {
                let ordered = one.1.place < other.1.place;
                met.push(if ordered {
                    [*one, *other]
                } else {
                    [*other, *one]
                });
            }
        }
    }
    Some(met)
}

/// The parameters at which `s` and `t` cross, and the point, from where two of their chords do.
fn crossing(s: (&Seg2, &Chord), t: (&Seg2, &Chord)) -> Option<(f64, f64, Vec2)> {
    let middle = |c: &Chord| (c.params[0] + c.params[1]) / 2.0;
    let (mut u, mut v) = (middle(s.1), middle(t.1));
    for _ in 0..32 {
        let gap = t.0.point_at(v) - s.0.point_at(u);
        let (du, dv) = (s.0.derivative(u), t.0.derivative(v));
        let det = du.cross(dv);
        if det == 0.0 {
            return None;
        }
        let (ahead, behind) = (gap.cross(dv) / det, gap.cross(du) / det);
        (u, v) = ((u + ahead).clamp(0.0, 1.0), (v + behind).clamp(0.0, 1.0));
        if ahead.abs().max(behind.abs()) < 1e-14 {
            break;
        }
    }
    let (p, q) = (s.0.point_at(u), t.0.point_at(v));
    (p.dist(q) <= 1e-9 * (1.0 + p.len())).then(|| (u, v, p.lerp(q, 0.5)))
}

/// `s` starting at `a` and ending at `b`, which lie a rounding error from its ends.
fn between(s: &Seg2, a: Vec2, b: Vec2) -> Seg2 {
    match *s {
        Seg2::Line { .. } => Seg2::Line { a, b },
        Seg2::Conic { apex, w, .. } => Seg2::Conic { a, apex, b, w },
        Seg2::Cubic { p1, p2, .. } => Seg2::Cubic {
            p0: a,
            p1,
            p2,
            p3: b,
        },
        Seg2::Arc { .. } | Seg2::Bezier { .. } | Seg2::Rational { .. } => *s,
    }
}

/// `contour`, whose sides moved `side` (1 for right, -1 for left), without the small loops left
/// where the sides of a notch or a narrow end have moved past each other: such a loop lies in the
/// material. `None` where a part that is not material
/// would be cut off from the rest, unless the move `by` nearly fills it, or once `work` is used up.
fn trimmed(mut contour: Vec<Seg2>, side: f64, by: f64, work: &mut usize) -> Option<Vec<Seg2>> {
    let (tol, tiny) = (by * FLATTEN, 4.0 * by * by);
    loop {
        let pieces = chords(&contour, tol);
        let count = pieces.len();
        let span = |m: &[(usize, Chord); 2]| {
            let inner = m[1].1.place - m[0].1.place;
            inner.min(count - inner)
        };
        let met = meetings(std::slice::from_ref(&pieces), work)?;
        let Some([(_, first), (_, second)]) = met.iter().min_by_key(|m| (span(m), m[0].1.place))
        else {
            return Some(contour);
        };
        let (one, other) = (contour.get(first.segment)?, contour.get(second.segment)?);
        let (u, v, p) = crossing((one, first), (other, second))?;
        // The way round from the first place to the second, and the rest.
        let mut inner = Vec::new();
        let mut rest = Vec::new();
        if first.segment == second.segment {
            inner.push(between(&one.part(u, v), p, p));
            rest.push(between(&one.part(0.0, u), one.start(), p));
            rest.push(between(&one.part(v, 1.0), p, one.end()));
        } else {
            inner.push(between(&one.part(u, 1.0), p, one.end()));
            inner.extend(contour.iter().take(second.segment).skip(first.segment + 1));
            inner.push(between(&other.part(0.0, v), other.start(), p));
            rest.push(between(&one.part(0.0, u), one.start(), p));
            rest.push(between(&other.part(v, 1.0), p, other.end()));
        }
        rest.splice(0..0, contour.iter().take(first.segment).copied());
        rest.extend(contour.iter().skip(second.segment + 1));
        let area = |segs: &[Seg2]| {
            Loop2 {
                segs: segs.to_vec(),
            }
            .signed_area()
        };
        let (dropped, kept) = if area(&inner).abs() < area(&rest).abs() {
            (inner, rest)
        } else {
            (rest, inner)
        };
        if area(&dropped) * side < -tiny {
            return None;
        }
        contour = without_specks(&kept, tol)?;
    }
}

/// `segment`, or the line between its ends where a hollow about as round as the move has nearly
/// closed to a corner: a curve that tight can't be the wall of a solid.
fn without_tight_turn(segment: Seg2, by: f64) -> Seg2 {
    if let Seg2::Conic { a, apex, b, .. } = segment {
        let (chord, near) = (a.dist(b), apex.dist(a).min(apex.dist(b)));
        let off = (b - a).cross(apex - a).abs() / 2.0;
        if near < CORNER * chord && off < CORNER_OFF * by * chord {
            return Seg2::Line { a, b };
        }
    }
    segment
}

/// `contour` without pieces too short to see, their ends joined.
fn without_specks(contour: &[Seg2], tol: f64) -> Option<Vec<Seg2>> {
    let mut out: Vec<Seg2> = contour
        .iter()
        .filter(|s| s.length() > 0.01 * tol)
        .copied()
        .collect();
    let starts: Vec<Vec2> = out.iter().map(Seg2Geom::start).collect();
    for (s, next) in out.iter_mut().zip(starts.iter().cycle().skip(1)) {
        *s = between(s, s.start(), *next);
    }
    (out.len() > 1).then_some(out)
}

/// The closed outlines `loops`, whichever way each runs, with every side moved `by` away from the
/// material, each piece staying the kind of curve it is. An outline inside an odd number of the
/// others bounds a hole, which gets smaller. Where a full move would close a hole or make two
/// sides meet, all of them move half as far, or a quarter, or an eighth. `None` where even that
/// does not fit, or for an outline of arcs. With the outlines comes how far they moved.
fn moved_out(loops: &[Vec<Seg2>], by: f64) -> Option<(Vec<Vec<Seg2>>, f64)> {
    let curves: usize = loops.iter().map(Vec::len).sum();
    if !(by.is_finite() && by > 0.0) || curves > MOST_CURVES {
        return None;
    }
    // A contour drawn there and back along itself, as some fonts have, goes round nothing.
    let area = |segs: &Vec<Seg2>| Loop2 { segs: segs.clone() }.signed_area();
    let loops: Vec<Vec<Seg2>> = loops
        .iter()
        .filter(|l| area(l).abs() > 1e-9 * by * by)
        .cloned()
        .collect();
    let whole: Vec<Loop2> = loops
        .iter()
        .map(|segs| Loop2 { segs: segs.clone() })
        .collect();
    let rings: Vec<Ring<Vec2>> = whole.iter().map(|l| l.polyline(by * FLATTEN)).collect();
    let areas: Vec<f64> = loops.iter().map(area).collect();
    let outwards: Vec<f64> = (areas.iter().zip(&rings).enumerate())
        .map(|(i, (area, ring))| {
            let inside = |(j, outer): &(usize, &Ring<Vec2>)| {
                *j != i && ring.iter().all(|p| outer.contains(*p))
            };
            let hole = rings.iter().enumerate().filter(inside).count() % 2 == 1;
            if hole { -area.signum() } else { area.signum() }
        })
        .collect();
    let drawn: Vec<Vec<Chord>> = loops.iter().map(|l| chords(l, by * FLATTEN)).collect();
    let mut work = MOST_WORK;
    let met = meetings(&drawn, &mut work)?.len();
    [1.0, 0.5, 0.25, 0.125].into_iter().find_map(|part| {
        let mut thick = Vec::with_capacity(loops.len());
        for ((contour, side), plain) in loops.iter().zip(&outwards).zip(&drawn) {
            let mut contour = moved(contour, by * part * side)?;
            // An outline drawn over itself, as some script fonts do, keeps its own crossings.
            if meetings(std::slice::from_ref(plain), &mut work)?.is_empty() {
                contour = trimmed(contour, *side, by * part, &mut work)?;
            }
            let round = |s: &Seg2| without_tight_turn(*s, by * part);
            thick.push(contour.iter().map(round).collect());
        }
        let same_way = thick
            .iter()
            .zip(&areas)
            .all(|(segs, was)| area(segs) * was > 0.0);
        let flat: Vec<Vec<Chord>> = thick.iter().map(|l| chords(l, by * FLATTEN)).collect();
        (!thick.is_empty() && same_way && meetings(&flat, &mut work)?.len() <= met)
            .then_some((thick, by * part))
    })
}

/// The lowest and highest x of the outlines `loops`, and the lowest and highest y.
fn extents(loops: &[Vec<Seg2>]) -> Option<[(f64, f64); 2]> {
    let all = loops
        .iter()
        .flatten()
        .map(Seg2Geom::bounds)
        .reduce(|a, b| a.union(&b))?;
    Some([(all.min.x, all.max.x), (all.min.y, all.max.y)])
}

/// The scale and the shift that take `from` to `to`.
fn onto(from: (f64, f64), to: (f64, f64)) -> Option<(f64, f64)> {
    let scale = (to.1 - to.0) / (from.1 - from.0);
    (scale.is_finite() && scale > 0.0).then_some((scale, to.0 - from.0 * scale))
}

/// The outline `loops` of a glyph that stands on y = 0 made heavier: every side moved out `by` (less
/// where the glyph has no room for it), then moved `shift` along x and pressed together upwards from
/// the line it stands on, so that it stands on that line again and what was `cap` high still is.
/// A pointed corner goes further out than the sides do: the glyph is pressed together by that much
/// too, so its width grows by exactly twice the move whatever its shape, and a pointed top is as high
/// as a flat one. `None` where the glyph has no room to get heavier, or for numbers that make no
/// sense.
#[must_use]
pub fn heavier_glyph(loops: &[Vec<Seg2>], by: f64, cap: f64, shift: f64) -> Option<Vec<Vec<Seg2>>> {
    if !(cap.is_finite() && cap > 0.0 && shift.is_finite()) {
        return None;
    }
    let (mut heavy, moved) = moved_out(loops, by)?;
    let press = cap / (cap + 2.0 * moved);
    let [(left, right), (low, high)] = extents(loops)?;
    let [across, up] = extents(&heavy)?;
    let (wide, along) = onto(across, (left - moved + shift, right + moved + shift))?;
    let (tall, rise) = onto(up, (low * press, (high + 2.0 * moved) * press))?;
    for segment in heavy.iter_mut().flatten() {
        *segment = segment.map_controls(|p| Vec2::new(p.x * wide + along, p.y * tall + rise));
    }
    Some(heavy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    fn polygon(points: &[(f64, f64)]) -> Vec<Seg2> {
        let points: Vec<Vec2> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(a, b)| Seg2::Line { a: *a, b: *b })
            .collect()
    }

    fn area(loops: &[Vec<Seg2>]) -> f64 {
        loops
            .iter()
            .map(|segs| Loop2 { segs: segs.clone() }.signed_area())
            .sum()
    }

    #[test]
    fn a_stroke_gets_wider_and_keeps_its_height() {
        let stroke = polygon(&[(1.0, 0.0), (2.0, 0.0), (2.0, 10.0), (1.0, 10.0)]);
        for loops in [
            stroke.clone(),
            stroke.iter().rev().map(Seg2Geom::reversed).collect(),
        ] {
            let heavy = heavier_glyph(&[loops], 0.25, 10.0, 0.25).unwrap();
            assert!((area(&heavy).abs() - 1.5 * 10.0).abs() < 1e-12);
            for p in heavy.iter().flatten().map(Seg2Geom::start) {
                assert!((p.x - 1.0).abs().min((p.x - 2.5).abs()) < 1e-12, "{p:?}");
                assert!(p.y.abs().min((p.y - 10.0).abs()) < 1e-12, "{p:?}");
            }
        }
    }

    #[test]
    fn a_pointed_glyph_grows_as_much_as_an_upright_one() {
        // The corners of a triangle go further out than its sides do.
        let up = polygon(&[(0.0, 0.0), (4.0, 0.0), (2.0, 10.0)]);
        let down = polygon(&[(0.0, 10.0), (2.0, 0.0), (4.0, 10.0)]);
        for pointed in [up, down] {
            let heavy = heavier_glyph(&[pointed], 0.25, 10.0, 0.25).unwrap();
            let [(left, right), (low, high)] = extents(&heavy).unwrap();
            for (is, should) in [(left, 0.0), (right, 4.5), (low, 0.0), (high, 10.0)] {
                assert!((is - should).abs() < 1e-12, "{is} {should}");
            }
        }
    }

    #[test]
    fn a_counter_gets_smaller_whichever_way_it_runs() {
        let outer = polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 10.0), (0.0, 10.0)]);
        let counter = polygon(&[(2.0, 2.0), (6.0, 2.0), (6.0, 8.0), (2.0, 8.0)]);
        let back = counter.iter().rev().map(Seg2Geom::reversed).collect();
        for counter in [counter, back] {
            let heavy = moved_out(&[outer.clone(), counter], 0.5).unwrap().0;
            assert!((area(&heavy[..1]) - 9.0 * 11.0).abs() < 1e-12);
            assert!((area(&heavy[1..]).abs() - 3.0 * 5.0).abs() < 1e-12);
        }
    }

    #[test]
    fn a_notch_narrower_than_the_move_ends_where_its_sides_meet() {
        // A notch 0.2 wide at the bottom whose sides lean out 1 in 10: moved 0.3 each, they cross
        // above its floor, where the notch is as wide as both sides' moves along x.
        let notched = polygon(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (5.6, 10.0),
            (5.1, 5.0),
            (4.9, 5.0),
            (4.4, 10.0),
            (0.0, 10.0),
        ]);
        let (heavy, by) = moved_out(&[notched], 0.3).unwrap();
        assert_eq!((by, heavy.len(), heavy[0].len()), (0.3, 1, 7));
        let along_x = 0.3 * 1.01f64.sqrt();
        let floor = 5.0 + (along_x - 0.1) * 10.0;
        let meets = heavy[0].iter().map(Seg2Geom::start);
        assert!(
            meets.clone().any(|p| p.dist(Vec2::new(5.0, floor)) < 1e-9),
            "{:?} {floor}",
            meets.collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_curve_stays_one_curve_and_moves_as_far_as_a_line() {
        // A round O of four cubics, radius 5 with a counter of radius 3.
        let ring = |r: f64| -> Vec<Seg2> {
            let k = r * 0.552_284_749_8;
            let quarter = |x: Vec2, y: Vec2| Seg2::Cubic {
                p0: x * r,
                p1: x * r + y * k,
                p2: y * r + x * k,
                p3: y * r,
            };
            let (x, y) = (Vec2::X, Vec2::new(0.0, 1.0));
            vec![
                quarter(x, y),
                quarter(y, x * -1.0),
                quarter(x * -1.0, y * -1.0),
                quarter(y * -1.0, x),
            ]
        };
        let (heavy, by) = moved_out(&[ring(5.0), ring(3.0)], 0.3).unwrap();
        assert_eq!(by, 0.3);
        for (contour, r) in heavy.iter().zip([5.3, 2.7]) {
            assert_eq!(contour.len(), 4);
            for s in contour {
                for t in [0.0, 0.2, 0.5, 0.7] {
                    let off = s.point_at(t).len() - r;
                    assert!(off.abs() < 0.03, "{r}: {off}");
                }
            }
        }
    }

    #[test]
    fn a_hollow_that_nearly_closes_becomes_a_corner() {
        // The hollow between a stem and its foot, round by a quadratic 0.52 wide and high. Moved
        // 0.5, only 0.02 of it is left, on a side 1 long.
        let hollow = |across: f64| {
            let mut foot = polygon(&[
                (0.0, 0.0),
                (6.0, 0.0),
                (6.0, 1.0),
                (2.0 + across, 1.0),
                (2.0, 1.52),
                (2.0, 10.0),
                (0.0, 10.0),
            ]);
            foot[3] = Seg2::Conic {
                a: Vec2::new(2.0 + across, 1.0),
                apex: Vec2::new(2.0, 1.0),
                b: Vec2::new(2.0, 1.52),
                w: 1.0,
            };
            foot
        };
        let curves = |across: f64| {
            let (heavy, by) = moved_out(&[hollow(across)], 0.5).unwrap();
            assert_eq!(by, 0.5);
            let line = |s: &&Seg2| matches!(s, Seg2::Line { .. });
            heavy[0].len() - heavy[0].iter().filter(line).count()
        };
        assert_eq!((curves(1.5), curves(0.52)), (0, 1));
    }

    #[test]
    fn a_glyph_without_room_gets_less_or_stays() {
        let outer = polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 10.0), (0.0, 10.0)]);
        let counter = |w: f64| polygon(&[(4.0, 2.0), (4.0 + w, 2.0), (4.0 + w, 8.0), (4.0, 8.0)]);
        assert_eq!(
            moved_out(&[outer.clone(), counter(0.8)], 0.5).unwrap().1,
            0.25
        );
        assert!(heavier_glyph(&[outer.clone(), counter(0.05)], 0.5, 10.0, 0.5).is_none());
        for (by, cap, shift) in [
            (0.0, 10.0, 0.0),
            (f64::NAN, 10.0, 0.0),
            (f64::INFINITY, 10.0, 0.0),
            (1.0, 0.0, 0.0),
            (1.0, 10.0, f64::NAN),
        ] {
            assert!(heavier_glyph(std::slice::from_ref(&outer), by, cap, shift).is_none());
        }
        assert!(heavier_glyph(&[], 1.0, 10.0, 0.0).is_none());
        assert!(heavier_glyph(&[vec![]], 1.0, 10.0, 0.0).is_none());
        let broken = polygon(&[(0.0, 0.0), (f64::NAN, 0.0), (8.0, 10.0)]);
        assert!(heavier_glyph(&[broken], 1.0, 10.0, 0.0).is_none());
    }

    #[test]
    fn a_worn_letter_that_would_take_long_stays() {
        // A disc with a rim of 200 teeth that all have to be trimmed, and one of 8.
        let toothed = |teeth: u32| {
            let points: Vec<(f64, f64)> = (0..2 * teeth)
                .map(|i| {
                    let turn = f64::from(i) * std::f64::consts::PI / f64::from(teeth);
                    let (sin, cos) = turn.det_sin_cos();
                    let r = if i % 2 == 0 { 5.0 } else { 4.6 };
                    (r * cos, r * sin)
                })
                .collect();
            polygon(&points)
        };
        assert!(moved_out(&[toothed(8)], 0.3).is_some());
        assert!(moved_out(&[toothed(200)], 0.3).is_none());
        let rim = [chords(&toothed(200), 0.01)];
        assert!(meetings(&rim, &mut { MOST_WORK }).is_some_and(|met| met.is_empty()));
        assert!(meetings(&rim, &mut 399).is_none());
    }

    #[test]
    fn a_line_drawn_there_and_back_is_left_out() {
        let outer = polygon(&[(0.0, 0.0), (8.0, 0.0), (8.0, 10.0), (0.0, 10.0)]);
        let line = polygon(&[(2.0, 2.0), (2.0, 6.0)]);
        assert_eq!(moved_out(&[outer, line], 0.5).unwrap().0.len(), 1);
    }
}
