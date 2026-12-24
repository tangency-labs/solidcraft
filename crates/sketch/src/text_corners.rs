//! Letters the kernel refuses to extrude because a curve of theirs is too tight, given a sharp
//! corner there. A letter the kernel takes as the font draws it is never changed.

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
}

impl Cut {
    /// The shortest cut.
    pub(crate) const fn shortest(corner: TextCorner) -> Self {
        Self { corner, apart: APART }
    }

    /// The cuts to try, the least change first: each kind at the shortest length, then at four
    /// times that, for as long as the cut can stay within `noise` of the letter. A curve that
    /// hooks back across the line after it has its tight stretch past the crossing, so only a
    /// cut that starts before the crossing takes the crossing away.
    fn all(noise: f64) -> impl Iterator<Item = Self> {
        std::iter::successors(Some(APART), |apart| Some(apart * 4.0))
            .take_while(move |apart| *apart == APART || *apart <= noise)
            .take(12)
            .flat_map(|apart| [TextCorner::Pointed, TextCorner::Flat].map(|corner| Self { corner, apart }))
    }
}

/// The answers of [`corner_for`] kept: a text is laid out again on every change, and a letter is
/// the same wherever it stands. More letters than this start the store again.
const KEPT: usize = 4096;

/// The outline `loops` of one glyph with its too tight curves cut to corners that stay within
/// `noise` of them; `None` where no curve is cut.
pub(crate) fn cut(loops: &[Vec<Seg2>], noise: f64, how: Cut) -> Option<Vec<Vec<Seg2>>> {
    let (out, curves) = cut_curves(loops, noise, how);
    (!curves.is_empty()).then_some(out)
}

/// [`cut`] of the glyph `turned` with the answer found for it `upright`: `None`, leaving the letter
/// as drawn, unless the same curves, by contour and place in it, are cut in both. The boxes the cut
/// is checked with turn with the letter, so a turned one can come out differently.
pub(crate) fn cut_as(upright: &[Vec<Seg2>], turned: &[Vec<Seg2>], noise: f64, how: Cut) -> Option<Vec<Vec<Seg2>>> {
    if !upright.iter().map(Vec::len).eq(turned.iter().map(Vec::len)) {
        return None;
    }
    let (_, wanted) = cut_curves(upright, noise, how);
    let (out, curves) = cut_curves(turned, noise, how);
    (!curves.is_empty() && curves == wanted).then_some(out)
}

/// The outline with the cut made, and the curves it cut: each one's contour and place there.
fn cut_curves(loops: &[Vec<Seg2>], noise: f64, how: Cut) -> (Vec<Vec<Seg2>>, Vec<(usize, usize)>) {
    let mut curves = Vec::new();
    let mut out = Vec::with_capacity(loops.len());
    for (index, contour) in loops.iter().enumerate() {
        let mut others: Vec<Vec<Seg2>> = loops.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, l)| l.clone()).collect();
        let count = contour.len();
        let mut cleaned = Vec::with_capacity(count);
        for (at, segment) in contour.iter().enumerate() {
            // A corner may not reach the rest of its own contour either; the two segments
            // beside the cubic meet it at its ends.
            let pieces = if let Seg2::Cubic { p0, p1, p2, p3 } = *segment {
                let beside = [at, (at + 1) % count, (at + count - 1) % count];
                others.push(contour.iter().enumerate().filter(|(i, _)| !beside.contains(i)).map(|(_, s)| *s).collect());
                let pieces = solidcraft_geom::cubic_cleanup_corners([p0, p1, p2, p3], noise, how.apart, &others, how.corner);
                others.pop();
                pieces
            } else {
                None
            };
            if let Some(pieces) = pieces {
                curves.push((index, at));
                cleaned.extend(pieces);
            } else {
                cleaned.push(*segment);
            }
        }
        out.push(cleaned);
    }
    (out, curves)
}

#[cfg(test)]
thread_local! {
    /// How many answers [`corner_for`] has worked out, not found kept, on this thread.
    pub(crate) static WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The corners the glyph `loops`, `height` mm high, needs to extrude: `None` when the kernel
/// takes it as it is, and when no corner helps. A cut outline is taken only when it extrudes to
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
    let cuttable = [TextCorner::Pointed, TextCorner::Flat].iter().any(|corner| cut(loops, noise, Cut::shortest(*corner)).is_some());
    if !cuttable || bodies(loops, height)?.is_some() {
        return Ok(None);
    }
    let parts = parts(loops);
    for how in Cut::all(noise) {
        if let Some(cut) = cut(loops, noise, how)
            && bodies(&cut, height)? == Some(parts)
        {
            return Ok(Some(how));
        }
    }
    Ok(None)
}

/// How many bodies the glyph extrudes to, its profiles found as a sketch's are; `None` when it
/// has none, the kernel refuses them or a body fails the check a feature's result has to pass: a
/// step may leave that check to the end of the feature, so it is made here.
fn bodies(loops: &[Vec<Seg2>], height: f64) -> Result<Option<usize>> {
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
    let checked = solidcraft_kernel::extrude(&Plane::XY, &regions, 0.0, height).and_then(|bodies| {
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

    /// #39380: the glyph's cubic has a very short handle, so it passes over the line before it
    /// 3e-5 mm from their corner. When the kernel cut such a curve there by itself, it made a body
    /// with no volume that passed for sound, and the letter stayed as drawn. It gets its corner.
    #[test]
    fn a_letter_crossing_itself_beside_a_corner_gets_a_sharp_one() {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let glyph = vec![vec![
            Seg2::Line { a: p(7.649, 1.828), b: p(0.73, 8.83) },
            Seg2::Line { a: p(0.73, 8.83), b: p(12.239, 17.892) },
            Seg2::Cubic { p0: p(12.239, 17.892), p1: p(12.228, 17.899), p2: p(16.107, 9.461), p3: p(18.64, 7.057) },
            Seg2::Cubic { p0: p(18.64, 7.057), p1: p(15.387, 4.553), p2: p(10.808, 4.696), p3: p(7.649, 1.828) },
        ]];
        let (height, noise) = (19.05, 19.05 / 500.0);
        assert_eq!(bodies(&glyph, height).unwrap(), None, "as drawn");
        let how = corner_for(&glyph, noise, height).unwrap().expect("a corner");
        let cut = cut(&glyph, noise, how).expect("the curve cut");
        assert_eq!(bodies(&cut, height).unwrap(), Some(1), "with the corner");
    }
}
