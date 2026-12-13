//! A face's screw-sweep definition, the record's ([`r::SweepDefinition`]) and the kernel's
//! ([`ks::SweepRecord`]), both ways: the same fields, copied. The kernel reads a definition off
//! a face ([`solidcore::surface::procedural_sweep::record::face_sweep`]) and gives it back, its
//! bound certified again ([`solidcore::surface::procedural_sweep::record::adopt_sweeps`]).
//!
//! The profile is the record's 3D spline (non-rational: the stored points; rational: the stored
//! weighted points and their weights, as `[x w, y w, z w, w]`, which is how both hold it), so
//! nothing is divided or multiplied on the way.

use solidcore::math::Point3;
use solidcore::surface::procedural_blend::record::NurbsCurveRecord;
use solidcore::surface::procedural_sweep::{record as ks, NormalOffsetSource};
use solidcore_record::brep::sweep as r;
use solidcore_record::brep::Curve;

/// The kernel's definition as the record's; `None` for a profile that is not a 3D curve with
/// z, or whose weights are not one per control point.
#[must_use]
pub fn record_sweep(d: &ks::SweepRecord) -> Option<r::SweepDefinition> {
    let c = &d.profile;
    if c.dim != 3 || !c.points_3d {
        return None;
    }
    let profile = match &c.weights {
        None => Curve::Spline {
            knots: c.knots.clone(),
            points: c.points.clone(),
        },
        Some(w) if w.len() == c.points.len() => Curve::RationalSpline {
            knots: c.knots.clone(),
            homogeneous: c
                .points
                .iter()
                .zip(w)
                .map(|(p, w)| [p[0], p[1], p[2], *w])
                .collect(),
        },
        Some(_) => return None,
    };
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
        normal_offset: d.normal_offset.map(|normal| r::NormalOffset {
            points: normal.points.map(|point| [point.x, point.y, point.z]),
            parameters: normal.parameters,
            distance: normal.distance,
        }),
    })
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
        normal_offset: d.normal_offset.map(|normal| NormalOffsetSource {
            points: normal.points.map(|[x, y, z]| Point3::new(x, y, z)),
            parameters: normal.parameters,
            distance: normal.distance,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::kernel::Kernel;
    use solidcore::math::{Point2, Vec3};
    use solidcore::nurbs::b_spline_curve::{
        BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
    };
    use solidcore::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
    use solidcore::sweep::screw::{offset_retained_screw_support, offset_screw_support};

    #[test]
    fn a_native_screw_record_retains_the_exact_offset_source() {
        let points = [Vec3::new(4.0, 0.0, -0.3), Vec3::new(5.0, 0.0, 0.25)];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[2.0, 4.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let k = Kernel::default();
        let initial = ProceduralSweep::create(&profile, motion, &[0.0, 0.02], &[0.01]).unwrap();
        let moved = offset_screw_support(&k, &initial, 0.05, 1e-5).unwrap();
        let kernel = ks::face_sweep(&k, &moved).unwrap().unwrap();
        let written = record_sweep(&kernel).unwrap();
        let decoded: r::SweepDefinition =
            serde_json::from_slice(&serde_json::to_vec(&written).unwrap()).unwrap();
        let decoded_kernel = sweep(&decoded).unwrap();
        let restored = ks::sweep_of(&decoded_kernel).unwrap();
        let uv = Point2::new(2.71, 0.016);
        let expect = moved
            .kept_sweep()
            .unwrap()
            .evaluate_definition_point(uv)
            .unwrap();
        let actual = restored.evaluate_definition_point(uv).unwrap();
        let [dx, dy, dz] = [
            actual.x - expect.x,
            actual.y - expect.y,
            actual.z - expect.z,
        ];
        assert!(dx * dx + dy * dy + dz * dz < 1e-28);
        assert_eq!(restored.normal_offset_source().unwrap().distance, 0.05);
        assert_eq!(restored.normal_offset_source().unwrap().points, points);
        let mut reopened = moved.clone();
        reopened.set_sweep_definition(restored);
        let continued = offset_retained_screw_support(&k, &reopened, 0.01, 1e-5)
            .unwrap()
            .unwrap();
        let distance = continued
            .kept_sweep()
            .unwrap()
            .normal_offset_source()
            .unwrap()
            .distance;
        assert!((distance - 0.06).abs() < 1e-15);
        let mut malformed = decoded_kernel;
        malformed.normal_offset.as_mut().unwrap().parameters = [2.0, 2.0];
        assert!(ks::sweep_of(&malformed).is_err());
    }
}
