//! Where a dimension's text snaps while it is dragged on a drawing's paper (#29986), in paper
//! millimetres. Its line snaps across: to a part offset from what it measures, to whole spacings
//! beyond each parallel dimension beside it, and to fractions of the gap between two of them. Its
//! text snaps along: to the middle between its extension lines.
//!
//! The snaps are worked out once, when a drag starts ([`snaps`]), and each frame only finds the
//! nearest one within a zone ([`snapped`]). They are given for the text's centre, the point the
//! drag moves, so the line stands where the snap says once the text is there.

use crate::sort::SliceSort as _;
use cad_values::{Seg2, Vec2};

use crate::vec_geom::Vec2Geom;

/// How far from parallel two unit directions may be (the sine of the angle between them) and still
/// be parallel: a dimension beside another at a slant gives it no snaps.
pub const PARALLEL: f64 = 1e-6;

/// The most dimensions beside the dragged one that give snaps, the nearest first: enough for any
/// stack a sheet draws, and a bound on the work for a sheet crowded with them.
pub const MAX_NEIGHBOURS: usize = 32;

/// The whole spacings each neighbour gives, on each side of it.
pub const STEPS: u8 = 3;

/// The fractions of the gap between two neighbours that snap, as numerator and denominator.
pub const FRACTIONS: [(u8, u8); 5] = [(1, 2), (1, 3), (2, 3), (1, 4), (3, 4)];

/// Two snaps closer than this are one: the first in [`SnapKind`]'s order is kept.
const SAME_MM: f64 = 1e-6;

/// How closely the curved pieces of a part's outline are followed (paper mm): chords lie inside a
/// curve, so the part offset may stand this much nearer it, far below what anyone sees.
const OUTLINE_CHORD_MM: f64 = 0.01;

/// What a snap is, in the order one is kept over another at the same place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SnapKind {
    /// The part offset from the outermost point measured on the dimension's side.
    PartOffset,
    /// Whole spacings from a parallel dimension beside it.
    Spacing {
        /// How many spacings out.
        steps: u8,
    },
    /// A fraction of the gap between two parallel dimensions beside it.
    Fraction {
        /// The fraction's numerator.
        num: u8,
        /// The fraction's denominator.
        den: u8,
    },
    /// The middle between its extension lines, along its line.
    Centre,
}

/// A place the text's centre snaps to: how far across (or along) the dimension's line, from the
/// paper's origin, and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    /// Where, across or along, from the paper's origin.
    pub at: f64,
    /// Why it is there.
    pub kind: SnapKind,
}

/// A dragged dimension's snaps: the unit direction of its line, and the places its text's centre
/// snaps to across that line and along it.
#[derive(Clone, Debug, PartialEq)]
pub struct Snaps {
    /// The unit direction of the dimension's line.
    pub unit: Vec2,
    /// The places across its line, in order.
    pub across: Vec<Snap>,
    /// The places along its line.
    pub along: Vec<Snap>,
    /// The outermost point measured on its line's side, across the line (along `unit.perp()`):
    /// the line is on the [`side`] of it a point on the line is. None without extension lines.
    pub reach: Option<f64>,
}

/// A point after [`snapped`]: where it goes, and the snap it took across and along, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapped {
    /// Where the point goes.
    pub at: Vec2,
    /// The snap it took across, if any.
    pub across: Option<Snap>,
    /// The snap it took along, if any.
    pub along: Option<Snap>,
}

/// What a dimension draws on paper, for [`snaps`]: its dimension line (its two ends), its extension
/// lines (each from the end near what it measures to the end past the line) and its text's centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn<'a> {
    /// Its dimension line's two ends.
    pub line: [Vec2; 2],
    /// Its extension lines, each from its end near what it measures.
    pub extensions: &'a [[Vec2; 2]],
    /// The part's visible outline on paper, as its view draws it: the part offset stands clear of
    /// it on the line's side, within the line's span. Empty when the view's lines aren't known.
    pub outline: &'a [Seg2],
    /// Its text's centre.
    pub text: Vec2,
}

/// The distances that set the snaps, on paper: the part offset, the spacing between parallel
/// dimension lines, and the gap between what is measured and the start of an extension line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distances {
    /// The part offset.
    pub part_offset: f64,
    /// The spacing between parallel dimension lines.
    pub spacing: f64,
    /// The gap before an extension line starts.
    pub gap: f64,
}

/// The snaps of `dragged`, beside the dimension lines `others` (each its two ends): none when its
/// line has no direction or a number is not finite.
///
/// - Across: the part offset beyond the outermost point measured on its side (each extension line's
///   start, less the gap), when it has extension lines; [`STEPS`] spacings either side of each
///   parallel line in `others` whose span along overlaps its own; and [`FRACTIONS`] of the gap
///   between each two of those next to each other. A distance of 0 or less, or not finite, gives
///   none of its snaps.
/// - Along: the middle between its extension lines, or of its line when it has none.
///
/// All of them are for the text's centre: its lift above the line is added across.
pub fn snaps(dragged: Drawn<'_>, others: &[[Vec2; 2]], distances: Distances) -> Option<Snaps> {
    snaps_counted(dragged, others, distances).0
}

/// The work one [`snaps`] does: the straight pieces of the outline it reads (a curve's chords
/// each), and the lines beside it it reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// The straight pieces of the dragged outline read, a curve's chords each.
    pub pieces: usize,
    /// The lines beside it read.
    pub beside: usize,
}

/// [`snaps`], with the [`Work`] it did.
pub fn snaps_counted(
    dragged: Drawn<'_>,
    others: &[[Vec2; 2]],
    distances: Distances,
) -> (Option<Snaps>, Work) {
    let mut work = Work::default();
    let snaps = snaps_working(dragged, others, distances, &mut work);
    (snaps, work)
}

fn snaps_working(
    dragged: Drawn<'_>,
    others: &[[Vec2; 2]],
    distances: Distances,
    work: &mut Work,
) -> Option<Snaps> {
    let [a, b] = dragged.line;
    let unit = (b - a).normalized()?;
    let normal = unit.perp();
    let along = |p: Vec2| p.dot(unit);
    let across = |p: Vec2| p.dot(normal);
    let own = across(a);
    let lift = across(dragged.text) - own;
    if !(own.is_finite() && lift.is_finite()) {
        return None;
    }
    // The span along the line: its extension lines' feet, or its own ends.
    let ends: Vec<f64> = if dragged.extensions.is_empty() {
        vec![along(a), along(b)]
    } else {
        dragged
            .extensions
            .iter()
            .flat_map(|e| e.map(along))
            .collect()
    };
    let lo = ends.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = ends.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !(lo.is_finite() && hi.is_finite()) {
        return None;
    }
    // The outermost point measured on the line's side: each extension line starts a gap past its
    // point, at its first end (the end by the part, as [`Drawn::extensions`] gives it). Not the end
    // farther from the line: a short one's end past the line is the farther.
    let feet: Vec<f64> = dragged
        .extensions
        .iter()
        .map(|&[start, _]| across(start))
        .collect();
    let reach = feet
        .iter()
        .map(|&foot| foot - (own - foot).signum() * distances.gap)
        .fold(None, |best: Option<f64>, x| {
            Some(best.map_or(x, |b| {
                if (x - own).abs() < (b - own).abs() {
                    x
                } else {
                    b
                }
            }))
        });
    let side = side(unit, reach, a);
    // The part offset stands clear of whatever stands farthest out on the line's side within its
    // span: the part's outline there, or what is measured.
    let clear = reach.map(|r| {
        outline_reach(dragged.outline, unit, lo, hi, side, &mut work.pieces)
            .map_or(r, |o| if side * o > side * r { o } else { r })
    });
    work.beside += others.len();
    let beside: Vec<f64> = others
        .iter()
        .filter_map(|&[p, q]| {
            let theirs = (q - p).normalized()?;
            let (from, to) = (along(p).min(along(q)), along(p).max(along(q)));
            (unit.cross(theirs).abs() <= PARALLEL && from < hi && to > lo).then(|| across(p))
        })
        .collect();
    let across = across_snaps(clear, side, own, &beside, distances)
        .into_iter()
        .map(|s| Snap {
            at: s.at + lift,
            ..s
        })
        .collect();
    let along = vec![Snap {
        at: (lo + hi) / 2.0,
        kind: SnapKind::Centre,
    }];
    Some(Snaps {
        unit,
        across,
        along,
        reach,
    })
}

/// The places across a dimension's line that it snaps to, as [`snaps`] lists them, for its line
/// (not its text): `reach` is the outermost point measured on `side` (1 or -1), `own` where its line
/// stands now, and `beside` where each parallel line beside it stands. In order, one per place.
pub fn across_snaps(
    reach: Option<f64>,
    side: f64,
    own: f64,
    beside: &[f64],
    distances: Distances,
) -> Vec<Snap> {
    let usable = |d: f64| d.is_finite() && d > 0.0;
    let mut out = Vec::new();
    if let Some(reach) = reach.filter(|r| r.is_finite())
        && usable(distances.part_offset)
    {
        out.push(Snap {
            at: reach + side * distances.part_offset,
            kind: SnapKind::PartOffset,
        });
    }
    let mut near: Vec<f64> = beside.iter().copied().filter(|x| x.is_finite()).collect();
    near.sort_by_erased(|x, y| (x - own).abs().total_cmp(&(y - own).abs()));
    near.truncate(MAX_NEIGHBOURS);
    if usable(distances.spacing) {
        for &line in &near {
            for steps in 1..=STEPS {
                let by = f64::from(steps) * distances.spacing;
                out.extend([line - by, line + by].map(|at| Snap {
                    at,
                    kind: SnapKind::Spacing { steps },
                }));
            }
        }
    }
    crate::sort::f64_total(&mut near);
    near.dedup_by(|x, y| (*x - *y).abs() <= SAME_MM);
    for pair in near.windows(2) {
        let &[low, high] = pair else { continue };
        for (num, den) in FRACTIONS {
            out.push(Snap {
                at: low + (high - low) * f64::from(num) / f64::from(den),
                kind: SnapKind::Fraction { num, den },
            });
        }
    }
    // One per place, the first kind kept, and none where a line beside it already stands: any line
    // beside it, not only the nearest ones the snaps came from.
    let mut taken: Vec<f64> = beside.iter().copied().filter(|x| x.is_finite()).collect();
    crate::sort::f64_total(&mut taken);
    let stands_at = |at: f64| {
        taken
            .get(taken.partition_point(|&line| line < at - SAME_MM))
            .is_some_and(|&line| line <= at + SAME_MM)
    };
    out.retain(|s| s.at.is_finite() && !stands_at(s.at));
    out.sort_by_erased(|x, y| x.at.total_cmp(&y.at).then(x.kind.cmp(&y.kind)));
    out.dedup_by(|later, kept| (later.at - kept.at).abs() <= SAME_MM);
    out
}

/// How far across a line along `unit` (along `unit.perp()`) the pieces of `outline` reach on `side`
/// (1 or -1), within the span `lo..=hi` along it: each straight piece cut to the span, a curved one
/// followed by chords ([`OUTLINE_CHORD_MM`]). None when no piece with finite ends lies in the span.
fn outline_reach(
    outline: &[Seg2],
    unit: Vec2,
    lo: f64,
    hi: f64,
    side: f64,
    pieces: &mut usize,
) -> Option<f64> {
    let normal = unit.perp();
    let mut best: Option<f64> = None;
    for seg in outline {
        let points = match *seg {
            Seg2::Line { a, b } => vec![a, b],
            _ => crate::sketch::seg_polyline(seg, OUTLINE_CHORD_MM),
        };
        for (&p, &q) in points.iter().zip(points.iter().skip(1)) {
            *pieces += 1;
            let (u, v) = (p.dot(unit), q.dot(unit));
            if !(p.is_finite() && q.is_finite()) {
                continue;
            }
            // The part of p..q within the span, by where along it the span's ends fall.
            let (t0, t1) = if u == v {
                (0.0, if (lo..=hi).contains(&u) { 1.0 } else { -1.0 })
            } else {
                let (x, y) = ((lo - u) / (v - u), (hi - u) / (v - u));
                (x.min(y).max(0.0), x.max(y).min(1.0))
            };
            if t0 > t1 {
                continue;
            }
            for t in [t0, t1] {
                let x = (p + (q - p) * t).dot(normal);
                best = Some(best.map_or(x, |b| if side * x > side * b { x } else { b }));
            }
        }
    }
    best
}

/// The side of what a dimension measures that `p` is on, across its line along `unit`, as 1 or -1:
/// `reach` is [`Snaps::reach`]; on it, or with none, 1. Its line snaps only on its own side, so a line
/// moved to the other side asks for its snaps again.
pub fn side(unit: Vec2, reach: Option<f64>, p: Vec2) -> f64 {
    let across = p.dot(unit.perp());
    reach.map_or(1.0, |r| if across >= r { 1.0 } else { -1.0 })
}

/// How far a dimension's line moves when its text moves by `by`, on a line running along `unit`:
/// the part of `by` across it. The part along slides the text on the line, which stays.
pub fn line_moved_by(unit: Vec2, by: Vec2) -> Vec2 {
    let normal = unit.perp();
    normal * by.dot(normal)
}

/// Extension line `extension`, from its end by the part as [`Drawn::extensions`] gives it, as it
/// stands once its dimension line has moved by `shift` across it: the end at the dimension line
/// moves with it, the end by the part stays.
pub fn extension_moved(extension: [Vec2; 2], shift: Vec2) -> [Vec2; 2] {
    let [by_part, at_line] = extension;
    [by_part, at_line + shift]
}

/// `p` moved onto the nearest snap within `zone` across the line along `unit`, and the nearest
/// within `zone` along it, each on its own: unmoved on a side with none in reach. A zone of 0 or
/// less, or a number that is not finite, snaps nothing.
pub fn snapped(p: Vec2, unit: Vec2, across: &[Snap], along: &[Snap], zone: f64) -> Snapped {
    let normal = unit.perp();
    let (x, y) = (p.dot(unit), p.dot(normal));
    let near = |snaps: &[Snap], at: f64| {
        if !(zone.is_finite() && zone > 0.0 && at.is_finite()) {
            return None;
        }
        snaps
            .iter()
            .filter(|s| (s.at - at).abs() <= zone)
            .min_by(|s, t| (s.at - at).abs().total_cmp(&(t.at - at).abs()))
            .copied()
    };
    let (on_across, on_along) = (near(across, y), near(along, x));
    let by_across = on_across.map_or(0.0, |s| s.at - y);
    let by_along = on_along.map_or(0.0, |s| s.at - x);
    Snapped {
        at: p + normal * by_across + unit * by_along,
        across: on_across,
        along: on_along,
    }
}

#[cfg(test)]
#[path = "dimension_snap_tests.rs"]
mod tests;
