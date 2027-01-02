//! A coaxial cone, such as a chamfer, at the end of a screw.
//!
//! Along the unit screw axis k, an exactly coaxial cone has height
//! L(lambda) + r/T at radius r, with T the signed radius gained per unit of
//! height and L the height of its apex. Moving the cone by d along its normal
//! moves L by d/sin(alpha) and nothing else.
//!
//! The stored cone is O + C + M*p, p on a circular cone about the third
//! coordinate, M holding the stored frame. M differs from an orthonormal frame Q
//! about k by at most `skew`, and C from the axis by at most `centre`, so each
//! stored point is within centre + skew*(r+|v|) of an exactly coaxial point.
//! Every enclosure below includes that distance.

use super::{bad, Affine, Flank, Kernel, Result, Surface, SurfaceKind, Vec3};
use crate::surface::cone::Cone;
use crate::surface::procedural_sweep::section_order::unit_screw_axis;
use solidcore_kernel::blend::fillet_section::interval::box3::{
    boxed, cross, dot, norm, scale, subtract, Box3,
};
use solidcore_kernel::blend::fillet_section::interval::{tan_certified, Ivl};

/// Radial cells a flank crossing is bounded in, as for a rounded end.
const CELLS: u32 = 32;

pub(super) struct ConeMotion {
    /// Height of the apex through the move.
    apex: Affine,
    /// Signed radius gained per unit of height along the screw axis.
    steepness: Ivl,
    /// Distance to the exactly coaxial cone: `gap_fixed + gap_by_radius * r`.
    gap_fixed: Ivl,
    gap_by_radius: Ivl,
    /// Error in the gradient of the cone's implicit form due to its stored frame.
    gradient: Ivl,
    /// Rates of the frame origin along and across the axis, and of its radius.
    axial_rate: Ivl,
    transverse_rate: Ivl,
    radius_rate: Ivl,
}

fn symmetric(x: Ivl) -> Ivl {
    Ivl::new(-x.mag(), x.mag())
}

/// Difference of two stored points, exactly zero where they agree.
fn between(from: Vec3, to: Vec3) -> Box3 {
    let ([a, b, c], [x, y, z]) = (boxed(from.to_array()), boxed(to.to_array()));
    [x.sub_ulp(a), y.sub_ulp(b), z.sub_ulp(c)]
}

/// Whether the cone goes all the way round, by the sweep circle it was made with, as a
/// thread's lands are asked.
fn all_round(cone: &Cone) -> bool {
    cone.rev().polar_curve().is_some_and(|circle| {
        let domain = circle.canonical().domain;
        domain.max() - domain.min() == 360.0
    })
}

/// The same half angle, frame directions and complete parameter chart. Only the
/// position along the axis and the radius at the frame origin may differ.
fn same_chart(old: &Cone, new: &Cone) -> bool {
    let (a, b) = (old.canonical(), new.canonical());
    let domain = old.rev().step_uv_domain();
    !old.is_cylinder()
        && !new.is_cylinder()
        && a.semi_angle_deg == b.semi_angle_deg
        && a.origin.x_axis() == b.origin.x_axis()
        && a.origin.y_axis() == b.origin.y_axis()
        && a.swap_uv == b.swap_uv
        && a.inside_out == b.inside_out
        && domain == new.rev().step_uv_domain()
        && old.rev().base().natural_uv_domain() == new.rev().base().natural_uv_domain()
        && [old, new].into_iter().all(all_round)
}

/// The stored frame against the closest orthonormal frame about the screw axis.
struct FrameFit {
    /// Direction of the frame's height along the screw axis, +1 or -1.
    side: f64,
    /// Bound on the norm of the stored frame minus the orthonormal one.
    skew: Ivl,
    z: Box3,
    axial: Ivl,
}

fn frame_fit(cone: &Cone, k: Box3) -> Option<FrameFit> {
    let frame = cone.canonical().origin;
    let x = boxed(frame.x_axis().to_array());
    let y = boxed(frame.y_axis().to_array());
    let z = boxed(frame.z_axis().to_array());
    let axial = dot(z, k);
    if axial.mig() <= 0.0 {
        return None;
    }
    let side = if axial.lo > 0.0 { 1.0 } else { -1.0 };
    let radial = subtract(x, scale(k, dot(x, k)));
    let length = norm(radial);
    if length.lo <= 0.0 {
        return None;
    }
    let up = scale(k, Ivl::from(side));
    let first = scale(radial, Ivl::from(1.0) / length);
    let second = cross(up, first);
    // The sum of the column lengths bounds the operator norm.
    let skew = norm(subtract(x, first)) + norm(subtract(y, second)) + norm(subtract(z, up));
    skew.is_finite().then(|| FrameFit {
        side,
        skew: Ivl::from(skew.hi),
        z,
        axial,
    })
}

impl ConeMotion {
    /// A complete cone about the screw axis, fixed or moved along it. `None`
    /// for another surface, a changed half angle or chart, or a cone not proved
    /// within a thousandth of the tolerance of the axis over its stored height.
    ///
    /// # Errors
    /// The screw axis has no finite direction, or a surface has no net.
    pub(super) fn from_surfaces(
        k: &Kernel,
        old: &Surface,
        new: &Surface,
        origin: Vec3,
        axis: Vec3,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        let (SurfaceKind::Cone(old), SurfaceKind::Cone(new)) =
            (old.kind_with_nurb(k)?, new.kind_with_nurb(k)?)
        else {
            return Ok(None);
        };
        if !same_chart(old, new) {
            return Ok(None);
        }
        let axis = unit_screw_axis(axis)?;
        let Some(fit) = frame_fit(old, axis) else {
            return Ok(None);
        };
        let (a, b) = (old.canonical(), new.canonical());
        // Enclose both the tangent of the stored degrees and the rounded one
        // the surface evaluates its radius with.
        let half_angle = Ivl::from(a.semi_angle_deg)
            * Ivl::checked(std::f64::consts::PI, std::f64::consts::PI)
            / Ivl::from(180.0);
        let tangent = tan_certified(half_angle).hull(Ivl::from(old.tan_semi_angle()));
        if !tangent.is_finite() || tangent.mig() <= 0.0 {
            return Ok(None);
        }
        let domain = old.rev().step_uv_domain();
        let budget = tolerance * 1e-3;
        let mut centre = 0.0_f64;
        for frame in [&a, &b] {
            let from_axis = between(origin, frame.origin.origin());
            centre = centre.max(norm(cross(from_axis, axis)).hi);
            for v in [domain.v_min(), domain.v_max()] {
                let height = Ivl::from(v);
                let radius = Ivl::from(frame.radius) + tangent * height;
                // The radii are linear in height. Past the apex a stored point
                // is on the other nappe, whose radius falls as this one's grows.
                if !radius.is_finite() || radius.hi < 0.0 || radius.lo < -budget {
                    return Ok(None);
                }
                // The centre line's distance from the axis is convex in height,
                // and linear in the move, so its four ends bound all of it.
                let [x, y, z] = from_axis;
                let [u, v, w] = scale(fit.z, height);
                let line = norm(cross([x + u, y + v, z + w], axis));
                let stretch = (fit.axial - Ivl::from(fit.side)) * height;
                let distance = line + fit.skew * Ivl::from(radius.mag()) + Ivl::from(stretch.mag());
                if !distance.is_finite() || distance.hi > budget {
                    return Ok(None);
                }
            }
        }
        // On the cone |v| = |r - radius| / |T|, for any radius the thread asks for.
        let one = Ivl::from(1.0);
        let slope = Ivl::from(tangent.mag());
        let flatness = one / Ivl::from(tangent.mig());
        let start = Ivl::from(a.radius.abs().max(b.radius.abs()));
        let gap_fixed = Ivl::from(centre) + fit.skew * start * flatness;
        let gap_by_radius = fit.skew * (one + flatness);
        // Below one half, both radius inversions divide by a safely positive number.
        if !gap_fixed.is_finite()
            || !gap_by_radius.is_finite()
            || fit.skew.hi >= 0.5
            || (gap_by_radius * (one + slope)).hi >= 0.5
        {
            return Ok(None);
        }
        let steepness = tangent.mul_f64(fit.side);
        let movement = between(a.origin.origin(), b.origin.origin());
        let axial_rate = dot(movement, axis);
        let radius_rate = Ivl::from(b.radius).sub_ulp(Ivl::from(a.radius));
        let height = dot(between(origin, a.origin.origin()), axis);
        let apex = Affine {
            origin: height - Ivl::from(a.radius) / steepness,
            rate: axial_rate - radius_rate / steepness,
        };
        if !apex.origin.is_finite() || !apex.rate.is_finite() {
            return Ok(None);
        }
        // |M^-T - Q| <= skew/(1-skew), and the implicit form r - radius - T*v
        // has a gradient no longer than 1+|T|.
        let gradient = Ivl::from(((one + slope) * fit.skew / (one - fit.skew)).hi);
        Ok(Some(Self {
            apex,
            steepness,
            gap_fixed: Ivl::from(gap_fixed.hi),
            gap_by_radius: Ivl::from(gap_by_radius.hi),
            gradient,
            axial_rate,
            transverse_rate: Ivl::from(norm(cross(movement, axis)).hi),
            radius_rate,
        }))
    }

    /// Distance from the stored cone at a radius measured from the screw axis to
    /// the exactly coaxial cone. That radius is itself off by this distance.
    fn gap(&self, radius: Ivl) -> Ivl {
        let bound = (self.gap_fixed + self.gap_by_radius * Ivl::from(radius.mag()))
            / (Ivl::from(1.0) - self.gap_by_radius);
        Ivl::from(bound.hi)
    }

    /// Heights of the cone at every radius in `radius`, over the whole move. The
    /// cone is taken past its stored ends, on the nappe the stored face lies on.
    pub(super) fn height(&self, radius: Ivl) -> Ivl {
        let gap = symmetric(self.gap(radius));
        self.apex.at(Ivl::new(0.0, 1.0)) + (radius + gap) / self.steepness + gap
    }

    /// Radii of the cone at every height in `height`, over the whole move. The
    /// mouth on an end plane is this at the plane's slab. A lower end that is not
    /// positive leaves open whether the cone reaches every one of those heights.
    pub(super) fn radius_at(&self, height: Ivl) -> Ivl {
        let above = height - self.apex.at(Ivl::new(0.0, 1.0));
        let slope = Ivl::from(self.steepness.mag());
        let largest = (Ivl::from(above.mag()) + self.gap_fixed) * slope
            / (Ivl::from(1.0) - self.gap_by_radius * slope);
        let gap = symmetric(self.gap_fixed + self.gap_by_radius * Ivl::from(largest.mag()));
        (above + gap) * self.steepness + gap
    }

    /// Bounds on the axial travel and on the travel in screw angle of the
    /// flank's crossing with this cone, at a fixed fraction of the way between
    /// the two radii in `band`. The first and last fractions are the corners at
    /// the lands. A land radius that varies with azimuth is not followed here:
    /// `band` must hold the radii of coaxial lands.
    ///
    /// # Errors
    /// A crossing is not proved transverse, or its travel is unbounded.
    pub(super) fn crossing_travel(
        &self,
        flank: &Flank,
        band: [Affine; 2],
        rise: Ivl,
        pad: f64,
    ) -> Result<(f64, f64)> {
        let family = Ivl::new(0.0, 1.0);
        let one = Ivl::from(1.0);
        let [lower, upper] = band;
        let mut travel_axial = 0.0_f64;
        let mut travel_turn = 0.0_f64;
        for cell in 0..CELLS {
            // Dividing by a power of two is exact.
            let part = |i: u32| f64::from(i) / f64::from(CELLS);
            let fraction = Ivl::new(part(cell), part(cell + 1));
            let rho = Affine {
                origin: lower.origin + (upper.origin - lower.origin) * fraction,
                rate: lower.rate + (upper.rate - lower.rate) * fraction,
            };
            let radius = rho.at(family);
            if !radius.is_finite() || radius.lo <= 0.0 {
                return Err(bad("conical screw end reaches the screw axis"));
            }
            // With F the implicit form of the stored cone at rho*e(phi) + h*k:
            // F_rho = 1, F_phi = 0, F_h = -T and F_lambda = T*c' - radius' for
            // an exactly coaxial cone. Its radial direction differs from the ray
            // by at most twice the gap over the radius; the frame adds `gradient`.
            let bend = Ivl::from(2.0) * self.gap(radius) / Ivl::from(radius.lo);
            let error = symmetric(bend + self.gradient);
            let by_radius = one + error;
            let by_angle = error * Ivl::from(radius.hi);
            let by_height = error - self.steepness;
            let drift = self.transverse_rate
                + self.gradient * (Ivl::from(self.axial_rate.mag()) + self.transverse_rate);
            let by_family = self.steepness * self.axial_rate - self.radius_rate + symmetric(drift);
            // Along the flank h = G(rho(lambda),lambda) + rise*phi, so this is
            // the derivative of F by azimuth. Its fixed sign proves one crossing.
            let transverse = by_angle + rise * by_height;
            if !transverse.is_finite() || transverse.mig() <= 0.0 || by_height.mig() <= 0.0 {
                return Err(bad("conical screw end crossing is not proved transverse"));
            }
            let domain = flank.domain([rho; 2], family, pad)?;
            let root = flank.inverse(domain, rho, family)?;
            let cone_motion = by_radius * rho.rate + by_family;
            // Only magnitudes are kept, so the common sign is left out.
            let turn = (cone_motion + by_height * root.height_rate) / transverse;
            let axial = (cone_motion + symmetric(by_angle * turn)) / by_height;
            if !turn.is_finite() || !axial.is_finite() {
                return Err(bad("conical screw end crossing motion is unbounded"));
            }
            travel_axial = travel_axial.max(axial.mag());
            travel_turn = travel_turn.max(turn.mag());
        }
        Ok((travel_axial, travel_turn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::vector2d::Point2;
    use crate::surface::procedural_sweep::{screw_offset::ScrewOffsetSection, ScrewMotion};
    use std::f64::consts::{SQRT_2, TAU};

    const TOLERANCE: f64 = 1e-5;
    const BUDGET: f64 = TOLERANCE * 1e-3;

    /// A cone of radius 9 at its frame origin and two high.
    fn cone(k: &Kernel, frame: &Axis2Placement, angle: f64) -> Surface {
        Surface::from(
            Cone::create_canonical_with_semi_angle(k, frame, 9.0, angle, Some(2.0), false, false)
                .unwrap(),
        )
    }

    fn moved(k: &Kernel, surface: &Surface, distance: f64) -> Surface {
        if distance == 0.0 {
            return surface.clone();
        }
        surface
            .create_offset_surface(k, distance, TOLERANCE)
            .unwrap()
            .unwrap()
    }

    fn motion(
        k: &Kernel,
        old: &Surface,
        new: &Surface,
        at: Vec3,
        axis: Vec3,
    ) -> Option<ConeMotion> {
        ConeMotion::from_surfaces(k, old, new, at, axis, TOLERANCE).unwrap()
    }

    /// Within `slack` outside the closed-form range, and never inside it.
    fn encloses(found: Ivl, lo: f64, hi: f64, slack: f64) -> bool {
        (lo - slack..=lo + 1e-13).contains(&found.lo)
            && (hi - 1e-13..=hi + slack).contains(&found.hi)
    }

    /// Points of the separately offset surface at stages of the move, against
    /// both enclosures at the point's own radius and height.
    fn check_samples(k: &Kernel, old: &Surface, distance: f64, at: Vec3, axis: Vec3) {
        let end = motion(k, old, &moved(k, old, distance), at, axis).unwrap();
        let unit = axis * (1.0 / axis.length());
        for stage in 0..=4_u32 {
            let surface = moved(k, old, distance * f64::from(stage) / 4.0);
            let SurfaceKind::Cone(stored) = surface.kind_with_nurb(k).unwrap() else {
                unreachable!()
            };
            for (i, j) in (0..12_u32).flat_map(|i| (0..=4_u32).map(move |j| (i, j))) {
                let uv = Point2::new(f64::from(i) * 30.0, f64::from(j) * 0.5);
                let from_axis = stored.evaluate_step_point(uv).unwrap() - at;
                let height = from_axis.dot(unit);
                let radius = (from_axis - unit * height).length();
                // The sample's own rounding, far below the coaxial budget.
                let around = |x: f64| Ivl::new(x - 1e-12, x + 1e-12);
                let heights = end.height(around(radius));
                assert!(heights.lo <= height && height <= heights.hi);
                let radii = end.radius_at(around(height));
                assert!(radii.lo <= radius && radius <= radii.hi);
            }
        }
    }

    #[test]
    fn a_coaxial_cone_has_its_closed_form_heights_at_both_ends() {
        let k = Kernel::default();
        // The upper end is the lower one turned half round about X.
        let lower = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let upper = Axis2Placement::new(Vec3::new(0.0, 0.0, 20.0), Vec3::X, -Vec3::Y);
        for (frame, base, sign) in [(lower, 0.0, 1.0), (upper, 20.0, -1.0)] {
            let old = cone(&k, &frame, 45.0);
            let fixed = motion(&k, &old, &old, Vec3::ZERO, Vec3::Z).unwrap();
            // One further out than the mouth is one further from the end.
            let at_ten = base + sign;
            assert!(encloses(
                fixed.height(Ivl::from(10.0)),
                at_ten,
                at_ten,
                1e-11
            ));
            assert!(encloses(fixed.radius_at(Ivl::from(base)), 9.0, 9.0, 1e-11));

            for distance in [-0.2, -0.05, 0.05, 0.2] {
                let new = moved(&k, &old, distance);
                let end = motion(&k, &old, &new, Vec3::ZERO, Vec3::Z).unwrap();
                // At 45 degrees the apex moves by d/sin = d*sqrt(2) outwards.
                let there = at_ten - sign * distance * SQRT_2;
                assert!(encloses(
                    end.height(Ivl::from(10.0)),
                    at_ten.min(there),
                    at_ten.max(there),
                    1e-11
                ));
                let mouth = 9.0 + distance * SQRT_2;
                assert!(encloses(
                    end.radius_at(Ivl::from(base)),
                    mouth.min(9.0),
                    mouth.max(9.0),
                    1e-11
                ));
            }
        }
    }

    #[test]
    fn enclosures_hold_points_of_the_moved_surfaces() {
        let k = Kernel::default();
        let level = Axis2Placement::new(Vec3::new(1.0, 2.0, 3.0), Vec3::X, Vec3::Y);
        let tilted = Axis2Placement::new(
            Vec3::new(4.0, -1.0, 2.5),
            Vec3::new(2.0, -1.0, 0.0),
            Vec3::new(3.0, 6.0, -5.0),
        );
        for frame in [level, tilted] {
            let axis = frame.z_axis();
            let at = frame.origin() - axis * 7.0;
            for angle in [45.0, -30.0] {
                let old = cone(&k, &frame, angle);
                for distance in [0.0, -0.05, 0.05, -0.2, 0.2] {
                    // The screw axis may run either way along the cone's.
                    check_samples(&k, &old, distance, at, axis);
                    check_samples(&k, &old, distance, at, -axis);
                }
            }
        }
    }

    #[test]
    fn the_coaxial_budget_separates_two_nearly_equal_shifts() {
        let k = Kernel::default();
        let shifted = |x: f64| {
            let frame = Axis2Placement::new(Vec3::new(x, 0.0, 0.0), Vec3::X, Vec3::Y);
            cone(&k, &frame, 45.0)
        };
        let accepted = |old: &Surface| motion(&k, old, old, Vec3::ZERO, Vec3::Z).is_some();
        assert!(accepted(&shifted(0.9 * BUDGET)));
        assert!(!accepted(&shifted(1.1 * BUDGET)));
        assert!(!accepted(&shifted(0.001)));
        check_samples(&k, &shifted(0.9 * BUDGET), 0.05, Vec3::ZERO, Vec3::Z);

        // A frame on the axis but leaning: its rim is twice the budget high.
        let lean = 2.0 * BUDGET / 9.0;
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::new(1.0, 0.0, lean), Vec3::Y);
        assert!(!accepted(&cone(&k, &frame, 45.0)));
    }

    #[test]
    fn another_angle_axis_or_surface_is_no_conical_end() {
        let k = Kernel::default();
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let old = cone(&k, &frame, 45.0);
        let refused = |a: &Surface, b: &Surface| motion(&k, a, b, Vec3::ZERO, Vec3::Z).is_none();
        assert!(refused(&old, &cone(&k, &frame, 44.0)));
        assert!(refused(&old, &cone(&k, &frame, -45.0)));
        let turned = Axis2Placement::new(Vec3::ZERO, Vec3::Y, -Vec3::X);
        assert!(refused(&old, &cone(&k, &turned, 45.0)));
        assert!(motion(&k, &old, &old, Vec3::ZERO, Vec3::X).is_none());

        let cylinder = Surface::from(Cone::create_canonical_cylinder(&k, &frame, 9.0).unwrap());
        assert!(refused(&cylinder, &cylinder));
        assert!(refused(&old, &cylinder));
        assert!(refused(&cylinder, &old));
    }

    #[test]
    fn a_flank_crossing_travels_by_its_closed_form() {
        let k = Kernel::default();
        let screw = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let still = Ivl::from(0.0);
        // In its own meridian this flank rises by 0.35 per unit of radius.
        let flank = Flank {
            section: ScrewOffsetSection::new(
                Vec3::new(8.0, 0.0, 0.2),
                Vec3::new(10.0, 0.0, 0.9),
                &screw,
                0.0,
            )
            .unwrap(),
            radius: Affine {
                origin: Ivl::from(8.0),
                rate: Ivl::from(2.0),
            },
            distance: Affine {
                origin: still,
                rate: still,
            },
            slide: None,
            radial: Vec3::X,
            cancel: None,
        };
        let lands = |rate: f64| {
            [8.3, 9.7].map(|r| Affine {
                origin: Ivl::from(r),
                rate: Ivl::from(rate),
            })
        };
        let rise = Ivl::from(1.5) / Ivl::checked(TAU, TAU);
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let old = cone(&k, &frame, 45.0);

        // Only the cone moves: each crossing slides down a still helix.
        let end = motion(&k, &old, &moved(&k, &old, 0.05), Vec3::ZERO, Vec3::Z).unwrap();
        let (axial, turn) = end.crossing_travel(&flank, lands(0.0), rise, 0.05).unwrap();
        let expected = 0.05 * SQRT_2;
        assert!((expected - 1e-13..=expected + 1e-9).contains(&axial));
        let expected = expected * TAU / 1.5;
        assert!((expected - 1e-12..=expected + 1e-8).contains(&turn));

        // Only the lands move: the cone rises by 0.1 there and the flank by 0.035.
        let fixed = motion(&k, &old, &old, Vec3::ZERO, Vec3::Z).unwrap();
        let (axial, turn) = fixed
            .crossing_travel(&flank, lands(0.1), rise, 0.1)
            .unwrap();
        assert!((0.1 - 1e-13..=0.1 + 1e-9).contains(&axial));
        assert!(turn >= 0.065 * TAU / 1.5 - 1e-12 && turn.is_finite());

        // Without a rise every turn of the flank meets the cone alike.
        assert!(fixed
            .crossing_travel(&flank, lands(0.0), still, 0.1)
            .is_err());
    }
}
