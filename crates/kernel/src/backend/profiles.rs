//! solidcore's bodies from profiles ([`Profiles`]): solidcore-ops' sweeps of space curves
//! (`solidcore_ops::sweep`) and its sphere, each the call the weld bodies made before the
//! interface existed, the body it makes taken as its record.

use solidcore_ops::sweep::{self, Curve};
use solidcore_record::brep;
use solidcraft_kernel_api::affine::Matrix;
use solidcraft_kernel_api::profiles::{ProfileCurve, ProfileRefused, Profiles};

use super::Solidcore;
use crate::body::Body;

/// The kernel's error, in its words.
fn refused(e: solidcore_ops::Error) -> ProfileRefused {
    ProfileRefused(e.to_string())
}

/// solidcore-ops' curve of a profile curve, field for field.
fn ops_curve(c: &ProfileCurve) -> Curve {
    match c {
        ProfileCurve::Line { start, end } => Curve::Line { start: *start, end: *end },
        ProfileCurve::Arc { center, axis, reference, radius, start, end } => {
            Curve::Arc { center: *center, axis: *axis, reference: *reference, radius: *radius, start: *start, end: *end }
        }
        ProfileCurve::Nurbs { degree, points, knots } => Curve::Nurbs { degree: *degree, points: points.clone(), knots: knots.clone() },
    }
}

/// A profile curve of solidcore-ops' curve, field for field.
fn profile_curve(c: Curve) -> ProfileCurve {
    match c {
        Curve::Line { start, end } => ProfileCurve::Line { start, end },
        Curve::Arc { center, axis, reference, radius, start, end } => ProfileCurve::Arc { center, axis, reference, radius, start, end },
        Curve::Nurbs { degree, points, knots } => ProfileCurve::Nurbs { degree, points, knots },
    }
}

fn ops_curves(profile: &[ProfileCurve]) -> Vec<Curve> {
    profile.iter().map(ops_curve).collect()
}

/// solidcore-ops' body, moved by `place` when there is one, as the application's: its record.
fn body(made: solidcore_ops::Result<solidcore_ops::Body>, place: Option<&Matrix>) -> Result<Body, ProfileRefused> {
    let made = made.map_err(refused)?;
    if let Some(m) = place {
        made.transform(m).map_err(refused)?;
    }
    let (record, _) = made.to_record().map_err(refused)?;
    Body::from_record(record).map_err(|e| ProfileRefused(e.to_string()))
}

impl Profiles for Solidcore {
    const MAX_COORD: f64 = sweep::MAX_COORD;

    fn zone_tolerance(&self) -> Result<f64, ProfileRefused> {
        sweep::zone_tolerance().map_err(refused)
    }

    fn revolve_curves(
        &self,
        profile: &[ProfileCurve],
        origin: [f64; 3],
        axis: [f64; 3],
        angle: f64,
        cap: bool,
        place: Option<&Matrix>,
    ) -> Result<Body, ProfileRefused> {
        body(sweep::revolve(&ops_curves(profile), origin, axis, angle, cap), place)
    }

    fn loft_curves(
        &self,
        sections: &[Vec<ProfileCurve>],
        degree: u32,
        apex: Option<[f64; 3]>,
        place: Option<&Matrix>,
    ) -> Result<Body, ProfileRefused> {
        let first = sections.first().ok_or_else(|| ProfileRefused("invalid argument".into()))?;
        let count = first.len();
        if !(2..=3).contains(&degree)
            || sections.len() <= degree as usize
            || count == 0
            || sections.len().saturating_mul(count) > sweep::MAX_CURVES
            || sections.iter().any(|section| section.len() != count)
            || apex.is_some_and(|p| p.iter().any(|c| !c.is_finite() || c.abs() > sweep::MAX_COORD))
        {
            return Err(ProfileRefused("invalid argument".into()));
        }
        let ops_sections: Vec<Vec<Curve>> = sections.iter().map(|s| ops_curves(s)).collect();
        let through_record = |made: solidcore_ops::Body| -> Result<solidcore_ops::Body, ProfileRefused> {
            let (record, _) = made.to_record().map_err(refused)?;
            solidcore_ops::Body::from_record(&record, true).map(|(b, _)| b).map_err(refused)
        };
        let mut made = sweep::loft(&ops_sections, degree, true).map_err(refused)?;
        if let Some(apex) = apex {
            let first_ops = ops_sections.first().ok_or_else(|| ProfileRefused("invalid argument".into()))?;
            let tip = sweep::loft_to_point(first_ops, apex).map_err(refused)?;
            made = solidcore_ops::boolean::boolean(through_record(made)?, through_record(tip)?, solidcore_ops::boolean::BooleanOp::Union)
                .map_err(refused)?
                .ok_or_else(|| ProfileRefused("the result is empty".into()))?;
        }
        if let Some(m) = place {
            let canon = through_record(made)?;
            canon.transform(m).map_err(refused)?;
            body(Ok(canon), None)
        } else {
            body(Ok(made), None)
        }
    }

    fn extrude_curves(&self, profile: &[ProfileCurve], direction: [f64; 3], distance: f64, cap: bool) -> Result<Body, ProfileRefused> {
        body(sweep::extrude(&ops_curves(profile), direction, distance, 0.0, sweep::DraftCorner::default(), cap), None)
    }

    fn planar_faces(&self, loops: &[ProfileCurve]) -> Result<Body, ProfileRefused> {
        body(sweep::planar_faces(&ops_curves(loops)), None)
    }

    fn ball(&self, center: [f64; 3], radius: f64, place: Option<&Matrix>) -> Result<Body, ProfileRefused> {
        body(solidcore_ops::make_sphere(center, radius), place)
    }

    fn curve_pieces(&self, curve: &brep::Curve, interval: [f64; 2]) -> Result<Vec<ProfileCurve>, ProfileRefused> {
        Ok(Curve::from_record(curve, interval).map_err(refused)?.into_iter().map(profile_curve).collect())
    }

    fn seg_spans(&self, seg: &solidcore_record::Seg2) -> Option<Vec<Vec<[f64; 3]>>> {
        solidcore_ops::profile::seg_spans(seg)
    }
}
