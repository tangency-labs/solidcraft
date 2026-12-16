//! Exact circular buffers of planar line and arc segments. The pieces overlap; their union is
//! the closed set within the requested radius of the path. A caller's planar boolean joins them.

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::Refused;
use crate::det::DetMath;
use crate::profile::Seg2Geom;

fn filled(outer: Loop2) -> Region2 {
    Region2 {
        outer,
        holes: Vec::new(),
    }
}

fn disc(center: Vec2, radius: f64) -> Region2 {
    filled(Loop2::circle(center, radius))
}

fn point(center: Vec2, radius: f64, angle: f64) -> Vec2 {
    let (s, c) = angle.det_sin_cos();
    Vec2::new(center.x + radius * c, center.y + radius * s)
}

/// A rectangle centred at the origin, with exact circular corner rounds. A zero radius gives
/// sharp corners; a radius of half the smaller side gives a stadium (or a circle).
pub fn rounded_rectangle(width: f64, height: f64, radius: f64) -> Result<Loop2, Refused> {
    if ![width, height, radius]
        .iter()
        .all(|value| value.is_finite())
        || width <= 0.0
        || height <= 0.0
        || radius < 0.0
        || radius > width.min(height) * 0.5
    {
        return Err(Refused);
    }
    let (x, y) = (width * 0.5, height * 0.5);
    if radius == 0.0 {
        return Ok(Loop2::polygon(&[
            Vec2::new(-x, -y),
            Vec2::new(x, -y),
            Vec2::new(x, y),
            Vec2::new(-x, y),
        ]));
    }
    if x == radius && y == radius {
        return Ok(Loop2::circle(Vec2::new(0.0, 0.0), radius));
    }
    let half_pi = std::f64::consts::FRAC_PI_2;
    let corners = [
        (
            Vec2::new(x - radius, -y + radius),
            -half_pi,
            Vec2::new(x - radius, -y),
            Vec2::new(x, -y + radius),
        ),
        (
            Vec2::new(x - radius, y - radius),
            0.0,
            Vec2::new(x, y - radius),
            Vec2::new(x - radius, y),
        ),
        (
            Vec2::new(-x + radius, y - radius),
            half_pi,
            Vec2::new(-x + radius, y),
            Vec2::new(-x, y - radius),
        ),
        (
            Vec2::new(-x + radius, -y + radius),
            std::f64::consts::PI,
            Vec2::new(-x, -y + radius),
            Vec2::new(-x + radius, -y),
        ),
    ];
    let mut segs = Vec::new();
    let mut previous = Vec2::new(-x + radius, -y);
    for (center, start, arc_start, arc_end) in corners {
        if previous != arc_start {
            segs.push(Seg2::Line {
                a: previous,
                b: arc_start,
            });
        }
        segs.push(Seg2::Arc {
            center,
            radius,
            start,
            sweep: half_pi,
        });
        previous = arc_end;
    }
    Ok(Loop2 { segs })
}

/// A centred rounded rectangle whose corner radius is a fraction of its shorter side.
/// Ratios from zero (sharp corners) through one half (a stadium) are accepted.
pub fn rounded_rectangle_relative(width: f64, height: f64, ratio: f64) -> Result<Loop2, Refused> {
    if !ratio.is_finite() || !(0.0..=0.5).contains(&ratio) {
        return Err(Refused);
    }
    rounded_rectangle(width, height, ratio * width.min(height))
}

/// Facet a line-and-arc loop for display or mesh export. Each full turn uses
/// `segments_per_turn` equal angular chords; a partial turn rounds its count up. Lines remain
/// exact. This sampling is for drawable surfaces, never for exact modelling decisions.
/// The count per turn and the complete output are bounded by 4096 segments.
pub fn faceted_loop(loop_: &Loop2, segments_per_turn: usize) -> Result<Loop2, Refused> {
    if !(3..=4096).contains(&segments_per_turn) {
        return Err(Refused);
    }
    let mut segs = Vec::new();
    for segment in &loop_.segs {
        let count = match segment {
            Seg2::Line { .. } => 1,
            Seg2::Arc { sweep, .. }
                if sweep.is_finite() && sweep.abs() <= std::f64::consts::TAU + 1e-12 =>
            {
                ((sweep.abs() / std::f64::consts::TAU * segments_per_turn as f64).ceil() as usize)
                    .max(1)
            }
            _ => return Err(Refused),
        };
        if segs.len().saturating_add(count) > 4096 {
            return Err(Refused);
        }
        for step in 0..count {
            let a = segment.point_at(step as f64 / count as f64);
            let b = segment.point_at((step + 1) as f64 / count as f64);
            if ![a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()) {
                return Err(Refused);
            }
            segs.push(Seg2::Line { a, b });
        }
    }
    Ok(Loop2 { segs })
}

/// Exact circular buffer pieces of a line or a circular arc, with round ends. A zero-length
/// line gives a disc. Other curve kinds, non-finite values and non-positive radii are refused.
pub fn segment(segment: &Seg2, radius: f64) -> Result<Vec<Region2>, Refused> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(Refused);
    }
    let regions = match *segment {
        Seg2::Line { a, b } => {
            if ![a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite()) {
                return Err(Refused);
            }
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let length = dx.det_hypot(dy);
            if !length.is_finite() {
                return Err(Refused);
            }
            if length == 0.0 {
                return Ok(vec![disc(a, radius)]);
            }
            let angle = dy.det_atan2(dx);
            let right = angle - std::f64::consts::FRAC_PI_2;
            let left = angle + std::f64::consts::FRAC_PI_2;
            vec![filled(Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: point(a, radius, right),
                        b: point(b, radius, right),
                    },
                    Seg2::Arc {
                        center: b,
                        radius,
                        start: right,
                        sweep: std::f64::consts::PI,
                    },
                    Seg2::Line {
                        a: point(b, radius, left),
                        b: point(a, radius, left),
                    },
                    Seg2::Arc {
                        center: a,
                        radius,
                        start: left,
                        sweep: std::f64::consts::PI,
                    },
                ],
            })]
        }
        Seg2::Arc {
            center,
            radius: source_radius,
            start,
            sweep,
        } => {
            if ![center.x, center.y, source_radius, start, sweep]
                .iter()
                .all(|v| v.is_finite())
                || source_radius <= 0.0
                || sweep.abs() > std::f64::consts::TAU + 1e-12
            {
                return Err(Refused);
            }
            let (start, sweep) = if sweep < 0.0 {
                (start + sweep, -sweep)
            } else {
                (start, sweep)
            };
            let outer = source_radius + radius;
            let inner = source_radius - radius;
            if !outer.is_finite() {
                return Err(Refused);
            }
            if sweep >= std::f64::consts::TAU - 1e-12 {
                let holes = if inner > 0.0 {
                    vec![Loop2 {
                        segs: vec![Seg2::Arc {
                            center,
                            radius: inner,
                            start: 0.0,
                            sweep: -std::f64::consts::TAU,
                        }],
                    }]
                } else {
                    Vec::new()
                };
                return Ok(vec![Region2 {
                    outer: Loop2::circle(center, outer),
                    holes,
                }]);
            }
            let end = start + sweep;
            if sweep == 0.0 {
                return Ok(vec![disc(point(center, source_radius, start), radius)]);
            }
            let mut segs = vec![Seg2::Arc {
                center,
                radius: outer,
                start,
                sweep,
            }];
            if inner > 0.0 {
                segs.extend([
                    Seg2::Line {
                        a: point(center, outer, end),
                        b: point(center, inner, end),
                    },
                    Seg2::Arc {
                        center,
                        radius: inner,
                        start: end,
                        sweep: -sweep,
                    },
                    Seg2::Line {
                        a: point(center, inner, start),
                        b: point(center, outer, start),
                    },
                ]);
            } else {
                segs.extend([
                    Seg2::Line {
                        a: point(center, outer, end),
                        b: center,
                    },
                    Seg2::Line {
                        a: center,
                        b: point(center, outer, start),
                    },
                ]);
            }
            let mut pieces = vec![filled(Loop2 { segs })];
            pieces.push(disc(point(center, source_radius, start), radius));
            pieces.push(disc(point(center, source_radius, end), radius));
            pieces
        }
        _ => return Err(Refused),
    };
    Ok(regions)
}
