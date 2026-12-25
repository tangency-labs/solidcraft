//! Letters with a curve too tight for the kernel, given a sharp corner there. The kernel can cut some
//! such curves in two by itself (#36745), but only in some directions, and the pieces can fail in a
//! later cut (#39440). So a letter stays as the font draws it where none of its curves is too tight,
//! where it extrudes whatever way it is turned and a block can be cut with it, or where no corner works.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Ring, TextCorner};
use solidcraft_kernel::api::record::Plane;
use solidcraft_kernel::{Body, BoolOp, KernelError};

use crate::link::{LinkGeom, LinkKind, LinkSource};
use crate::model::{Result, Sketch, SketchError};
use crate::profiles::{ENDPOINT_JOIN_TOL, find_profiles, without_text_counters};

/// The ends of every piece of a cut curve lie farther apart than this at least, so the profile search
/// never joins them: twice the distance it joins at, as a placed letter's points are rounded.
const APART: f64 = 2.0 * ENDPOINT_JOIN_TOL;

/// How much longer than the curve's own box the kernel's box around it may be: the smallest radius the
/// kernel takes grows with its box, and that one was 0.45% too long on a letter turned 45° (#39440).
const BOX_ROOM: f64 = 1.01;

/// How a letter's too tight curves are cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cut {
    pub(crate) corner: TextCorner,
    /// The least distance between the ends of a stretch that is cut out, [`APART`] or more.
    apart: f64,
    /// Whether a curve is cut wherever it is too tight in some direction, or only where it is so
    /// in the letter upright.
    any_way: bool,
}

impl Cut {
    /// The shortest cut.
    pub(crate) const fn shortest(corner: TextCorner) -> Self {
        Self { corner, apart: APART, any_way: false }
    }

    /// The cuts to try, the least change first: those of the letter upright, then those of the
    /// letter in any direction. In both each kind comes at the shortest length, then at four
    /// times that, for as long as the cut can stay within `noise` of the letter. A curve that
    /// hooks back across the line after it has its tight stretch past the crossing, so only a
    /// cut that starts before the crossing takes the crossing away.
    fn all(noise: f64) -> impl Iterator<Item = Self> {
        [false, true].into_iter().flat_map(move |any_way| {
            std::iter::successors(Some(APART), |apart| Some(apart * 4.0))
                .take_while(move |apart| *apart == APART || *apart <= noise)
                .take(12)
                .flat_map(move |apart| [TextCorner::Pointed, TextCorner::Flat].map(|corner| Self { corner, apart, any_way }))
        })
    }
}

/// The answers of [`corner_for`] kept: a text is laid out again on every change, and a letter is
/// the same wherever it stands. More letters than this start the store again.
const KEPT: usize = 4096;

/// The place in `contour` of the segment at `at` and of the two it meets. A font can end a contour a
/// rounding error from where it began, and the line that closes it is no segment to the profile
/// search, which joins its ends: it is passed over to the one behind it, and is beside too.
fn beside(contour: &[Seg2], at: usize) -> Vec<usize> {
    let count = contour.len();
    let mut out = vec![at];
    for step in [1, count.saturating_sub(1)] {
        let mut next = at;
        loop {
            next = (next + step) % count;
            out.push(next);
            let joined = matches!(contour.get(next), Some(Seg2::Line { a, b }) if a.dist(*b) <= ENDPOINT_JOIN_TOL);
            if !joined || next == at {
                break;
            }
        }
    }
    out
}

/// The outline `loops` of one glyph with its too tight curves cut to corners that stay within
/// `noise` of them; `None` where no curve is cut.
pub(crate) fn cut(loops: &[Vec<Seg2>], noise: f64, how: Cut) -> Option<Vec<Vec<Seg2>>> {
    let mut changed = false;
    let mut out = Vec::with_capacity(loops.len());
    for (index, contour) in loops.iter().enumerate() {
        let mut others: Vec<Vec<Seg2>> = loops.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, l)| l.clone()).collect();
        let count = contour.len();
        let mut cleaned = Vec::with_capacity(count);
        for (at, segment) in contour.iter().enumerate() {
            // A corner may not reach the rest of its own contour either; the two segments
            // beside the cubic meet it at its ends.
            let pieces = if let Seg2::Cubic { p0, p1, p2, p3 } = *segment {
                let beside = beside(contour, at);
                others.push(contour.iter().enumerate().filter(|(i, _)| !beside.contains(i)).map(|(_, s)| *s).collect());
                let points = [p0, p1, p2, p3];
                let pieces = if how.any_way {
                    solidcraft_geom::cubic_widest_placement(points).and_then(|widest| {
                        solidcraft_geom::cubic_cleanup_corners_for_diagonal(points, widest.diagonal * BOX_ROOM, noise, how.apart, &others, how.corner)
                    })
                } else {
                    solidcraft_geom::cubic_cleanup_corners(points, noise, how.apart, &others, how.corner)
                };
                others.pop();
                pieces
            } else {
                None
            };
            if let Some(pieces) = pieces {
                changed = true;
                cleaned.extend(pieces);
            } else {
                cleaned.push(*segment);
            }
        }
        out.push(cleaned);
    }
    changed.then_some(out)
}

#[cfg(test)]
thread_local! {
    /// How many answers [`corner_for`] has worked out, not found kept, on this thread.
    pub(crate) static WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The corners the glyph `loops`, `height` mm high, needs to extrude: `None` when none of its curves
/// is too tight, and when no corner helps. The answer holds whatever way the letter is turned
/// and its sketch plane leans ([`places`]). A cut outline is taken only when it extrudes to
/// one body for each separate part of the glyph: a corner that passes a neighbouring curve would
/// leave a loose sliver between the two. One that a block can be cut with comes before the rest.
///
/// # Errors
/// [`SketchError::Invalid`] when the work was stopped: a stop says nothing about the glyph.
pub(crate) fn corner_for(loops: &[Vec<Seg2>], noise: f64, height: f64) -> Result<Option<Cut>> {
    static ANSWERS: OnceLock<Mutex<HashMap<Vec<u64>, Option<Cut>>>> = OnceLock::new();
    let answers = ANSWERS.get_or_init(Mutex::default);
    if !loops.iter().flatten().any(|s| matches!(s, Seg2::Cubic { .. })) {
        return Ok(None);
    }
    let key = key(loops, noise, height);
    if let Some(known) = answers.lock().ok().and_then(|a| a.get(&key).copied()) {
        return Ok(known);
    }
    #[cfg(test)]
    WORKED_OUT.set(WORKED_OUT.get() + 1);
    let answer = find_corner(loops, noise, height)?;
    if let Ok(mut answers) = answers.lock() {
        if answers.len() >= KEPT {
            answers.clear();
        }
        answers.insert(key, answer);
    }
    Ok(answer)
}

fn find_corner(loops: &[Vec<Seg2>], noise: f64, height: f64) -> Result<Option<Cut>> {
    let cuttable = [false, true].into_iter().any(|any_way| {
        [TextCorner::Pointed, TextCorner::Flat].into_iter().any(|corner| cut(loops, noise, Cut { any_way, ..Cut::shortest(corner) }).is_some())
    });
    if !cuttable {
        return Ok(None);
    }
    // (an outline that crosses itself at a tight spot has a sliver of its own there: that is a body too)
    let places = places(loops);
    let everywhere: Vec<Plane> = places.iter().cloned().chain(all_ways()).collect();
    if bodies_everywhere(loops, height, &everywhere)?.is_some() && cuts_a_block(loops, height)? {
        return Ok(None);
    }
    best_corner(loops, noise, height, &places)
}

/// The corners that suit the glyph best, for one the kernel doesn't take as drawn; `None` when it still
/// does more as drawn.
fn best_corner(loops: &[Vec<Seg2>], noise: f64, height: f64, places: &[Plane]) -> Result<Option<Cut>> {
    let parts = parts(loops);
    let (mut uncut, mut upright) = (None, None);
    // (a longer cut often comes out the same: asked once)
    let mut asked: Vec<Vec<Vec<Seg2>>> = Vec::new();
    for how in Cut::all(noise) {
        let Some(cut) = cut(loops, noise, how).filter(|cut| !asked.contains(cut)) else { continue };
        if bodies_everywhere(&cut, height, places)? == Some(parts) {
            if cuts_a_block(&cut, height)? {
                return Ok(Some(how));
            }
            uncut = uncut.or(Some((how, cut.clone())));
        } else if upright.is_none() && bodies(&cut, height, &Plane::XY)? == Some(parts) {
            upright = Some((how, cut.clone()));
        }
        asked.push(cut);
    }
    // No corner passes everything: the first that holds in every direction, or else the first that
    // holds for the letter upright, unless the letter as drawn passes more.
    let Some((how, cut)) = uncut.or(upright) else { return Ok(None) };
    let passed = |loops: &[Vec<Seg2>]| -> Result<usize> {
        let mut passed = usize::from(cuts_a_block(loops, height)?);
        for place in places {
            passed += usize::from(bodies(loops, height, place)? == Some(parts));
        }
        Ok(passed)
    };
    Ok(if passed(loops)? > passed(&cut)? { None } else { Some(how) })
}

/// The planes to ask the kernel about the glyph on: flat and upright, and for each curve that may be
/// too tight the one its box is largest on. The smallest radius the kernel takes grows with that box,
/// and nothing else about the letter changes with its direction.
fn places(loops: &[Vec<Seg2>]) -> Vec<Plane> {
    let widest = loops.iter().flatten().filter_map(|segment| {
        let Seg2::Cubic { p0, p1, p2, p3 } = *segment else { return None };
        solidcraft_geom::cubic_widest_placement([p0, p1, p2, p3])
    });
    std::iter::once(Plane::XY).chain(widest.map(|w| Plane { origin: Plane::XY.origin, x: w.x, y: w.y })).collect()
}

/// The planes a letter with a too tight curve is asked about before it stays as drawn: flat and leaning
/// alike from all three axes, turned by every 15° up to 165° (half a turn gives the same box). The
/// kernel cuts such a curve in two beside its tight ends, and that can fail between two directions
/// it works in (#39440).
fn all_ways() -> Vec<Plane> {
    let (half, sixth) = (0.5_f64.sqrt(), 1.0 / 6.0_f64.sqrt());
    let leaning = (Vec3::new(half, -half, 0.0), Vec3::new(sixth, sixth, -2.0 * sixth));
    let flat = (Plane::XY.x, Plane::XY.y);
    let turned = |(x, y): (Vec3, Vec3), turn: f64| {
        let (sin, cos) = turn.to_radians().det_sin_cos();
        Plane { origin: Plane::XY.origin, x: x * cos + y * sin, y: y * cos - x * sin }
    };
    (0..12).flat_map(|step| [flat, leaning].map(|axes| turned(axes, 15.0 * f64::from(step)))).collect()
}

/// [`bodies`] on every one of `places`: `None` unless it is the same number on all of them.
fn bodies_everywhere(loops: &[Vec<Seg2>], height: f64, places: &[Plane]) -> Result<Option<usize>> {
    let mut found = None;
    for place in places {
        let Some(count) = bodies(loops, height, place)? else { return Ok(None) };
        if *found.get_or_insert(count) != count {
            return Ok(None);
        }
    }
    Ok(found)
}

/// How many bodies the glyph on `place` extrudes to, its profiles found as a sketch's are; `None` when it
/// has none, the kernel refuses them or a body fails the check a feature's result has to pass: a
/// step may leave that check to the end of the feature, so it is made here.
fn bodies(loops: &[Vec<Seg2>], height: f64, place: &Plane) -> Result<Option<usize>> {
    let regions = regions(loops, height);
    if regions.is_empty() {
        return Ok(None);
    }
    answered(solidcraft_kernel::extrude(place, &regions, 0.0, height).and_then(|bodies| Ok(all_sound(&bodies)?.then_some(bodies.len()))))
}

/// Whether the glyph, upright, can be cut half its height deep into a block around it. Two sides that
/// still cross near a tip pass the check of a body, and stop such a cut (#39440).
fn cuts_a_block(loops: &[Vec<Seg2>], height: f64) -> Result<bool> {
    let regions = regions(loops, height);
    let (mut low, mut high) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in loops.iter().flatten().flat_map(points) {
        (low, high) = (Vec2::new(low.x.min(p.x), low.y.min(p.y)), Vec2::new(high.x.max(p.x), high.y.max(p.y)));
    }
    let (low, high) = (Vec3::new(low.x - height, low.y - height, 0.0), Vec3::new(high.x + height, high.y + height, height / 2.0));
    let cut = || {
        let mut block = solidcraft_kernel::box_solid(low, high)?;
        for letter in solidcraft_kernel::extrude(&Plane::XY, &regions, 0.0, height)? {
            let Some(left) = solidcraft_kernel::boolean(&block, &letter, BoolOp::Cut)? else { return Ok(None) };
            block = left;
        }
        Ok(all_sound(&[block])?.then_some(()))
    };
    Ok(answered(cut())?.is_some())
}

/// The regions of the glyph, its profiles found as a sketch's are.
fn regions(loops: &[Vec<Seg2>], height: f64) -> Vec<Region2> {
    let geom: Vec<LinkGeom> = loops.iter().flatten().filter_map(LinkGeom::from_seg).collect();
    let source = LinkSource::Text {
        text: String::new(),
        at: Vec2::ZERO,
        height,
        angle: 0.0,
        font: None,
        style: Default::default(),
        exprs: Default::default(),
        color: None,
    };
    let mut sketch = Sketch::default();
    if sketch.add_link(LinkKind::Text, source, &geom).is_err() {
        return Vec::new();
    }
    without_text_counters(&sketch, find_profiles(&sketch)).into_iter().map(|p| p.region).collect()
}

/// Whether every one of `bodies` passes the check a feature's result has to pass.
fn all_sound(bodies: &[Body]) -> solidcraft_kernel::Result<bool> {
    for body in bodies {
        if solidcraft_kernel::failing_check(body)?.gate()?.is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The kernel's answer, a refusal as `None`; an error only when the work was stopped.
fn answered<T>(asked: solidcraft_kernel::Result<Option<T>>) -> Result<Option<T>> {
    match asked {
        Ok(answer) => Ok(answer),
        Err(e) if matches!(e, KernelError::Stopped(_)) || crate::cancel::is_cancelled() || solidcraft_kernel::api::watch::cancelled() => {
            Err(SketchError::Invalid("the text was stopped".into()))
        }
        Err(_) => Ok(None),
    }
}

/// How many separate parts the glyph has: its contours that lie inside an even number of others
/// (the holes of B lie inside one).
fn parts(loops: &[Vec<Seg2>]) -> usize {
    let rings: Vec<Ring<Vec2>> = loops.iter().map(|l| Loop2 { segs: l.clone() }.polyline(1e-3)).collect();
    let starts = loops.iter().map(|l| l.first().map(Seg2::start));
    starts
        .enumerate()
        .filter(|(i, start)| start.is_some_and(|p| rings.iter().enumerate().filter(|(j, ring)| j != i && ring.contains(p)).count() % 2 == 0))
        .count()
}

/// The points a segment is drawn by.
fn points(segment: &Seg2) -> Vec<Vec2> {
    match segment {
        Seg2::Cubic { p0, p1, p2, p3 } => vec![*p0, *p1, *p2, *p3],
        Seg2::Conic { a, apex, b, .. } => vec![*a, *apex, *b],
        other => vec![other.start(), other.end()],
    }
}

/// The glyph's points and sizes to the last bit.
fn key(loops: &[Vec<Seg2>], noise: f64, height: f64) -> Vec<u64> {
    let mut key = vec![noise.to_bits(), height.to_bits()];
    for contour in loops {
        key.push(contour.len() as u64);
        for s in contour {
            let points = points(s);
            key.push(points.len() as u64);
            key.extend(points.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits()]));
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #39440: a letter of one curve and a straight top, 12 mm high. The kernel can cut the curve in two
    /// beside its tight ends upright and where its box is largest, and not in between. With its corner
    /// it extrudes in every direction, to the same area.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own directions
    fn a_letter_the_kernel_takes_only_in_some_directions_gets_its_corner() {
        let v = |x: f64, y: f64| Vec2::new(x, y) * (12.0 / 720.0);
        let (p0, p3) = (v(0.0, 720.0), v(559.5428, 720.0));
        let letter = vec![vec![Seg2::Cubic { p0, p1: v(548.53278, -6.69112), p2: v(11.01003, -6.69112), p3 }, Seg2::Line { a: p3, b: p0 }]];
        let noise = 12.0 / 500.0;
        let how = corner_for(&letter, noise, 12.0).unwrap().expect("a corner");
        let cut = cut(&letter, noise, how).unwrap();
        // Green's theorem: 3/20 of the cross products of the cubic's points, weighted, about the line's end
        let (a, b, c) = (v(548.53278, -6.69112) - p0, v(11.01003, -6.69112) - p0, p3 - p0);
        let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
        let area = (0.15 * (cross(a, b) + cross(a, c)) + 0.3 * cross(b, c)).abs();
        let now = Loop2 { segs: cut[0].clone() }.signed_area().abs();
        assert!((area - 103.654 / 3.0).abs() < 1e-3, "{area}");
        // 0.71.0 made 103.654 mm³ of it 3 mm high, with its corner
        assert!((now - area).abs() < 2e-4, "{now}, {area}");
        let turned = |turn: f64, tilt: f64| {
            let ((s, c), (up, flat)) = (turn.to_radians().sin_cos(), tilt.to_radians().sin_cos());
            let at = cad_values::Vec3::new;
            Plane { origin: Plane::XY.origin, x: at(c, s, 0.0), y: at(-s * flat, c * flat, up) }
        };
        for turn in [0.0, 15.0, 30.0, 45.0, 60.0, 75.0, 90.0, 135.0] {
            for tilt in [0.0, 30.0, 54.735_610_317_245_35, 90.0] {
                assert_eq!(bodies(&cut, 3.0, &turned(turn, tilt)).unwrap(), Some(1), "turned {turn}, leaning {tilt}");
            }
        }
    }

    /// #39440: a leaf of eight curves, 19.05 mm high as laid out, whose last side hooks back over the first
    /// at its right tip. The shortest corner leaves the two crossing: the letter extrudes, and a block
    /// can't be cut with it. A corner taken for it must cut one. As drawn it extrudes and cuts a block, so it
    /// needs none and keeps its curves.
    #[test]
    fn the_corner_of_a_letter_whose_sides_cross_at_the_tip_cuts_a_block() {
        let v = |(x, y): (f64, f64)| Vec2::new(x, y);
        let points = [
            (16.646359351798, 10.509764120942),
            (16.568339177554, 10.415545421138),
            (14.673414474482, 13.268072752656),
            (13.705664722816, 13.844740175641),
            (12.114714151053, 15.296135382135),
            (9.652593533072, 16.983384268997),
            (8.555239477794, 18.95977041158),
            (7.230359942589, 18.067313227846),
            (5.901361742917, 15.890343362868),
            (4.835493945743, 14.79806343125),
            (4.934670077267, 12.721218723198),
            (4.082785553818, 11.343476472242),
            (4.632531219287, 9.486319591132),
            (4.366930718032, 7.801195924514),
            (4.8497319535, 6.794645641033),
            (4.678599804441, 5.119949618122),
            (6.166630493995, 4.287371961613),
            (7.237227658859, 1.594857298655),
            (9.169033286759, 0.515824111795),
            (10.855172668525, 1.377279467888),
            (13.125480324719, 2.88652780542),
            (14.438407437113, 4.131201795649),
            (14.646531839071, 6.762432921767),
            (16.619260291928, 10.515330689126),
            (16.646359324984, 10.50976204483),
        ];
        let leaf: Vec<Seg2> = (0..8)
            .map(|i| Seg2::Cubic { p0: v(points[3 * i]), p1: v(points[3 * i + 1]), p2: v(points[3 * i + 2]), p3: v(points[3 * i + 3]) })
            // (the font ends it a rounding error from where it began)
            .chain([Seg2::Line { a: v(points[24]), b: v(points[0]) }])
            .collect();
        let (letter, height) = (vec![leaf], 19.05);
        let crossing = |how| {
            let cut = cut(&letter, height / 500.0, how).unwrap();
            bodies(&cut, height, &Plane::XY).unwrap() == Some(1) && !cuts_a_block(&cut, height).unwrap()
        };
        assert!(Cut::all(height / 500.0).filter(|how| cut(&letter, height / 500.0, *how).is_some()).any(crossing));
        let how = best_corner(&letter, height / 500.0, height, &places(&letter)).unwrap().expect("a corner");
        assert!(cuts_a_block(&cut(&letter, height / 500.0, how).unwrap(), height).unwrap());
        assert_eq!(corner_for(&letter, height / 500.0, height).unwrap(), None);
    }

    /// #39440: a letter of one curve, three straight sides and a square hole, 19.05 mm high as laid out.
    /// The curve's smallest radius is 0.35% over the limit for its own box, and just under the limit for the
    /// box the kernel measures around it when it is turned 45°. With its corner it extrudes every way.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own directions
    fn a_curve_just_over_the_smallest_radius_gets_its_corner() {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let (p0, p3, low, foot) = (
            v(15.414131884028, 10.555573071154),
            v(9.959705041695, 17.179345487598),
            v(4.769314576287, 9.674293160904),
            v(10.946040935112, 0.739340418134),
        );
        let hole =
            [v(10.75159659712, 8.29840340288), v(10.75159659712, 10.75159659712), v(8.29840340288, 10.75159659712), v(8.29840340288, 8.29840340288)];
        let letter = vec![
            vec![
                Seg2::Cubic { p0, p1: v(15.483182770254, 10.553259379482), p2: v(12.494527142981, 15.225322922596), p3 },
                line(p3, low),
                line(low, foot),
                line(foot, p0),
            ],
            (0..4).map(|i| line(hole[i], hole[(i + 1) % 4])).collect(),
        ];
        let (height, noise) = (19.05, 19.05 / 500.0);
        let how = corner_for(&letter, noise, height).unwrap().expect("a corner");
        let cut = cut(&letter, noise, how).unwrap();
        for turn in 0..24 {
            let (s, c) = (f64::from(turn) * 15.0).to_radians().sin_cos();
            let place = Plane { origin: Plane::XY.origin, x: Vec3::new(c, s, 0.0), y: Vec3::new(-s, c, 0.0) };
            assert_eq!(bodies(&cut, 2.0, &place).unwrap(), Some(1), "turned {turn} x 15");
        }
    }
}
