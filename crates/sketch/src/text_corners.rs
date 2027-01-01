//! Letters the kernel refuses to extrude because a curve of theirs is too tight, given a sharp
//! corner there. A letter the kernel takes as the font draws it, whatever way it faces, is never
//! changed.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cad_values::{Loop2, Seg2, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Ring, TextCorner};
use solidcraft_kernel::KernelError;
use solidcraft_kernel::api::record::Plane;

use crate::link::{LinkGeom, LinkKind, LinkSource};
use crate::model::{Result, Sketch, SketchError};
use crate::profiles::{ENDPOINT_JOIN_TOL, find_profiles, without_text_counters};

/// The ends of every piece of a cut curve lie farther apart than this at least, so the profile search
/// never joins them: twice the distance it joins at, as a placed letter's points are rounded.
const APART: f64 = 2.0 * ENDPOINT_JOIN_TOL;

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
                        solidcraft_geom::cubic_cleanup_corners_for_diagonal(points, widest.diagonal, noise, how.apart, &others, how.corner)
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

/// The corners the glyph `loops`, `height` mm high, needs to extrude: `None` when the kernel
/// takes it as it is, and when no corner helps. The answer holds whatever way the letter is turned
/// and its sketch plane leans ([`places`]). A cut outline is taken only when it extrudes to
/// one body for each separate part of the glyph: a corner that passes a neighbouring curve would
/// leave a loose sliver between the two.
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
    let places = places(loops);
    if bodies_everywhere(loops, height, &places)?.is_some() {
        return Ok(None);
    }
    let parts = parts(loops);
    let mut upright = None;
    for how in Cut::all(noise) {
        let Some(cut) = cut(loops, noise, how) else { continue };
        if bodies_everywhere(&cut, height, &places)? == Some(parts) {
            return Ok(Some(how));
        }
        if upright.is_none() && bodies(&cut, height, &Plane::XY)? == Some(parts) {
            upright = Some(how);
        }
    }
    // No cut holds in every direction: the first that holds for the letter upright, unless the
    // letter needs none there.
    if upright.is_some() && bodies(loops, height, &Plane::XY)?.is_none() { Ok(upright) } else { Ok(None) }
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
        return Ok(None);
    }
    let profiles = without_text_counters(&sketch, find_profiles(&sketch));
    let regions: Vec<_> = profiles.into_iter().map(|p| p.region).collect();
    if regions.is_empty() {
        return Ok(None);
    }
    let checked = solidcraft_kernel::extrude(place, &regions, 0.0, height).and_then(|bodies| {
        for body in &bodies {
            if solidcraft_kernel::failing_check(body)?.gate()?.is_some() {
                return Ok(None);
            }
        }
        Ok(Some(bodies.len()))
    });
    match checked {
        Ok(bodies) => Ok(bodies),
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

/// The glyph's points and sizes to the last bit.
fn key(loops: &[Vec<Seg2>], noise: f64, height: f64) -> Vec<u64> {
    let mut key = vec![noise.to_bits(), height.to_bits()];
    for contour in loops {
        key.push(contour.len() as u64);
        for s in contour {
            let points = match s {
                Seg2::Cubic { p0, p1, p2, p3 } => vec![*p0, *p1, *p2, *p3],
                Seg2::Conic { a, apex, b, .. } => vec![*a, *apex, *b],
                other => vec![other.start(), other.end()],
            };
            key.push(points.len() as u64);
            key.extend(points.iter().flat_map(|p| [p.x.to_bits(), p.y.to_bits()]));
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #39440: a letter of one curve and a straight top, 12 mm high. While the kernel cut such
    /// a curve in two beside its tight ends, it did so upright and not in between, and the letter got no
    /// corner. With its corner it extrudes in every direction, to the same area.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own directions
    fn a_letter_with_tight_ends_gets_a_corner_that_holds_in_every_direction() {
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
        let turns = [0.0_f64, 15.0, 30.0, 45.0, 60.0, 75.0, 90.0, 135.0];
        let tilts = [0.0_f64, 30.0, 54.735_610_317_245_35, 90.0];
        let mut angles = Vec::with_capacity(turns.len() * tilts.len());
        for turn in turns {
            for tilt in tilts {
                angles.push((turn, tilt));
            }
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(angles.len());
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                let next = &next;
                let angles = &angles;
                let cut = &cut;
                handles.push(
                    std::thread::Builder::new()
                        .stack_size(16 * 1024 * 1024)
                        .spawn_scoped(scope, move || {
                            loop {
                                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if i >= angles.len() {
                                    break;
                                }
                                let (turn, tilt) = angles[i];
                                assert_eq!(bodies(cut, 3.0, &turned(turn, tilt)).unwrap(), Some(1), "turned {turn}, leaning {tilt}");
                            }
                        })
                        .unwrap(),
                );
            }
            for h in handles {
                h.join().unwrap();
            }
        });
    }
}
