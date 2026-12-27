//! Paper placement, retained fragments and break marks for parallel breaks.
use super::{BreakMap, Invalid, Result};
use crate::Aabb2;
use crate::prelude::*;
use crate::vec_geom::EPS;
use cad_values::{Seg2, Vec2};

/// A uniform model-plane-to-paper scale and the paper position of the plane origin.
pub struct Placement {
    origin: Vec2,
    factor: f64,
}

impl Placement {
    /// Build a placement from a finite origin and a positive, finite scale.
    pub fn new(origin: Vec2, factor: f64) -> Result<Self> {
        if !origin.is_finite() || !factor.is_finite() || factor <= 0.0 {
            return Err(Invalid(
                "a paper placement needs a finite origin and positive scale",
            ));
        }
        Ok(Self { origin, factor })
    }

    fn on_paper(&self, p: Vec2) -> Vec2 {
        p * self.factor + self.origin
    }
}

/// The band order fixes the retained side. Reversing or scaling the axis gives the same break.
pub fn same_shortening_axis(a: [f64; 2], b: [f64; 2]) -> bool {
    let (Some(a), Some(b)) = (Vec2::from(a).normalized(), Vec2::from(b).normalized()) else {
        return false;
    };
    a.cross(b).abs() <= 1e-12
}

/// A point in the unbroken frame's paper coordinates, shortened on that same frame.
pub fn paper_point(frame: &Placement, map: &BreakMap, paper: Vec2) -> Result<Option<Vec2>> {
    let by = frame.origin;
    let model = (paper - by) / frame.factor;
    map.to_paper(model).map(|p| p.map(|p| p + by))
}

/// A displayed point in the original model plane. An empty paper gap has no point.
pub fn model_point(frame: &Placement, map: Option<&BreakMap>, paper: Vec2) -> Result<Option<Vec2>> {
    if !paper.is_finite() {
        return Err(Invalid("a displayed point must be finite"));
    }
    let local = paper - frame.origin;
    map.map_or_else(|| Ok(Some(local / frame.factor)), |map| map.to_model(local))
}

/// Whether the straight line through unbroken paper points `a` and `b` is shown in its own
/// direction on the broken view ([`BreakMap::keeps_direction`]).
pub fn keeps_direction(frame: &Placement, map: &BreakMap, a: Vec2, b: Vec2) -> Result<bool> {
    let by = frame.origin;
    map.keeps_direction((a - by) / frame.factor, (b - by) / frame.factor)
}

/// Retained pieces of an unbroken straight paper segment, in displayed paper coordinates.
pub fn line(frame: &Placement, map: &BreakMap, a: Vec2, b: Vec2) -> Result<Vec<[Vec2; 2]>> {
    if a == b {
        return Ok(Vec::new());
    }
    let by = frame.origin;
    let factor = frame.factor;
    map.line((a - by) / factor, (b - by) / factor)
        .map(|parts| parts.into_iter().map(|[a, b]| [a + by, b + by]).collect())
}

/// Displayed where a removed part of a stroke meets a break line: an end of a removed part
/// within [`ON_LINE_MM`] on paper of a break line (as near as the break marks take an end to be
/// on one), moved as the line's kept side moves.
fn cut_point(frame: &Placement, map: &BreakMap, model: Vec2) -> Result<Option<Vec2>> {
    let reach = ON_LINE_MM / frame.factor;
    let coordinate = model.dot(map.normal());
    let nearest = map
        .bands()
        .iter()
        .flat_map(|band| [band.start, band.end])
        .min_by(|a, b| (coordinate - a).abs().total_cmp(&(coordinate - b).abs()));
    let Some(line) = nearest.filter(|line| (coordinate - line).abs() <= reach) else {
        return Ok(None);
    };
    // The line itself is on its kept side: a band's start below it, its end above.
    let Some(shift) = map.shift_at(line) else {
        return Ok(None);
    };
    Ok(Some(map.translated(model, shift)? + frame.origin))
}

/// A straight paper step cut at the breaks: its retained pieces, as [`line`] gives them, and its
/// cut points ([`cut_point`]). A step too short for the map to give it a direction (its model
/// length within `EPS`) is not clipped: it is kept or removed whole by its middle, and moved as
/// its side moves, so the stroke it is part of stays connected.
fn straight_step(
    frame: &Placement,
    map: &BreakMap,
    a: Vec2,
    b: Vec2,
) -> Result<(Vec<[Vec2; 2]>, Vec<Vec2>)> {
    if a == b {
        return Ok((Vec::new(), Vec::new()));
    }
    let (from, to) = (
        (a - frame.origin) / frame.factor,
        (b - frame.origin) / frame.factor,
    );
    if !from.is_finite() || !to.is_finite() {
        return Err(Invalid("a line of a broken view is not finite"));
    }
    let normal = map.normal();
    let delta = to - from;
    let mut cuts = Vec::new();
    if delta.len() <= EPS {
        let middle = (from + delta * 0.5).dot(normal);
        return if let Some(shift) = map.shift_at(middle) {
            let moved = map.axis * (shift / map.projection);
            Ok((vec![[a - moved, b - moved]], cuts))
        } else {
            for end in [from, to] {
                cuts.extend(cut_point(frame, map, end)?);
            }
            Ok((Vec::new(), cuts))
        };
    }
    // Where the step crosses a break line, as `BreakMap::line` finds it, and which of the
    // stretches between are removed.
    let (start, step) = (from.dot(normal), delta.dot(normal));
    let mut at = vec![0.0, 1.0];
    if step != 0.0 {
        for band in map.bands() {
            for line in [band.start, band.end] {
                let t = (line - start) / step;
                if t > 0.0 && t < 1.0 {
                    at.push(t);
                }
            }
        }
    }
    crate::sort::f64_total(&mut at);
    at.dedup();
    for pair in at.windows(2) {
        if let (Some(&t0), Some(&t1)) = (pair.first(), pair.get(1))
            && map
                .shift_at(start + step * (t0 + (t1 - t0) * 0.5))
                .is_none()
        {
            for t in [t0, t1] {
                cuts.extend(cut_point(frame, map, from + delta * t)?);
            }
        }
    }
    Ok((line(frame, map, a, b)?, cuts))
}

/// The retained pieces of an analytic circular arc, in the arc's order, each moved as its side
/// of the breaks moves. The arc is split exactly where its circle crosses a break line; a piece
/// inside a removed band is left out, and the others keep the arc's radius and direction. An
/// arc that only touches a break line is not split there.
pub fn arc(frame: &Placement, map: &BreakMap, arc: &Seg2) -> Result<Vec<Seg2>> {
    Ok(arc_pieces(frame, map, arc)?
        .0
        .into_iter()
        .map(|piece| piece.seg)
        .collect())
}

/// A retained piece of an arc.
struct ArcPiece {
    seg: Seg2,
    /// A displayed point inside the piece and on no break line, for the break marks to tell
    /// which way the piece goes from an end.
    inside: Vec2,
}

/// An arc's retained pieces and its cut points ([`cut_point`]).
fn arc_pieces(frame: &Placement, map: &BreakMap, arc: &Seg2) -> Result<(Vec<ArcPiece>, Vec<Vec2>)> {
    use std::f64::consts::TAU;
    let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *arc
    else {
        return Err(Invalid("only a circular arc can be split as an arc"));
    };
    crate::sketch::check_arc(center, radius, start, sweep, map.paper_limit).map_err(Invalid)?;
    // The circle in the model plane, where the bands are.
    let middle = (center - frame.origin) / frame.factor;
    let size = radius / frame.factor;
    let normal = map.normal();
    let towards = crate::det::atan2(normal.y, normal.x);
    let (turn, direction) = (sweep.abs(), sweep.signum());
    // The roundoff the map allows a point near a break line, as an angle on this circle:
    // crossings closer than that to each other or to an end of the arc are not cuts.
    let model_tolerance = map.paper_tolerance / frame.factor;
    let angle_tolerance = (model_tolerance / size).max(64.0 * f64::EPSILON * (1.0 + start.abs()));
    let mut inner = Vec::new();
    for band in map.bands() {
        for line in [band.start, band.end] {
            // Where normal . (middle + size (cos t, sin t)) = line: cos(t - towards) = reach.
            let reach = (line - middle.dot(normal)) / size;
            if !reach.is_finite() || reach.abs() >= 1.0 {
                continue;
            }
            let half = crate::det::acos(reach);
            for crossing in [towards + half, towards - half] {
                let along = ((crossing - start) * direction).rem_euclid(TAU);
                if along > angle_tolerance && along < turn - angle_tolerance {
                    inner.push(along);
                }
            }
        }
    }
    crate::sort::f64_total(&mut inner);
    inner.dedup_by(|later, earlier| *later - *earlier <= angle_tolerance);
    let cuts: Vec<f64> = std::iter::once(0.0)
        .chain(inner)
        .chain(std::iter::once(turn))
        .collect();
    let mut pieces = Vec::with_capacity(cuts.len());
    let mut removed = Vec::new();
    let model_at = |along: f64| {
        let (sin, cos) = crate::det::sin_cos(start + direction * along);
        middle + Vec2::new(cos, sin) * size
    };
    for pair in cuts.windows(2) {
        let (Some(&from), Some(&to)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        // No break line crosses the circle between two neighbouring cuts, so any point inside
        // the piece says which side of every break the whole piece is on, except where the
        // circle only touches a line. It touches a line at no more than two opposite points,
        // and the piece's thirds are less than half a turn apart, so one of them is clear.
        let mut sides = [1.0 / 3.0, 2.0 / 3.0]
            .into_iter()
            .map(|part| map.shift_at(model_at(from + (to - from) * part).dot(normal)));
        let (Some(Some(shift)), Some(Some(_))) = (sides.next(), sides.next()) else {
            for end in [from, to] {
                removed.extend(cut_point(frame, map, model_at(end))?);
            }
            continue;
        };
        let center = center - map.axis * (shift / map.projection);
        // A piece may start more than the largest start angle a curve takes; the same angle
        // within one turn draws the same piece.
        let mut piece_start = start + direction * from;
        if piece_start.abs() > 1e6 {
            piece_start = piece_start.rem_euclid(TAU);
        }
        let sweep = direction * (to - from);
        crate::sketch::check_arc(center, radius, piece_start, sweep, map.paper_limit)
            .map_err(Invalid)?;
        // Of its middle and thirds, the point farthest from every break line: a touch is at one
        // of them at most, as above, so the one chosen is never a touching point.
        let clear = |part: f64| {
            let at = start + direction * (from + (to - from) * part);
            let (sin, cos) = crate::det::sin_cos(at);
            let coordinate = (middle + Vec2::new(cos, sin) * size).dot(normal);
            let room = map
                .bands()
                .iter()
                .flat_map(|band| [band.start, band.end])
                .fold(f64::INFINITY, |room, line| {
                    room.min((coordinate - line).abs())
                });
            (room, center + Vec2::new(cos, sin) * radius)
        };
        let inside = [0.5, 1.0 / 3.0, 2.0 / 3.0]
            .map(clear)
            .into_iter()
            .fold((f64::NEG_INFINITY, center), |best, next| {
                if next.0 > best.0 { next } else { best }
            })
            .1;
        pieces.push(ArcPiece {
            seg: Seg2::Arc {
                center,
                radius,
                start: piece_start,
                sweep,
            },
            inside,
        });
    }
    Ok((pieces, removed))
}

/// How near, in paper millimetres, the end of one retained piece and the start of the next
/// must be for them to stay one run of a stroke: as near as a paper scene's stroke takes them.
const JOIN_MM: f64 = EPS;

/// How many segments and pieces one view's breaks may work through: each source segment or chord
/// cut and each piece kept counts one.
pub const MAX_CUT_WORK: usize = 400_000;

/// One unbroken paper stroke after the breaks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CutStroke {
    /// Each retained run of the stroke, end to end, in the stroke's order and displayed paper
    /// coordinates. A run ends where the stroke meets a break line or leaves a removed band.
    pub runs: Vec<Vec<Seg2>>,
    /// The runs as straight pieces for [`cut_end_markers`]: each straight piece as it is, and
    /// each end of a curved piece as a chord to a point inside the piece that is on no break line.
    pub outline: Vec<[Vec2; 2]>,
    /// Displayed, where a removed part of the stroke meets a break line: the only places the
    /// outline can cross one. Where the stroke only touches a line, or two of its pieces meet
    /// on it, nothing was removed.
    pub cut_points: Vec<Vec2>,
    /// One run that ends where it starts: a closed stroke the breaks left whole.
    pub ends_at_start: bool,
}

/// Takes one unit of a view's cutting work from `left`, or refuses when there is none.
fn spend(left: &mut usize) -> Result<()> {
    *left = left
        .checked_sub(1)
        .ok_or(Invalid("a broken view has too many lines to cut"))?;
    Ok(())
}

impl CutStroke {
    /// Add a retained piece: to the current run when it starts where that run ends, else as the
    /// start of a new run. A straight piece is its own outline; a curved one gives a chord from
    /// each end to `inside`, a point of it on no break line.
    fn push(
        &mut self,
        run: &mut Vec<Seg2>,
        piece: Seg2,
        inside: Option<Vec2>,
        left: &mut usize,
    ) -> Result<()> {
        spend(left)?;
        let from = crate::sketch::seg_start(&piece);
        let to = crate::sketch::seg_end(&piece);
        match inside {
            None => self.outline.push([from, to]),
            Some(inside) => {
                self.outline.push([from, inside]);
                self.outline.push([inside, to]);
            }
        }
        let joins = run
            .last()
            .is_some_and(|last| crate::sketch::seg_end(last).dist(from) <= JOIN_MM);
        if !joins && !run.is_empty() {
            self.runs.push(std::mem::take(run));
        }
        run.push(piece);
        Ok(())
    }
}

/// An unbroken paper stroke `path` cut at the breaks: straight lines and circular arcs exactly
/// ([`line`], [`arc`]), any other curve as chords within `chord` paper millimetres, then clipped
/// as straight lines. Each segment or chord cut and each piece kept takes one unit of `left`, the
/// view's remaining work ([`MAX_CUT_WORK`]); the stroke is refused when it runs out.
pub fn stroke(
    frame: &Placement,
    map: &BreakMap,
    path: &[Seg2],
    chord: f64,
    left: &mut usize,
) -> Result<CutStroke> {
    if !chord.is_finite() || chord <= 0.0 {
        return Err(Invalid("a curve's chord must be finite and positive"));
    }
    let mut cut = CutStroke::default();
    let mut run: Vec<Seg2> = Vec::new();
    let straight = |cut: &mut CutStroke, run: &mut Vec<Seg2>, a, b, left: &mut usize| {
        spend(left)?;
        let (pieces, cuts) = straight_step(frame, map, a, b)?;
        cut.cut_points.extend(cuts);
        for [a, b] in pieces {
            cut.push(run, Seg2::Line { a, b }, None, left)?;
        }
        Ok::<(), Invalid>(())
    };
    for seg in path {
        match *seg {
            Seg2::Line { a, b } => straight(&mut cut, &mut run, a, b, left)?,
            Seg2::Arc { .. } => {
                spend(left)?;
                let (pieces, cuts) = arc_pieces(frame, map, seg)?;
                cut.cut_points.extend(cuts);
                for piece in pieces {
                    cut.push(&mut run, piece.seg, Some(piece.inside), left)?;
                }
            }
            _ => {
                let points = seg.polyline(chord);
                for pair in points.windows(2) {
                    if let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) {
                        straight(&mut cut, &mut run, a, b, left)?;
                    }
                }
            }
        }
    }
    if !run.is_empty() {
        cut.runs.push(run);
    }
    // A closed stroke cut somewhere else than where it starts: its last run carries on into its
    // first, so they are one run, and a dashed line keeps its dashes across the join.
    let rejoins = cut.runs.len() > 1
        && match (
            cut.runs.first().and_then(|run| run.first()),
            cut.runs.last().and_then(|run| run.last()),
        ) {
            (Some(start), Some(end)) => {
                crate::sketch::seg_end(end).dist(crate::sketch::seg_start(start)) <= JOIN_MM
            }
            _ => false,
        };
    if rejoins
        && let Some(mut last) = cut.runs.pop()
        && let Some(first) = cut.runs.first_mut()
    {
        last.append(first);
        *first = last;
    }
    cut.ends_at_start = match cut.runs.as_slice() {
        [only] => only.first().zip(only.last()).is_some_and(|(first, last)| {
            crate::sketch::seg_end(last).dist(crate::sketch::seg_start(first)) <= JOIN_MM
        }),
        _ => false,
    };
    Ok(cut)
}

/// A conservative box after clipping the original paper box along the same breaks.
pub fn boundary(frame: &Placement, map: &BreakMap, bounds: Aabb2) -> Result<Aabb2> {
    let corners = [
        bounds.min,
        Vec2::new(bounds.max.x, bounds.min.y),
        bounds.max,
        Vec2::new(bounds.min.x, bounds.max.y),
    ];
    let mut points = Vec::new();
    for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        points.extend(line(frame, map, a, b)?.into_iter().flatten());
    }
    let bounds: Aabb2 = points.into_iter().collect();
    if bounds.is_empty() {
        return Err(Invalid("the breaks remove the whole view"));
    }
    Ok(bounds)
}

/// A plane point's coordinate along the normal of a cut at angle in radians.
pub fn cut_coordinate(angle_rad: f64, point: Vec2) -> f64 {
    let (sin, cos) = crate::det::sin_cos(angle_rad);
    point.dot(Vec2::new(-sin, cos))
}

/// A pending cut clipped against the original model-plane box, then displayed
/// through the current breaks. A line crossing a removed band can have several parts.
pub fn marker(
    frame: &Placement,
    map: Option<&BreakMap>,
    original_plane_box: Aabb2,
    angle_rad: f64,
    coordinate: f64,
) -> Result<Vec<[Vec2; 2]>> {
    if !angle_rad.is_finite()
        || !coordinate.is_finite()
        || original_plane_box.is_empty()
        || !original_plane_box.min.is_finite()
        || !original_plane_box.max.is_finite()
    {
        return Err(Invalid(
            "a marker needs a finite angle, coordinate and view box",
        ));
    }
    let bounds = original_plane_box;
    let corners = [
        bounds.min,
        Vec2::new(bounds.max.x, bounds.min.y),
        bounds.max,
        Vec2::new(bounds.min.x, bounds.max.y),
    ];
    let mut hits = Vec::new();
    for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        let start = cut_coordinate(angle_rad, a);
        let step = cut_coordinate(angle_rad, b) - start;
        if step != 0.0 {
            let at = (coordinate - start) / step;
            if (0.0..=1.0).contains(&at) {
                let p = a + (b - a) * at;
                if !hits.iter().any(|q: &Vec2| q.distance(p) <= 1e-9) {
                    hits.push(p);
                }
            }
        }
    }
    let Some((&a, &b)) = hits.first().zip(hits.get(1)) else {
        return Ok(Vec::new());
    };
    let (a, b) = (frame.on_paper(a), frame.on_paper(b));
    map.map_or_else(|| Ok(vec![[a, b]]), |map| line(frame, map, a, b))
}

/// Break boundaries crossing retained strokes. Both ends of every band must meet
/// the profile and continue into the retained side. A surviving exterior edge alone
/// has no retained area and cannot stand in for a crossing.
pub fn end_markers(
    frame: &Placement,
    map: &BreakMap,
    parts: &[[Vec2; 2]],
) -> Result<Vec<[Vec2; 2]>> {
    markers_where(frame, map, parts, None)
}

/// [`end_markers`] of cut strokes ([`stroke`]): their outlines, `parts`, cross a break line only
/// at their `cut_points`, where a removed part of a stroke met the line. A stroke that only
/// touches a line, or two pieces that meet on it (a slot's round end drawn as two arcs), had
/// nothing removed there, so it is no crossing; a crossing stays one wherever other edges end.
pub fn cut_end_markers(
    frame: &Placement,
    map: &BreakMap,
    parts: &[[Vec2; 2]],
    cut_points: &[Vec2],
) -> Result<Vec<[Vec2; 2]>> {
    markers_where(frame, map, parts, Some(cut_points))
}

/// How near, in paper millimetres, a retained end must be to a cut point to be the crossing there:
/// the nearness `end_markers` takes for an end on the line.
const ON_LINE_MM: f64 = 1e-7;

fn markers_where(
    frame: &Placement,
    map: &BreakMap,
    parts: &[[Vec2; 2]],
    cut_points: Option<&[Vec2]>,
) -> Result<Vec<[Vec2; 2]>> {
    let normal = map.normal();
    let tangent = normal.perp();
    let by = frame.origin;
    let mut markers = Vec::new();
    for gap in map.paper_gaps() {
        for (side, coordinate) in gap.into_iter().enumerate() {
            // Where along this line a removed part met it, sorted for a binary search.
            let cuts = cut_points.map(|points| {
                let mut along: Vec<f64> = points
                    .iter()
                    .map(|&p| p - by)
                    .filter(|local| (local.dot(normal) - coordinate).abs() <= ON_LINE_MM)
                    .map(|local| local.dot(tangent))
                    .collect();
                crate::sort::f64_total(&mut along);
                along
            });
            // Where an end at `along` crosses: the cut point it is at, so that other ends near
            // the same cut are the same crossing; with no cut points, where it is.
            let cut_here = |along: f64| match &cuts {
                None => Some(along),
                Some(cuts) => {
                    let from = cuts.partition_point(|&cut| cut < along - ON_LINE_MM);
                    cuts.get(from)
                        .copied()
                        .filter(|&cut| cut <= along + ON_LINE_MM)
                }
            };
            let mut crossings = Vec::<f64>::with_capacity(2);
            for &[a, b] in parts {
                for (p, other) in [(a, b), (b, a)] {
                    let local = p - by;
                    if (local.dot(normal) - coordinate).abs() <= 1e-7 {
                        // Clipping keeps a band's boundary itself. Count an endpoint only when
                        // its incident stroke continues into the appropriate retained half-plane:
                        // a segment lying along an exterior cut encloses no retained material.
                        let other = other - by;
                        let reach = (other - local).dot(normal);
                        let tolerance =
                            32.0 * f64::EPSILON * (local.length() + other.length()).max(1.0);
                        let continues = if side == 0 {
                            reach < -tolerance
                        } else {
                            reach > tolerance
                        };
                        if !continues {
                            continue;
                        }
                        let Some(along) = cut_here(local.dot(tangent)) else {
                            continue;
                        };
                        if crossings.iter().all(|other| (along - other).abs() > 1e-9) {
                            if crossings.len() == 2 {
                                return Err(Invalid(
                                    "not supported yet: a break line crosses more than two profile boundaries",
                                ));
                            }
                            crossings.push(along);
                        }
                    }
                }
            }
            let &[a, b] = crossings.as_slice() else {
                return Err(Invalid(
                    "each break line must cross the view's retained profile",
                ));
            };
            let (low, high) = (a.min(b), a.max(b));
            markers.push([
                normal * coordinate + tangent * low + by,
                normal * coordinate + tangent * high + by,
            ]);
        }
    }
    Ok(markers)
}

/// A zigzag boundary, in paper millimetres, with fixed paper-sized teeth.
pub fn zigzag([a, b]: [Vec2; 2]) -> Vec<Seg2> {
    let delta = b - a;
    let length = delta.length();
    if !length.is_finite() || length <= 1e-9 {
        return Vec::new();
    }
    let normal = delta.perp() / length;
    let height = 0.7_f64.min(length / 24.0);
    let points: Vec<_> = (0..=12)
        .map(|i| {
            let tooth = if i == 0 || i == 12 {
                0.0
            } else if i % 2 == 0 {
                -height
            } else {
                height
            };
            a + delta * (f64::from(i) / 12.0) + normal * tooth
        })
        .collect();
    points
        .windows(2)
        .filter_map(|pair| {
            Some(Seg2::Line {
                a: *pair.first()?,
                b: *pair.get(1)?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing_break::Band;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn placement_and_map_refuse_invalid_raw_scales() {
        for factor in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert!(Placement::new(Vec2::ZERO, factor).is_err());
            assert!(BreakMap::new(-FRAC_PI_2, Vec2::new(1.0, 0.0), factor, &[], 100.0).is_err());
        }
    }

    #[test]
    fn offset_paper_frame_preserves_oblique_rail_alignment_at_half_scale() {
        let frame = Placement::new(Vec2::new(11.0, -9.0), 0.5).unwrap();
        let normal_component = std::f64::consts::FRAC_1_SQRT_2;
        let band = Band {
            start: 20.0 * normal_component,
            end: 60.0 * normal_component,
            gap_mm: 3.0,
        };
        let map = BreakMap::new(
            -std::f64::consts::FRAC_PI_4,
            Vec2::new(1.0, 0.0),
            0.5,
            &[band],
            1000.0,
        )
        .unwrap();
        for y in [0.0, 8.0] {
            let model = Vec2::new(80.0, y);
            let shortened = paper_point(&frame, &map, frame.on_paper(model))
                .unwrap()
                .unwrap();
            assert!(shortened.distance(Vec2::new(34.0, -9.0 + y * 0.5)) < 1e-12);
            let restored = model_point(&frame, Some(&map), shortened).unwrap().unwrap();
            assert!(restored.distance(model) < 1e-12);
        }
    }
}
