//! A circular round tangent to a thread's terminal plane keeps a circular rim.
//! Intersecting the extended surfaces at tangency can produce a different trim.
use super::{
    curve_of, store_curve, surface_of, Axis2Placement, ClassObject, Curve, CurveKind, Ellipse,
    Extent1d, KeepOld, Kernel, OffsetBrep, OffsetExecutive, OffsetGeometryCreation, Result,
    SolutionObject, Surface, SurfaceKind, TrimMode, Vec3,
};
use crate::offset::screw_reach::cap_contact;
use crate::query::curve_surface_gap::trim_image_gap_bound_within;

fn contact_shift(
    k: &Kernel,
    arc: &Ellipse,
    [a, b]: [&Surface; 2],
    [moved_a, moved_b]: [&Surface; 2],
    tolerance: f64,
) -> Result<Option<Vec3>> {
    for [cap, round, moved_cap, moved_round] in [[a, b, moved_a, moved_b], [b, a, moved_b, moved_a]]
    {
        if let (SurfaceKind::Plane(cap), SurfaceKind::Plane(moved_cap)) =
            (cap.kind_with_nurb(k)?, moved_cap.kind_with_nurb(k)?)
        {
            if let (Some(old), Some(new)) = (
                cap_contact(round, cap.position(), tolerance / 8.0)?,
                cap_contact(moved_round, moved_cap.position(), tolerance / 8.0)?,
            ) {
                return Ok(axial_shift(arc, old, new, tolerance));
            }
        }
    }
    Ok(None)
}

/// Match the old edge to the original contact and allow only an axial translation
/// of that circle. The two trim images are certified separately on the moved faces. The axes are
/// read off the rounds' nets, so they are parallel to rounding only: the circle may lean by them as
/// far as it may be off in any other way.
fn axial_shift(
    arc: &Ellipse,
    (center, axis, radius): (Vec3, Vec3, f64),
    (moved, moved_axis, moved_radius): (Vec3, Vec3, f64),
    tolerance: f64,
) -> Option<Vec3> {
    let arc = arc.canonical();
    let shift = moved - center;
    let zone = tolerance / 128.0;
    let parallel = |a: Vec3, b: Vec3| a.cross(b).length() * radius <= zone;
    (parallel(axis, moved_axis)
        && parallel(arc.position.z_axis(), axis)
        && arc.position.origin().distance(center) <= zone
        && (arc.radius_x - radius).abs() <= zone
        && (arc.radius_y - radius).abs() <= zone
        && (moved_radius - radius).abs() <= zone
        && shift.cross(axis).length() <= zone)
        .then_some(shift)
}

fn trim_to_edge(k: &Kernel, curve: &mut Curve, span: Extent1d) -> Result<bool> {
    let domain = curve.natural_interval();
    if domain != span {
        if domain.min() > span.min() || domain.max() < span.max() {
            return Ok(false);
        }
        let mut requested = span;
        curve.trim(k, &mut requested, TrimMode::Notify)?;
    }
    Ok(curve.natural_interval() == span)
}

impl OffsetGeometryCreation {
    pub(super) fn transfer_cap_rail<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edge: O,
        old: [O; 2],
        target: [O; 2],
    ) -> Result<bool> {
        let Some(curve) = brep.edge_curve(edge)? else {
            return Ok(false);
        };
        let source = curve_of(brep, curve)?;
        let CurveKind::Ellipse(arc) = source.kind() else {
            return Ok(false);
        };
        let tolerance = brep.edge_tolerance(edge)?.min(brep.brep_tolerance(edge)?);
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Ok(false);
        }

        let surface = |edgeuse| -> Result<_> {
            let Some(face) = brep.edgeuse_face(edgeuse)? else {
                return Ok(None);
            };
            brep.face_surface(face)?
                .map(|s| surface_of(brep, s))
                .transpose()
        };
        let [Some(a), Some(b), Some(moved_a), Some(moved_b)] = [
            surface(old[0])?,
            surface(old[1])?,
            surface(target[0])?,
            surface(target[1])?,
        ] else {
            return Ok(false);
        };
        let Some(shift) = contact_shift(k, arc, [a, b], [moved_a, moved_b], tolerance)? else {
            return Ok(false);
        };
        let span = brep.edge_interval(edge)?;
        let mut rail = source.clone_for_evaluation()?;
        rail.transform(k, &Axis2Placement::new(shift, Vec3::X, Vec3::Y), None)?;
        if !trim_to_edge(k, &mut rail, span)? {
            return Ok(false);
        }

        let checked_trim = |edgeuse, support: &Surface| -> Result<Option<Curve>> {
            let Some(trim) = brep.edgeuse_uv_trim_curve(edgeuse)? else {
                return Ok(None);
            };
            let mut uv = curve_of(brep, trim)?.clone_for_evaluation()?;
            if !trim_to_edge(k, &mut uv, span)? {
                return Ok(None);
            }
            let budget = tolerance / 2.0;
            let gap = trim_image_gap_bound_within(
                k,
                support,
                &rail,
                &uv,
                [span.min(), span.max()],
                0.0,
                [budget, budget],
                Some(1024),
            )?;
            Ok(gap.is_some_and(|g| g <= budget).then_some(uv))
        };
        let [Some(left), Some(right)] = [
            checked_trim(old[0], moved_a)?,
            checked_trim(old[1], moved_b)?,
        ] else {
            return Ok(false);
        };
        let sides = [
            (old[0], target[0], rail.clone_for_evaluation()?, left),
            (old[1], target[1], rail, right),
        ];
        for (original, edgeuse, rail, uv) in sides {
            let curve = store_curve(brep, rail)?;
            let trim = store_curve(brep, uv)?;
            Self::replace_edge_curves_in(
                k,
                brep,
                edgeuse,
                Some(curve),
                Some(trim),
                Some(original),
                KeepOld::Decided(false),
                false,
                None,
            )?;
        }
        for original in old {
            executive.note_mated_edgeuse(original)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::EllipseOptions;

    #[test]
    fn terminal_circle_moves_only_along_its_axis_within_the_contact_zone() {
        let arc = Ellipse::new_circle(
            &Kernel::default(),
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 360.0),
            3.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        let start = (Vec3::ZERO, Vec3::Z, 3.0);
        let tolerance = 1.0 / 1024.0;
        let zone = tolerance / 128.0;
        for axial in [0.0, -0.10, 0.15] {
            let shift = Vec3::Z * axial;
            assert_eq!(
                axial_shift(&arc, start, (shift, Vec3::Z, 3.0), tolerance),
                Some(shift)
            );
            for (error, fits) in [(zone / 2.0, true), (zone, true), (zone * 2.0, false)] {
                let displaced = shift + Vec3::X * error;
                assert_eq!(
                    axial_shift(&arc, start, (displaced, Vec3::Z, 3.0), tolerance).is_some(),
                    fits
                );
                assert_eq!(
                    axial_shift(&arc, start, (shift, Vec3::Z, 3.0 + error), tolerance).is_some(),
                    fits
                );
            }
            assert!(axial_shift(&arc, start, (shift, Vec3::Z, 2.7), tolerance).is_none());
            assert!(axial_shift(&arc, start, (shift, Vec3::X, 3.0), tolerance).is_none());
            // an axis read off a net, parallel to rounding, and one that leans the rim past the zone
            let leaning = |by: f64| (Vec3::ZERO, Vec3::new(by, 0.0, 1.0), 3.0);
            assert!(
                axial_shift(&arc, leaning(2.5e-16), (shift, Vec3::Z, 3.0), tolerance).is_some()
            );
            assert!(axial_shift(&arc, leaning(zone), (shift, Vec3::Z, 3.0), tolerance).is_none());
        }
    }
}
