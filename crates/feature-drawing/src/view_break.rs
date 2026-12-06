//! The saved view break map applied around an existing affine view frame.
//! Bands stay in the original model plane. The frame's centre and placement are
//! restored after shortening, so drawing and inverse picks use the same origin.

use cad_values::{Seg2, Vec2};
use solidcraft_geom::Aabb2;
use solidcraft_geom::drawing_break::BreakMap;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_math::ArcMap;
use solidcraft_math::prelude::*;

use crate::{Refused, Result};

fn refused(reason: &'static str) -> Refused {
    Refused { operation: "view break", reason }
}

/// The band order fixes the retained side. Reversing or scaling the axis gives the same break.
pub fn same_shortening_axis(a: [f64; 2], b: [f64; 2]) -> bool {
    let (Some(a), Some(b)) = (Vec2::from(a).normalized(), Vec2::from(b).normalized()) else { return false };
    a.cross(b).abs() <= 1e-12
}

fn shift(frame: &ViewFrame) -> Vec2 {
    frame.paper_map().apply(Vec2::ZERO)
}

/// A point in the unbroken frame's paper coordinates, shortened on that same frame.
pub fn paper_point(frame: &ViewFrame, map: &BreakMap, paper: Vec2) -> Result<Option<Vec2>> {
    let by = shift(frame);
    let model = (paper - by) / frame.scale().factor();
    map.to_paper(model).map(|p| p.map(|p| p + by)).map_err(|e| refused(e.0))
}

/// A displayed point in the original model plane. An empty paper gap has no point.
pub fn model_point(frame: &ViewFrame, map: Option<&BreakMap>, paper: Vec2) -> Result<Option<Vec2>> {
    if !paper.is_finite() {
        return Err(refused("a displayed point must be finite"));
    }
    let local = paper - shift(frame);
    map.map_or_else(|| Ok(Some(local / frame.scale().factor())), |map| map.to_model(local).map_err(|e| refused(e.0)))
}

/// Retained pieces of an unbroken straight paper segment, in displayed paper coordinates.
pub fn line(frame: &ViewFrame, map: &BreakMap, a: Vec2, b: Vec2) -> Result<Vec<[Vec2; 2]>> {
    if a == b {
        return Ok(Vec::new());
    }
    let by = shift(frame);
    let factor = frame.scale().factor();
    map.line((a - by) / factor, (b - by) / factor).map(|parts| parts.into_iter().map(|[a, b]| [a + by, b + by]).collect()).map_err(|e| refused(e.0))
}

/// Translate an analytic circular arc only when its whole cut-normal support is
/// proved to occupy one retained region, or omit it inside one removed band.
/// Crossings and boundary contacts require curve clipping, which is not supported.
pub fn arc(frame: &ViewFrame, map: &BreakMap, arc: &Seg2) -> Result<Option<Seg2>> {
    let Seg2::Arc { center, radius, start, sweep } = *arc else {
        return Err(refused("not supported yet: a broken view contains a non-circular curve"));
    };
    arc.check(solidcraft_geom::paper::MAX_COORDINATE_MM).map_err(refused)?;
    let factor = frame.scale().factor();
    let origin = shift(frame);
    let normal = map.normal();
    let rotate = |p: Vec2| Vec2::new(p.dot(normal), p.dot(normal.perp()));
    let mut transform = ArcMap::rigid(rotate);
    transform.scale = 1.0 / factor;
    // Arc bounds use its endpoints and analytic quarter-turn extrema. Rotate the
    // exact primitive first: projecting an axis-aligned box would overestimate
    // an oblique circle's support and could refuse a wholly retained hole.
    let bounds = arc.mapped(|p| rotate((p - origin) / factor), transform).bounds();
    let (low, high) = (bounds.min.x, bounds.max.x);
    if !low.is_finite() || !high.is_finite() {
        return Err(refused("a curved edge needs finite bounds"));
    }
    // Enclose arithmetic and angle-reduction roundoff conservatively, including
    // the original frame subtraction. Borderline curves are refused, not clipped
    // or classified from an endpoint or a sampled point.
    let extent = map.bands().iter().fold(1.0_f64, |size, band| size.max(band.start.abs()).max(band.end.abs()));
    let extent = extent.max((center.length() + radius + origin.length()) / factor).max(low.abs()).max(high.abs());
    let tolerance = 128.0 * f64::EPSILON * extent * (1.0 + start.abs() + sweep.abs());
    for band in map.bands() {
        if high < band.start - tolerance {
            break;
        }
        if low > band.end + tolerance {
            continue;
        }
        if low > band.start + tolerance && high < band.end - tolerance {
            return Ok(None);
        }
        return Err(refused("not supported yet: a curved edge meets a break boundary"));
    }
    let from = arc.start();
    let Some(to) = paper_point(frame, map, from)? else {
        return Err(refused("a curved edge has no retained translation"));
    };
    let by = to - from;
    let moved = arc.mapped(|p| p + by, ArcMap::turn(0.0, false));
    moved.check(solidcraft_geom::paper::MAX_COORDINATE_MM).map_err(refused)?;
    Ok(Some(moved))
}

/// A conservative box after clipping the original paper box along the same breaks.
pub fn boundary(frame: &ViewFrame, map: &BreakMap, bounds: Aabb2) -> Result<Aabb2> {
    let corners = [bounds.min, Vec2::new(bounds.max.x, bounds.min.y), bounds.max, Vec2::new(bounds.min.x, bounds.max.y)];
    let mut points = Vec::new();
    for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
        points.extend(line(frame, map, a, b)?.into_iter().flatten());
    }
    let bounds: Aabb2 = points.into_iter().collect();
    if bounds.is_empty() {
        return Err(refused("the breaks remove the whole view"));
    }
    Ok(bounds)
}

/// A plane point's coordinate along the normal of a cut at angle in radians.
pub fn cut_coordinate(angle_rad: f64, point: Vec2) -> f64 {
    let (sin, cos) = angle_rad.sin_cos();
    point.dot(Vec2::new(-sin, cos))
}

/// A pending cut clipped against the original model-plane box, then displayed
/// through the current breaks. A line crossing a removed band can have several parts.
pub fn marker(frame: &ViewFrame, map: Option<&BreakMap>, original_plane_box: Aabb2, angle_rad: f64, coordinate: f64) -> Result<Vec<[Vec2; 2]>> {
    if !angle_rad.is_finite()
        || !coordinate.is_finite()
        || original_plane_box.is_empty()
        || !original_plane_box.min.is_finite()
        || !original_plane_box.max.is_finite()
    {
        return Err(refused("a marker needs a finite angle, coordinate and view box"));
    }
    let bounds = original_plane_box;
    let corners = [bounds.min, Vec2::new(bounds.max.x, bounds.min.y), bounds.max, Vec2::new(bounds.min.x, bounds.max.y)];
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
    let Some((&a, &b)) = hits.first().zip(hits.get(1)) else { return Ok(Vec::new()) };
    let (a, b) = (frame.paper_map().apply(a), frame.paper_map().apply(b));
    map.map_or_else(|| Ok(vec![[a, b]]), |map| line(frame, map, a, b))
}

/// Break boundaries crossing retained strokes. Both ends of every band must meet
/// the profile and continue into the retained side. A surviving exterior edge alone
/// has no retained area and cannot stand in for a crossing.
pub fn end_markers(frame: &ViewFrame, map: &BreakMap, parts: &[[Vec2; 2]]) -> Result<Vec<[Vec2; 2]>> {
    let normal = map.normal();
    let tangent = normal.perp();
    let by = shift(frame);
    let mut markers = Vec::new();
    for gap in map.paper_gaps() {
        for (side, coordinate) in gap.into_iter().enumerate() {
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
                        let tolerance = 32.0 * f64::EPSILON * (local.length() + other.length()).max(1.0);
                        let continues = if side == 0 { reach < -tolerance } else { reach > tolerance };
                        if !continues {
                            continue;
                        }
                        let along = local.dot(tangent);
                        if crossings.iter().all(|other| (along - other).abs() > 1e-9) {
                            if crossings.len() == 2 {
                                return Err(refused("not supported yet: a break line crosses more than two profile boundaries"));
                            }
                            crossings.push(along);
                        }
                    }
                }
            }
            let &[a, b] = crossings.as_slice() else {
                return Err(refused("each break line must cross the view's retained profile"));
            };
            let (low, high) = (a.min(b), a.max(b));
            markers.push([normal * coordinate + tangent * low + by, normal * coordinate + tangent * high + by]);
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
    points.windows(2).filter_map(|pair| Some(Seg2::Line { a: *pair.first()?, b: *pair.get(1)? })).collect()
}

#[cfg(test)]
#[path = "view_break_tests.rs"]
mod tests;
