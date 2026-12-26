//! Not upstream: flat strips beside each other whose insets close one after another, taken out
//! of an inset together (solidcraft#41074).
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** A row of plane strips, all parallel to one direction, runs between two plane
//! faces A and B: the small faces of a spike's flank, or of a rounded step drawn with flats. In
//! the section across them, inset by `d`, one strip shrinks to nothing first. Its neighbours
//! meet from then on, and the next strip, which kept its width beside the first one, can lose
//! it beside the face past it. `eliminated_strip` and `short_wall` look at a strip between the
//! neighbours the body has, so they take the first out and keep the second, which then runs
//! backwards: its inset leads the cavity out through the wall of A.
//!
//! **How it is decided** ([`closed`]). The planes are parallel to one direction, so each corner
//! of the section moves along a line at a constant rate, and the width of a side between two
//! others is linear in the distance. The strips are the straight skeleton's edge events
//! (`eliminated_strip`), taken in their order, each making the closed side's neighbours adjacent.
//! The section is followed round the body, or as far as its faces are such strips ([`section`]).
//!
//! **What is built.** Where two or more strips beside each other close and the faces A and B at
//! the ends of the row are left, the strips get no offset face, and the insets of A and B are
//! mated across the row, as across one strip. The row's ends lie on two caps. On each, the
//! strips' end edges are made one before the mating, and that one is squeezed out as a single
//! strip's end is.
//!
//! **Where it declines.** A row beside an open face of a shell is left as it was
//! (`eliminated_strip::beside_opening`). So is one whose strips do not end on the same two plane
//! caps, and one whose A and B do not cross. A run is of use only where every other side of the
//! section that closes is taken out as well, one by one: one that is kept runs backwards. That
//! inset is refused, and the shell made as it was before (`shell_brep_simple_reporting`).
//!
//! **What is proved.** The events say which sides are left, not whether sides far from each other
//! have met. Where the section goes round the body, the outline of the sides left is known, and
//! it is the cavity's where it does not cross itself ([`apart`]). Where that is not shown, the
//! caller checks the wall of the shell instead (`shell_brep_simple_reporting`).
//!
//! Deviations: none (no upstream counterpart). No recursion; a section has at most [`MOST`]
//! sides and each event takes one away.

use std::collections::BTreeSet;

use super::consumed::{plane, Plane};
use super::eliminated_strip::neighbour;
use super::short_wall::ruling;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::closing_run";
/// The most sides of a section followed.
const MOST: usize = 256;

/// Strips beside each other that close, in their order round the body.
#[derive(Debug)]
pub(super) struct Run {
    /// Each with its two rails, the edges beside the strips or faces next to it.
    pub(super) strips: Vec<(FaceId, [EdgeId; 2])>,
    /// On each cap, the first strip's end edge with each other strip's, in order.
    pub(super) ends: Vec<(EdgeId, EdgeId)>,
    /// Every face of the section that closes, these strips and any elsewhere.
    pub(super) closed: Vec<FaceId>,
    /// Whether the section goes round the body and what is left of it does not cross itself
    /// ([`apart`]).
    pub(super) proved: bool,
}

/// A side of the section, a plane face of the body. The first and the last of a section that does
/// not close on itself can have other edges than two rails and two ends, and have no `strip`.
#[derive(Clone, Copy)]
struct Side {
    face: FaceId,
    plane: Plane,
    strip: Option<Strip>,
}

#[derive(Clone, Copy)]
struct Strip {
    rails: [EdgeId; 2],
    /// The end edges with the faces beyond them, on the same cap for the same place.
    ends: [(EdgeId, FaceId); 2],
}

/// A side's line `normal . x = offset - moves * d` in the section, its normal out of the material.
#[derive(Clone, Copy)]
struct Line {
    normal: [f64; 2],
    offset: f64,
    moves: f64,
}

impl Line {
    fn at(self, d: f64) -> f64 {
        self.offset - self.moves * d
    }

    /// Where this line crosses `other`, both moved by `d`, as the length along this one a quarter
    /// turn on from its normal; `None` where they are parallel within the sine `parallel`.
    fn crossing(self, other: Self, d: f64, parallel: f64) -> Option<f64> {
        let ([a, b], [c, e]) = (self.normal, other.normal);
        let sine = a * e - b * c;
        let along = (other.at(d) - self.at(d) * (a * c + b * e)) / sine;
        (sine.abs() > parallel && along.is_finite()).then_some(along)
    }

    /// The width of this line from `before` to `after`, all moved by `d`.
    fn width(self, before: Self, after: Self, d: f64, parallel: f64) -> Option<f64> {
        Some(self.crossing(after, d, parallel)? - self.crossing(before, d, parallel)?)
    }
}

/// Which of the sides `lines` close by the distance `d`, by more than `tol` (the module notes).
/// They lie in the order of the section, which closes on itself where `ring`; the first and the
/// last of one that does not are left. `None` where the section cannot be told.
fn closed(lines: &[Line], ring: bool, d: f64, tol: f64, parallel: f64) -> Option<BTreeSet<usize>> {
    let mut left: Vec<(usize, Line)> = lines.iter().copied().enumerate().collect();
    let mut gone = BTreeSet::new();
    // which way round the section runs
    let mut way = 0.0;
    let mut since = 0.0_f64;
    for _ in 0..lines.len() {
        let around: Vec<_> = if ring {
            let ends = (left.last().into_iter(), left.first().into_iter());
            ends.0.chain(&left).chain(ends.1).copied().collect()
        } else {
            left.clone()
        };
        let mut first: Option<(usize, f64)> = None;
        for three in around.windows(3) {
            let [(_, a), (i, b), (_, c)] = three else {
                continue;
            };
            let widths = b
                .width(*a, *c, 0.0, parallel)
                .zip(b.width(*a, *c, d, parallel));
            let Some((now, then)) = widths else {
                // two neighbours on parallel planes, which never cross
                if gone.is_empty() {
                    return None;
                }
                continue;
            };
            if gone.is_empty() {
                if way == 0.0 {
                    way = now.signum();
                }
                if way * now <= tol {
                    return None;
                }
            }
            let (now, then) = (way * now, way * then);
            if then < -tol {
                let at = if now > 0.0 {
                    (d * now / (now - then)).max(since)
                } else {
                    since
                };
                if first.is_none_or(|(_, least)| at < least) {
                    first = Some((*i, at));
                }
            }
        }
        let Some((i, at)) = first else {
            return Some(gone);
        };
        since = at;
        gone.insert(i);
        left.retain(|(j, _)| *j != i);
        if left.len() < 3 {
            return None;
        }
    }
    None
}

/// Whether the outline of the sides `lines`, in their order round it and moved by `d`, keeps its
/// sides that are not neighbours more than `tol` apart: it does not cross itself then.
fn apart(lines: &[Line], d: f64, tol: f64, parallel: f64) -> bool {
    let after = lines.iter().cycle().skip(1);
    let corners: Option<Vec<[f64; 2]>> = lines
        .iter()
        .zip(after)
        .map(|(line, next)| {
            let along = line.crossing(*next, d, parallel)?;
            let ([a, b], c) = (line.normal, line.at(d));
            Some([c * a - along * b, c * b + along * a])
        })
        .collect();
    let Some(corners) = corners else {
        return false;
    };
    let ends = corners.iter().copied().cycle().skip(1);
    let sides: Vec<[[f64; 2]; 2]> = corners
        .iter()
        .copied()
        .zip(ends)
        .map(<[_; 2]>::from)
        .collect();
    let last = sides.len().saturating_sub(1);
    sides.iter().enumerate().all(|(i, a)| {
        let others = sides.iter().enumerate().skip(i + 2);
        others
            .filter(|(j, _)| i > 0 || *j < last)
            .all(|(_, b)| !crosses(*a, *b) && gap(*a, *b) > tol)
    })
}

/// Which side of the line from `a` to `b` the point `x` is on.
fn side_of([a, b]: [[f64; 2]; 2], x: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (x[1] - a[1]) - (b[1] - a[1]) * (x[0] - a[0])
}

/// Whether the segments `a` and `b` cross, each with its ends on either side of the other.
fn crosses(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    side_of(a, b[0]) * side_of(a, b[1]) < 0.0 && side_of(b, a[0]) * side_of(b, a[1]) < 0.0
}

/// The distance between two segments that do not cross: that of one's end from the other.
fn gap(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> f64 {
    let from = |[p, q]: [[f64; 2]; 2], x: [f64; 2]| {
        let (u, w) = ([q[0] - p[0], q[1] - p[1]], [x[0] - p[0], x[1] - p[1]]);
        let part = (u[0] * w[0] + u[1] * w[1]) / (u[0] * u[0] + u[1] * u[1]);
        // (a segment of no length is its first end)
        let part = if part.is_nan() {
            0.0
        } else {
            part.clamp(0.0, 1.0)
        };
        let off = [w[0] - part * u[0], w[1] - part * u[1]];
        (off[0] * off[0] + off[1] * off[1]).sqrt()
    };
    from(a, b[0])
        .min(from(a, b[1]))
        .min(from(b, a[0]))
        .min(from(b, a[1]))
}

/// The four-edged plane face `f` as a strip between the edge `rail` and the one across from it,
/// with the face beyond that one; `None` for any other face.
fn strip(b: &Brep, f: FaceId, rail: EdgeId) -> Result<Option<(Strip, FaceId)>> {
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    if uses.len() != 4 {
        return Ok(None);
    }
    let mut around = Vec::new();
    for u in uses {
        let Some(beyond) = neighbour(b, f, u)? else {
            return Ok(None);
        };
        around.push(beyond);
    }
    let Some(from) = around.iter().position(|&(e, _)| e == rail) else {
        return Ok(None);
    };
    // from the rail on, and round to it
    let around: Vec<_> = around.iter().cycle().skip(from).take(4).copied().collect();
    let [(first, _), right, (across, next), left] = around.as_slice() else {
        return Ok(None);
    };
    Ok(Some((
        Strip {
            rails: [*first, *across],
            ends: [*right, *left],
        },
        *next,
    )))
}

/// The sides from the strip `p` on over its edge `rail`, `p` the first, each a plane parallel to
/// `v` within the sine `slack`, and whether they come back to `p`. The last has no strip where the
/// section goes on over another kind of face. `None` where there are more than [`MOST`]: their
/// rails are `seen` then, so that a long section is not followed again from each of its sides.
fn followed(
    b: &Brep,
    p: FaceId,
    rail: EdgeId,
    v: Vec3,
    slack: f64,
    seen: &mut BTreeSet<EdgeId>,
) -> Result<Option<(Vec<Side>, bool)>> {
    let mut sides: Vec<Side> = Vec::new();
    let (mut f, mut from) = (p, rail);
    while sides.len() < MOST {
        let Some(own) = plane(b, f)?.filter(|own| own.normal.dot(v).abs() <= slack) else {
            return Ok(Some((sides, false)));
        };
        let found = strip(b, f, from)?;
        sides.push(Side {
            face: f,
            plane: own,
            strip: found.map(|(strip, _)| strip),
        });
        let Some((Strip { rails: [_, to], .. }, next)) = found else {
            return Ok(Some((sides, false)));
        };
        if next == p {
            return Ok(Some((sides, to == rail)));
        }
        (f, from) = (next, to);
    }
    seen.extend(rails(&sides));
    Ok(None)
}

/// The rails of the strips among `sides`.
fn rails(sides: &[Side]) -> impl Iterator<Item = EdgeId> + '_ {
    let strips = sides.iter().filter_map(|side| side.strip);
    strips.flat_map(|strip| strip.rails)
}

/// The section through the strip `p` with the rail `rail`: its sides in order, and whether it
/// closes on itself.
fn section(
    b: &Brep,
    p: FaceId,
    rail: EdgeId,
    v: Vec3,
    slack: f64,
    seen: &mut BTreeSet<EdgeId>,
) -> Result<Option<(Vec<Side>, bool)>> {
    let Some((ahead, ring)) = followed(b, p, rail, v, slack, seen)? else {
        return Ok(None);
    };
    let Some(Strip { rails: [_, to], .. }) = ahead.first().and_then(|side| side.strip) else {
        return Ok(None);
    };
    if ring {
        return Ok(Some((ahead, true)));
    }
    let Some((behind, false)) = followed(b, p, to, v, slack, seen)? else {
        return Ok(None);
    };
    // read the other way round, each strip's rails and caps change places
    let mut sides: Vec<Side> = behind
        .into_iter()
        .skip(1)
        .map(|side| Side {
            strip: side.strip.map(|s| Strip {
                rails: [s.rails[1], s.rails[0]],
                ends: [s.ends[1], s.ends[0]],
            }),
            ..side
        })
        .collect();
    sides.reverse();
    sides.extend(ahead);
    let faces: BTreeSet<FaceId> = sides.iter().map(|side| side.face).collect();
    Ok((faces.len() == sides.len()).then_some((sides, false)))
}

/// The runs of closed strips of `b` inset by `d`, `unmoved` the faces that stay where they are
/// and `parallel` the sine of the tangency tolerance.
///
/// # Errors
///
/// Those of the topology queries; a cancellation.
pub(super) fn find(
    k: &Kernel,
    b: &Brep,
    d: f64,
    parallel: f64,
    unmoved: &[FaceId],
) -> Result<Vec<Run>> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<EdgeId> = BTreeSet::new();
    let mut taken: BTreeSet<FaceId> = BTreeSet::new();
    let Some(outside) = b.infinite_region() else {
        return Ok(out);
    };
    for p in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let Some(fu) = face2::outer_faceuse(b, p)? else {
            continue;
        };
        let Some(shell) = b.faceuse(fu)?.shell else {
            continue;
        };
        // on the body's outside, as the strips taken out one by one
        if b.shell(shell)?.region != Some(outside) || plane(b, p)?.is_none() {
            continue;
        }
        let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
            continue;
        };
        let uses = eu::loopuse_edgeuses(b, *lu)?;
        if uses.len() != 4 {
            continue;
        }
        for &u in uses.iter().take(2) {
            let Some(rail) = eu::edge(b, u)?.filter(|e| !seen.contains(e)) else {
                continue;
            };
            let Some((origin, v, length)) = ruling(b, rail)? else {
                continue;
            };
            let slack = b.tolerance() / length;
            let Some((sides, ring)) = section(b, p, rail, v, slack, &mut seen)? else {
                continue;
            };
            seen.extend(rails(&sides));
            for run in runs(
                &sides,
                ring,
                origin,
                v,
                [d, b.tolerance(), parallel],
                unmoved,
            ) {
                if caps_are_flat(b, &sides, &run)?
                    && !run.strips.iter().any(|(f, _)| taken.contains(f))
                {
                    taken.extend(run.strips.iter().map(|(f, _)| *f));
                    out.push(run);
                }
            }
        }
    }
    Ok(out)
}

/// Whether the caps the strips of `run` end on are plane faces.
fn caps_are_flat(b: &Brep, sides: &[Side], run: &Run) -> Result<bool> {
    let first = run.strips.first().map(|(f, _)| *f);
    let side = sides.iter().find(|side| Some(side.face) == first);
    let Some(strip) = side.and_then(|side| side.strip) else {
        return Ok(false);
    };
    for (_, cap) in strip.ends {
        if plane(b, cap)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The runs of the section `sides` across `v` ([`find`]).
fn runs(
    sides: &[Side],
    ring: bool,
    origin: Point3,
    v: Vec3,
    [d, tol, parallel]: [f64; 3],
    unmoved: &[FaceId],
) -> Vec<Run> {
    let Some(x) = sides.first().and_then(|side| {
        let n = side.plane.normal;
        (n - v * n.dot(v)).unitize().ok()
    }) else {
        return Vec::new();
    };
    let y = v.cross(x);
    let lines: Vec<Line> = sides
        .iter()
        .map(|side| {
            let n = side.plane.normal;
            Line {
                normal: [n.dot(x), n.dot(y)],
                offset: n.dot(side.plane.origin - origin),
                moves: if unmoved.contains(&side.face) {
                    0.0
                } else {
                    1.0
                },
            }
        })
        .collect();
    let Some(gone) = closed(&lines, ring, d, tol, parallel) else {
        return Vec::new();
    };
    let left: Vec<Line> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, line)| *line)
        .collect();
    let proved = ring && apart(&left, d, tol, parallel);
    let count = sides.len();
    let next = |i: usize| if i + 1 < count { i + 1 } else { 0 };
    let mut out = Vec::new();
    // each side that is left, with the closed ones after it
    for from in (0..count).filter(|i| !gone.contains(i)) {
        let mut row = Vec::new();
        let mut to = next(from);
        while gone.contains(&to) {
            row.push(to);
            to = next(to);
        }
        if row.len() < 2 {
            continue;
        }
        let beside = [from, to].map(|i| sides.get(i).zip(lines.get(i)));
        let [Some((a, first)), Some((b, last))] = beside else {
            continue;
        };
        if unmoved.contains(&a.face)
            || unmoved.contains(&b.face)
            || first.crossing(*last, d, parallel).is_none()
        {
            continue;
        }
        let row: Vec<Side> = row.iter().filter_map(|&i| sides.get(i).copied()).collect();
        if row.iter().any(|side| unmoved.contains(&side.face)) {
            continue;
        }
        let closed = || gone.iter().filter_map(|&i| sides.get(i)).map(|s| s.face);
        out.extend(run_of(&row, closed().collect(), proved));
    }
    out
}

/// The closed sides `row` as a run, `closed` all that close with them; `None` where they do not end
/// on the same two caps.
fn run_of(row: &[Side], closed: Vec<FaceId>, proved: bool) -> Option<Run> {
    let first = row.first()?.strip?;
    let [near, far] = first.ends;
    let mut ends = [Vec::new(), Vec::new()];
    let mut strips = Vec::new();
    for side in row {
        let strip = side.strip?;
        let [(e1, g1), (e2, g2)] = strip.ends;
        if g1 != near.1 || g2 != far.1 || g1 == g2 {
            return None;
        }
        if !strips.is_empty() {
            ends[0].push((near.0, e1));
            ends[1].push((far.0, e2));
        }
        strips.push((side.face, strip.rails));
    }
    Some(Run {
        strips,
        ends: ends.concat(),
        closed,
        proved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sides of the outline `at`, the material on its left, none open.
    fn outline(at: &[[f64; 2]]) -> Vec<Line> {
        at.iter()
            .zip(at.iter().cycle().skip(1))
            .map(|(a, b)| {
                let (x, y) = (b[0] - a[0], b[1] - a[1]);
                let long = (x * x + y * y).sqrt();
                let normal = [y / long, -x / long];
                Line {
                    normal,
                    offset: normal[0] * a[0] + normal[1] * a[1],
                    moves: 1.0,
                }
            })
            .collect()
    }

    /// solidcraft#41074: a spike whose flank is three flats. The first closes at 0.2025, where the
    /// lines of the three sides about it meet in a point, and only then the second, at 0.4296,
    /// between the spike's back and the third.
    #[test]
    fn a_spikes_flats_close_one_after_the_other() {
        let sides = outline(&[
            [0.0, 0.0],
            [16.346, 0.0],
            [16.346, 7.881],
            [15.973, 7.006],
            [15.67, 6.71],
            [14.689, 6.264],
            [13.664, 7.715],
            [0.0, 7.715],
        ]);
        // where three inset lines pass through one point
        let meet = |i: usize, j: usize, l: usize| {
            let (a, b, c) = (sides[i], sides[j], sides[l]);
            let now = b.width(a, c, 0.0, 1e-6).unwrap();
            now / (now - b.width(a, c, 1.0, 1e-6).unwrap())
        };
        let (first, second) = (meet(1, 2, 3), meet(1, 3, 4));
        assert!((first - 0.2025).abs() < 1e-4 && (second - 0.4296).abs() < 1e-4);
        let gone = |d| closed(&sides, true, d, 1e-9, 1e-6).unwrap();
        assert!(gone(first - 1e-6).is_empty());
        assert_eq!(gone(first + 1e-6), BTreeSet::from([2]));
        assert_eq!(gone(second - 1e-6), BTreeSet::from([2]));
        assert_eq!(gone(second + 1e-6), BTreeSet::from([2, 3]));
        assert_eq!(gone(1.911), BTreeSet::from([2, 3]));
    }

    /// The walls of a dumb-bell's neck pass each other: no side closes, but the outline crosses
    /// itself.
    #[test]
    fn an_outline_whose_far_sides_have_met_is_not_apart() {
        let sides = outline(&[
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.5],
            [6.0, 1.5],
            [6.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [6.0, 4.0],
            [6.0, 2.5],
            [4.0, 2.5],
            [4.0, 4.0],
            [0.0, 4.0],
        ]);
        assert!(apart(&sides, 0.4, 1e-9, 1e-6));
        assert!(!apart(&sides, 0.6, 1e-9, 1e-6));
        assert!(closed(&sides, true, 0.6, 1e-9, 1e-6).unwrap().is_empty());
    }

    /// The sides of a square close all at once, and leave nothing.
    #[test]
    fn a_square_closes_whole_or_not_at_all() {
        let sides = outline(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
        assert!(closed(&sides, true, 1.9, 1e-9, 1e-6).unwrap().is_empty());
        assert!(closed(&sides, true, 2.1, 1e-9, 1e-6).is_none());
    }
}
