//! The offset screw section and certification of its replacement cylinder trims.

use super::{cubic_rail_cylinder_gap, trim_same_parameter_gap_bound_within};
use crate::error::{ignored, Result};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::procedural_sweep::cylinder_section::{intersect, SectionOptions};
use crate::surface::surface::exact_pieces::certified_lift;
use crate::surface::surface::p2::SurfaceIntersection;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceKind};

impl Surface {
    /// Intersects this offset screw with a parameter-preserving cylinder extension.
    ///
    /// The cylinder definition is used for the section and the drop only after the
    /// extension net is certified on it. Each dropped trim is then certified against
    /// the original extension over the whole interval of its section curve.
    ///
    /// Returns `None` if the surfaces or their trims do not qualify for the section
    /// construction. The caller can then use the general surface intersection.
    ///
    /// # Errors
    ///
    /// Propagates cancellation, unmet kernel dependencies and domain query errors.
    #[allow(clippy::too_many_arguments)] // The two surface domains and their order belong to the intersection.
    pub fn offset_screw_cylinder_section(
        &self,
        k: &Kernel,
        wall_domain: &Extent2d,
        cylinder_source: &Surface,
        cylinder_extension: &Surface,
        cylinder_domain: &Extent2d,
        tolerance: f64,
        wall_first: bool,
    ) -> Result<Option<SurfaceIntersection>> {
        const OP: &str = "surface::procedural_sweep::cylinder_section";
        let (Some(sweep), SurfaceKind::BSpline(wall_net)) = (self.kept_sweep(), self.kind()) else {
            return Ok(None);
        };
        if !(tolerance.is_finite() && tolerance > 0.0)
            || sweep.is_label()
            || sweep.normal_offset_source().is_none()
            || self.owner().is_some()
            || cylinder_extension.owner().is_some()
        {
            return Ok(None);
        }
        let Some(support @ AnalyticSupport::Cylinder { .. }) = AnalyticSupport::of(cylinder_source)
        else {
            return Ok(None);
        };
        let SurfaceKind::BSpline(cylinder_net) = cylinder_extension.kind() else {
            return Ok(None);
        };
        k.check_cancelled(OP)?;
        let Some(labelled) = ignored(support.build(k, cylinder_net.copy()))? else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cylinder) = labelled.kind() else {
            return Ok(None);
        };
        if labelled.natural_uv_domain_with_nurb(k)?
            != cylinder_extension.natural_uv_domain_with_nurb(k)?
        {
            return Ok(None);
        }

        let Some(mut section) = ignored(intersect(
            k,
            (sweep, wall_net),
            wall_domain,
            (cylinder, &labelled),
            cylinder_domain,
            tolerance,
            SectionOptions {
                wall_first,
                cubic_rail_bound: Some(cubic_rail_cylinder_gap),
            },
        ))?
        .flatten() else {
            return Ok(None);
        };
        for ((curve, cylinder_trim), deviation) in section
            .curves_3d
            .iter()
            .zip(&mut section.surface2_uv_curves)
            .zip(&mut section.deviations)
        {
            k.check_cancelled(OP)?;
            let interval = curve.natural_interval();
            // Leave room for rounding and the lift proof by dropping more tightly
            // than the intersection tolerance. The lift, not the drop, decides.
            let Some(drop) = ignored(labelled.drop_and_trim_curve::<NoObject>(
                k,
                cylinder_domain,
                curve,
                &interval,
                tolerance / 16.0,
                true,
                true,
                None,
            ))?
            else {
                return Ok(None);
            };
            let mut pieces = drop.uv_curves.into_iter();
            let (Some(trim), None) = (pieces.next(), pieces.next()) else {
                return Ok(None);
            };
            if trim.natural_interval() != interval {
                return Ok(None);
            }
            // A rational trim on the written cylinder can be proved at
            // equal parameters from the control points of its Bézier spans.
            // Otherwise use the existing general lift proof.
            let quick_lift = ignored(trim_same_parameter_gap_bound_within(
                k,
                cylinder_extension,
                curve,
                &trim,
                [interval.min(), interval.max()],
                tolerance,
                [tolerance, tolerance],
                Some(1),
            ))?
            .flatten();
            let lift = if let Some(bound) =
                quick_lift.filter(|bound| bound.is_finite() && *bound <= tolerance)
            {
                bound
            } else {
                let Some(bound) = ignored(certified_lift(
                    k,
                    cylinder_extension,
                    &trim,
                    curve,
                    interval,
                    tolerance,
                ))?
                else {
                    return Ok(None);
                };
                bound
            };
            *deviation = deviation.max(lift);
            *cylinder_trim = Some(trim);
        }
        if !wall_first {
            std::mem::swap(
                &mut section.surface1_uv_curves,
                &mut section.surface2_uv_curves,
            );
        }
        Ok(Some(section))
    }
}
