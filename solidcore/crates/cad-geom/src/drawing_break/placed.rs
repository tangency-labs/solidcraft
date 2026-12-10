//! Paper placement, retained fragments and break marks for parallel breaks.
use super::{BreakMap, Invalid, Result};
use crate::Aabb2;
use crate::prelude::*;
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

/// Translate an analytic circular arc only when its whole cut-normal support is
/// proved to occupy one retained region, or omit it inside one removed band.
/// Crossings and boundary contacts require curve clipping, which is not supported.
pub fn arc(frame: &Placement, map: &BreakMap, arc: &Seg2) -> Result<Option<Seg2>> {
    let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *arc
    else {
        return Err(Invalid(
            "not supported yet: a broken view contains a non-circular curve",
        ));
    };
    crate::sketch::check_arc(center, radius, start, sweep, map.paper_limit).map_err(Invalid)?;
    let factor = frame.factor;
    let origin = frame.origin;
    let normal = map.normal();
    let rotate = |p: Vec2| Vec2::new(p.dot(normal), p.dot(normal.perp()));
    // Rotate the exact primitive into the cut-normal frame. Projecting its original
    // axis-aligned box would overestimate support for an oblique cut.
    let turn = rotate(Vec2::new(1.0, 0.0)).angle();
    let bounds = crate::sketch::arc_bounds(
        rotate((center - origin) / factor),
        radius * (1.0 / factor),
        turn + start,
        sweep,
    );
    let (low, high) = (bounds.min.x, bounds.max.x);
    if !low.is_finite() || !high.is_finite() {
        return Err(Invalid("a curved edge needs finite bounds"));
    }
    // Enclose arithmetic and angle-reduction roundoff conservatively, including
    // the original frame subtraction. Borderline curves are refused, not clipped
    // or classified from an endpoint or a sampled point.
    let extent = map.bands().iter().fold(1.0_f64, |size, band| {
        size.max(band.start.abs()).max(band.end.abs())
    });
    let extent = extent
        .max((center.length() + radius + origin.length()) / factor)
        .max(low.abs())
        .max(high.abs());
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
        return Err(Invalid(
            "not supported yet: a curved edge meets a break boundary",
        ));
    }
    let from = crate::sketch::seg_start(arc);
    let Some(to) = paper_point(frame, map, from)? else {
        return Err(Invalid("a curved edge has no retained translation"));
    };
    let center = center + (to - from);
    crate::sketch::check_arc(center, radius, start, sweep, map.paper_limit).map_err(Invalid)?;
    Ok(Some(Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    }))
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
    let normal = map.normal();
    let tangent = normal.perp();
    let by = frame.origin;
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
                        let along = local.dot(tangent);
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
