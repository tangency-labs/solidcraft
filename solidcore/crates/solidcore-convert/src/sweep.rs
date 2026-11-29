//! A face's screw-sweep definition, the record's ([`r::SweepDefinition`]) and the kernel's
//! ([`ks::SweepRecord`]), both ways: the same fields, copied. The kernel reads a definition off
//! a face ([`solidcore::surface::procedural_sweep::record::face_sweep`]) and gives it back, its
//! bound certified again ([`solidcore::surface::procedural_sweep::record::adopt_sweeps`]).
//!
//! The profile is the record's 3D spline (non-rational: the stored points; rational: the stored
//! weighted points and their weights, as `[x w, y w, z w, w]`, which is how both hold it), so
//! nothing is divided or multiplied on the way.

use solidcore::eval::geometry::sweep as k;
use solidcore::surface::procedural_blend::record::NurbsCurveRecord;
use solidcore::surface::procedural_sweep::record as ks;
use solidcore_record::brep::sweep as r;
use solidcore_record::brep::{Curve, Surface};

/// The kernel's definition as the record's; `None` for a profile that is not a 3D curve with
/// z, or whose weights are not one per control point.
#[must_use]
pub fn record_sweep(d: &ks::SweepRecord) -> Option<r::SweepDefinition> {
    let c = &d.profile;
    if c.dim != 3 || !c.points_3d {
        return None;
    }
    let profile = record_profile(&c.knots, &c.points, c.weights.as_deref())?;
    Some(r::SweepDefinition {
        profile,
        motion: r::SweepMotion::Screw {
            origin: d.origin,
            axis: d.axis,
            pitch: d.pitch,
            law: d.law.as_ref().map(|l| r::RadialLaw {
                direction: l.direction,
                angles: l.angles.clone(),
                offsets: l.offsets.clone(),
            }),
        },
        stations: d.stations.clone(),
        half_angles: d.halves.clone(),
        map: r::SweepMap {
            a: d.map.0,
            b: d.map.1,
            swapped: d.map.2,
        },
        bound: d.bound,
    })
}

fn record_profile(knots: &[f64], points: &[[f64; 3]], weights: Option<&[f64]>) -> Option<Curve> {
    match weights {
        None => Some(Curve::Spline {
            knots: knots.to_vec(),
            points: points.to_vec(),
        }),
        Some(weights) if weights.len() == points.len() => Some(Curve::RationalSpline {
            knots: knots.to_vec(),
            homogeneous: points
                .iter()
                .zip(weights)
                .map(|(p, w)| [p[0], p[1], p[2], *w])
                .collect(),
        }),
        Some(_) => None,
    }
}

fn half_angles(s: &r::ProceduralSweepRecord) -> Vec<f64> {
    match &s.half {
        r::SpanHalfAngles::Uniform(h) => ks::legacy_half_angles(&s.stations, *h),
        r::SpanHalfAngles::PerSpan(halves) => halves.clone(),
    }
}

/// The definition of a net-backed screw wall as a portable sweep label.
#[must_use]
pub fn standard_sweep(s: &r::ProceduralSweepRecord) -> Option<r::SweepDefinition> {
    let r::SweepDefinitionRecord::Screw {
        profile,
        motion,
        offset: None,
    } = &s.definition
    else {
        return None;
    };
    if profile.dim != 3 || !profile.points_3d {
        return None;
    }
    Some(r::SweepDefinition {
        profile: record_profile(&profile.knots, &profile.points, profile.weights.as_deref())?,
        motion: r::SweepMotion::Screw {
            origin: motion.origin,
            axis: motion.axis,
            pitch: motion.pitch,
            law: motion.law.as_ref().map(|law| r::RadialLaw {
                direction: law.direction,
                angles: law.angles.clone(),
                offsets: law.offsets.clone(),
            }),
        },
        stations: s.stations.clone(),
        half_angles: half_angles(s),
        map: r::SweepMap {
            a: s.map_a,
            b: s.map_b,
            swapped: s.swapped,
        },
        bound: s.bound,
    })
}

/// A sweep's fitted net as a portable spline, with its parameters preserved.
pub(crate) fn sweep_net(n: r::NurbsSurfaceRecord) -> Option<Surface> {
    let rows = usize::try_from(n.u_count).ok()?;
    let columns = usize::try_from(n.v_count).ok()?;
    if columns == 0 || rows.checked_mul(columns)? != n.points.len() {
        return None;
    }
    let (u_knots, v_knots) = (n.u_knots, n.v_knots);
    match n.weights {
        Some(weights) if weights.len() == n.points.len() => {
            let homogeneous = n
                .points
                .chunks(columns)
                .zip(weights.chunks(columns))
                .map(|(row, weights)| {
                    row.iter()
                        .zip(weights)
                        .map(|(p, w)| [p[0], p[1], p[2], *w])
                        .collect()
                })
                .collect();
            Some(Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            })
        }
        Some(_) => None,
        None => Some(Surface::Spline {
            u_knots,
            v_knots,
            points: n.points.chunks(columns).map(<[_]>::to_vec).collect(),
        }),
    }
}

/// The record's definition as the kernel's; `None` for a profile that is not a spline (which a
/// validated record never holds).
#[must_use]
pub fn sweep(d: &r::SweepDefinition) -> Option<ks::SweepRecord> {
    let (knots, points, weights) = match &d.profile {
        Curve::Spline { knots, points } => (knots, points.clone(), None),
        Curve::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous.iter().map(|h| [h[0], h[1], h[2]]).collect(),
            Some(homogeneous.iter().map(|h| h[3]).collect()),
        ),
        _ => return None,
    };
    let degree = knots.len().checked_sub(points.len() + 1)?;
    let r::SweepMotion::Screw {
        origin,
        axis,
        pitch,
        law,
    } = &d.motion;
    Some(ks::SweepRecord {
        profile: NurbsCurveRecord {
            dim: 3,
            points_3d: true,
            degree: u32::try_from(degree).ok()?,
            knots: knots.clone(),
            points,
            weights,
        },
        origin: *origin,
        axis: *axis,
        pitch: *pitch,
        law: law.as_ref().map(|l| ks::LawRecord {
            direction: l.direction,
            angles: l.angles.clone(),
            offsets: l.offsets.clone(),
        }),
        stations: d.stations.clone(),
        halves: d.half_angles.clone(),
        map: (d.map.a, d.map.b, d.map.swapped),
        bound: d.bound,
    })
}

fn curve(c: &r::NurbsCurveRecord) -> k::NurbsCurveRecord {
    k::NurbsCurveRecord {
        dim: c.dim,
        points_3d: c.points_3d,
        degree: c.degree,
        knots: c.knots.clone(),
        points: c.points.clone(),
        weights: c.weights.clone(),
    }
}

fn record_curve(c: k::NurbsCurveRecord) -> r::NurbsCurveRecord {
    r::NurbsCurveRecord {
        dim: c.dim,
        points_3d: c.points_3d,
        degree: c.degree,
        knots: c.knots,
        points: c.points,
        weights: c.weights,
    }
}

fn net(n: &r::NurbsSurfaceRecord) -> k::NurbsSurfaceRecord {
    k::NurbsSurfaceRecord {
        u_degree: n.u_degree,
        v_degree: n.v_degree,
        u_count: n.u_count,
        v_count: n.v_count,
        u_knots: n.u_knots.clone(),
        v_knots: n.v_knots.clone(),
        points: n.points.clone(),
        weights: n.weights.clone(),
    }
}

fn record_net(n: k::NurbsSurfaceRecord) -> r::NurbsSurfaceRecord {
    r::NurbsSurfaceRecord {
        u_degree: n.u_degree,
        v_degree: n.v_degree,
        u_count: n.u_count,
        v_count: n.v_count,
        u_knots: n.u_knots,
        v_knots: n.v_knots,
        points: n.points,
        weights: n.weights,
    }
}

fn motion(m: &r::ScrewMotionRecord) -> k::ScrewMotionRecord {
    k::ScrewMotionRecord {
        origin: m.origin,
        axis: m.axis,
        pitch: m.pitch,
        law: m.law.as_ref().map(|l| k::RadialLawRecord {
            direction: l.direction,
            angles: l.angles.clone(),
            offsets: l.offsets.clone(),
        }),
    }
}

fn record_motion(m: k::ScrewMotionRecord) -> r::ScrewMotionRecord {
    r::ScrewMotionRecord {
        origin: m.origin,
        axis: m.axis,
        pitch: m.pitch,
        law: m.law.map(|l| r::RadialLawRecord {
            direction: l.direction,
            angles: l.angles,
            offsets: l.offsets,
        }),
    }
}

/// A portable sweep as the kernel's DTO, copying each stored field.
pub(crate) fn procedural_sweep(s: &r::ProceduralSweepRecord) -> k::ProceduralSweepRecord {
    let definition = match &s.definition {
        r::SweepDefinitionRecord::Screw {
            profile,
            motion: m,
            offset,
        } => k::SweepDefinitionRecord::Screw {
            profile: curve(profile),
            motion: motion(m),
            offset: offset.as_ref().map(|o| k::ScrewOffsetRecord {
                source: curve(&o.source),
                signed_distance: o.signed_distance,
                approximation_bound: o.approximation_bound,
            }),
        },
    };
    k::ProceduralSweepRecord {
        definition,
        net: net(&s.net),
        stations: s.stations.clone(),
        halves: half_angles(s),
        bound: s.bound,
        map_a: s.map_a,
        map_b: s.map_b,
        swapped: s.swapped,
    }
}

/// The kernel's sweep DTO as the portable record, moving its stored vectors.
pub(crate) fn record_procedural_sweep(s: k::ProceduralSweepRecord) -> r::ProceduralSweepRecord {
    let definition = match s.definition {
        k::SweepDefinitionRecord::Screw {
            profile,
            motion: m,
            offset,
        } => r::SweepDefinitionRecord::Screw {
            profile: record_curve(profile),
            motion: record_motion(m),
            offset: offset.map(|o| r::ScrewOffsetRecord {
                source: record_curve(o.source),
                signed_distance: o.signed_distance,
                approximation_bound: o.approximation_bound,
            }),
        },
    };
    r::ProceduralSweepRecord {
        definition,
        net: record_net(s.net),
        stations: s.stations,
        half: match s.halves.first() {
            Some(&first) if s.halves.iter().all(|h| h.to_bits() == first.to_bits()) => {
                r::SpanHalfAngles::Uniform(first)
            }
            _ => r::SpanHalfAngles::PerSpan(s.halves),
        },
        bound: s.bound,
        map_a: s.map_a,
        map_b: s.map_b,
        swapped: s.swapped,
    }
}
