//! Services outside the kernel's operations: the sketch solver's dual numbers, the display plan,
//! the ISO 10303-21 parser, the forms helpers and the midsurface feature's helpers. They read
//! scx's values and make no body. The rest of SolidCraft takes them from here, under the module
//! names it has always used.

pub mod form_affine;

/// The midsurface helpers' error.
pub use scx_bodyq::BodyqError as Error;
pub use scx_deform::morph;
pub use scx_forms::guide_curves as form_guide_curves;
/// The Forms gestures' point transforms and readouts (`scx_forms::transform`), and main's stepped
/// scale factors.
pub mod form_transform {
    pub use scx_forms::transform::*;

    /// 2^52 steps: beyond it adjacent whole steps cannot be represented reliably.
    const MAX_STEPS: f64 = 4_503_599_627_370_496.0;

    /// Scale factors stepped to `1 + k * step` for a whole `k`, so a factor of one stays one (main's
    /// `quantise_factors`, #39166). A factor that would step to zero or below takes the smallest
    /// positive one of the steps instead. `None` for a step that is not finite and positive, or a
    /// factor that is not finite.
    #[must_use]
    pub fn quantise_factors(factors: [f64; 3], step: f64) -> Option<[f64; 3]> {
        if !step.is_finite() || step <= 0.0 {
            return None;
        }
        // For a step that divides one, such as 1/49, the division can round to a `k` one too low,
        // where `1 + k * step` is zero but for rounding.
        let mut lowest = (-1.0 / step).floor() + 1.0;
        if 1.0 + lowest * step <= f64::EPSILON {
            lowest += 1.0;
        }
        let stepped = factors.map(|factor| {
            let count = ((factor - 1.0) / step).round().max(lowest);
            (factor.is_finite() && count.abs() <= MAX_STEPS).then_some(1.0 + count * step).filter(|f| f.is_finite() && *f > 0.0)
        });
        let [Some(x), Some(y), Some(z)] = stepped else { return None };
        Some([x, y, z])
    }

    #[cfg(test)]
    mod tests {
        use super::quantise_factors;

        /// Factors step to the nearest whole step from one, and never to zero or below: with a step
        /// of 1/49, -3 takes 1 - 48/49.
        #[test]
        fn factors_step_from_one_and_stay_positive() {
            assert_eq!(quantise_factors([1.3, 1.0, 1.0], 0.25), Some([1.25, 1.0, 1.0]));
            let least = quantise_factors([-3.0, 0.0, 1.0], 1.0 / 49.0);
            assert!(least.is_some_and(|[x, y, z]| (x - 1.0 / 49.0).abs() < 1e-12 && x == y && z == 1.0), "{least:?}");
            assert_eq!(quantise_factors([1.0; 3], 0.0), None);
            assert_eq!(quantise_factors([f64::NAN, 1.0, 1.0], 0.1), None);
        }
    }
}
/// Source facets and swept profile descriptors, before the importer builds bodies.
pub use scx_interchange as faceted_exchange;
pub use scx_num::mesh_edit;
pub use scx_p21 as p21;
/// The sketch solver's forward-mode dual numbers, and main's three checks of a 3D sketch drag on
/// them (#30541: cad-geom's `constraint` module, which scx's `wire::num` does not have).
pub mod constraint {
    pub use scx_sketch::wire::num::*;

    /// The length of the arc from `s` through `m` to `e`. The angle at `m` between the two ends is half
    /// a turn less half the arc's sweep, so this holds for arcs of more than half a turn too (main's
    /// `constraint::arc_length`).
    pub fn arc_length<T: Num>(s: V<T>, m: V<T>, e: V<T>) -> T {
        let (u, v) = (s - m, m - e);
        circumradius(s, m, e) * T::num(2.0) * u.cross(v).len().atan2(u.dot(v))
    }

    /// The mirror image of `p` across the plane through `origin` with the unit `normal` (main's
    /// `constraint::across_plane`).
    pub fn across_plane<T: Num>(p: V<T>, origin: V<T>, normal: V<T>) -> V<T> {
        p - normal.scale(plane_distance(p, origin, normal) * T::num(2.0))
    }

    /// Whether a feasible target correction made measurable progress. The positional threshold is
    /// the caller's constraint acceptance tolerance, in the same units (main's
    /// `constraint::target_progress`, #30541).
    pub fn target_progress(points: impl IntoIterator<Item = (V<f64>, V<f64>, V<f64>)>, tolerance: f64) -> bool {
        let mut movement = 0.0;
        let mut old_cost = 0.0;
        let mut new_cost = 0.0;
        for (before, after, target) in points {
            let moved = after - before;
            let old = target - before;
            let new = target - after;
            movement += moved.dot(moved);
            old_cost += old.dot(old);
            new_cost += new.dot(new);
        }
        movement > tolerance * tolerance && new_cost < old_cost
    }

    /// Whether every point moves to its target by one shared vector (`moves`: each point with its
    /// target), to `tolerance` (a length) (main's `constraint::one_translation`, #30541).
    #[must_use]
    pub fn one_translation(moves: &[([f64; 3], [f64; 3])], tolerance: f64) -> bool {
        let shift = |(from, to): &([f64; 3], [f64; 3])| V::<f64>::of(*to) - V::<f64>::of(*from);
        moves.first().is_none_or(|first| {
            let d = shift(first);
            moves.iter().all(|m| (shift(m) - d).len() <= tolerance)
        })
    }

    /// Up to four of `points` that fix a rigid shape through each point's distances to them: the
    /// first, the one farthest from it, the one farthest from their line and the one farthest from
    /// their plane, each only where it lies more than `tolerance` off the ones before (a line's
    /// points give two, a flat shape's three). Indices into `points` (main's
    /// `constraint::rigid_anchors`, #30541).
    #[must_use]
    pub fn rigid_anchors(points: &[[f64; 3]], tolerance: f64) -> Vec<usize> {
        let Some(&first) = points.first() else {
            return Vec::new();
        };
        let o = V::<f64>::of(first);
        let farthest = |score: &dyn Fn(V<f64>) -> f64| {
            points
                .iter()
                .enumerate()
                .map(|(i, p)| (score(V::of(*p) - o), i, *p))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|(d, _, _)| *d > tolerance)
        };
        let mut out = vec![0];
        let Some((d, a, pa)) = farthest(&|q| q.len()) else {
            return out;
        };
        out.push(a);
        let u = (V::<f64>::of(pa) - o).scale(1.0 / d);
        let Some((_, b, pb)) = farthest(&|q| (q - u.scale(q.dot(u))).len()) else {
            return out;
        };
        out.push(b);
        let n = u.cross(V::<f64>::of(pb) - o);
        let n = n.scale(1.0 / n.len());
        if let Some((_, c, _)) = farthest(&|q| q.dot(n).abs()) {
            out.push(c);
        }
        out
    }

    /// main's cad-geom tests of the three helpers (#30541).
    #[cfg(test)]
    #[allow(clippy::unwrap_used)]
    mod tests {
        use super::*;

        #[test]
        fn rigid_anchors_take_as_many_points_as_the_shape_spans() {
            let line = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [4.0, 0.0, 0.0]];
            assert_eq!(rigid_anchors(&line, 1e-9), vec![0, 2]);
            let flat = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 1.0, 0.0]];
            assert_eq!(rigid_anchors(&flat, 1e-9), vec![0, 1, 2]);
            // The farthest from the origin is (4, 0, 0), which gives the X axis. Off that axis (1, 1, 3)
            // is sqrt(10) away and (1, 2, 0) only 2, so it comes third; the plane through the three
            // is normal to (0, -3, 1), and (1, 2, 0) lies 6 off it, so it comes last.
            let solid = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [1.0, 2.0, 0.0], [1.0, 1.0, 3.0]];
            assert_eq!(rigid_anchors(&solid, 1e-9), vec![0, 1, 3, 2]);
            assert_eq!(rigid_anchors(&[[1.0, 1.0, 1.0]; 3], 1e-9), vec![0]);
            assert!(rigid_anchors(&[], 1e-9).is_empty());
        }

        #[test]
        fn a_mirror_image_is_as_far_on_the_other_side() {
            let (o, n) = (V::<f64>::of([1.0, 1.0, 1.0]), V::<f64>::of([0.6, 0.0, 0.8]));
            // 5 from the plane, straight off a point on it.
            let foot = V::<f64>::of([1.8, 7.0, 0.4]);
            let image = across_plane(foot + n.scale(5.0), o, n);
            assert!((image - (foot - n.scale(5.0))).len() < 1e-12);
            assert!((across_plane(foot, o, n) - foot).len() < 1e-12);
        }

        #[test]
        fn an_arc_length_covers_less_and_more_than_half_a_turn() {
            use solidcraft_math::det;
            // Radius 10 about (1, 2, 3) in a plane square to Y, from 0 to `sweep`.
            let at = |a: f64| V::<f64>::of([1.0 + 10.0 * det::cos(a), 2.0, 3.0 + 10.0 * det::sin(a)]);
            for degrees in [1.0_f64, 90.0, 180.0, 270.0, 359.0] {
                let sweep = degrees.to_radians();
                for middle in [0.5, 0.2] {
                    let length = arc_length(at(0.0), at(sweep * middle), at(sweep));
                    assert!((length - 10.0 * sweep).abs() < 1e-7, "{degrees}: {length}");
                }
            }
        }

        #[test]
        fn one_translation_needs_the_same_shift_for_every_point() {
            let moved = [([0.0, 0.0, 0.0], [3.0, 4.0, 2.0]), ([0.0, 10.0, 0.0], [3.0, 14.0, 2.0])];
            assert!(one_translation(&moved, 1e-9));
            let turned = [([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]), ([0.0, 10.0, 0.0], [-10.0, 0.0, 0.0])];
            assert!(!one_translation(&turned, 1e-9));
            assert!(one_translation(&[], 1e-9));
        }

        #[test]
        fn target_progress_accepts_partial_motion_but_rejects_stationary_or_worse_poses() {
            let before = V::<f64>::of([0.0, 0.0, 0.0]);
            let target = V::<f64>::of([3.0, 4.0, 0.0]);
            // Holding X still permits the Y target: squared error falls from 25 to 9.
            let partial = V::<f64>::of([0.0, 4.0, 0.0]);
            assert!(target_progress([(before, partial, target)], 1e-6));
            assert!(!target_progress([(before, before, target)], 1e-6));
            // Motion alone is insufficient: moving away increases squared error to 100.
            let away = V::<f64>::of([-3.0, -4.0, 0.0]);
            assert!(!target_progress([(before, away, target)], 1e-6));
            // Reaching an already-nearby target below the positional tolerance is noise.
            let nearby = V::<f64>::of([1e-8, 0.0, 0.0]);
            assert!(!target_progress([(before, nearby, nearby)], 1e-6));
            assert!(!target_progress([], 1e-6));
        }
    }
}

/// Faces that face each other: planes and cylinders.
pub mod face_pair {
    pub use scx_bodyq::{
        Apart, CylinderFace, Directions, DraftedPlanes, Facing, FacingCylinders, FacingPlanes, OutwardPlane, axial_range_in, cylinder_face,
        drafted_planes, facing_cylinders, facing_planes, material_toward_axis, outward_plane, round_directions,
    };
}

/// Where two midsurface sheets meet.
pub mod mid_joint {
    pub use scx_bodyq::{Line3, Meeting, Moved, move_edge_onto_line, planes_meeting};
}

/// A midsurface sheet's walls.
pub mod mid_sheet {
    pub use scx_bodyq::{Holds, Wall, from_frame, in_frame, onto_plane, polygon_area, wall_holds};
    pub use scx_num::frame::Frame;
}

pub use solidcraft_kernel_services::FormsError;
pub use solidcraft_kernel_services::form_cage;
pub use solidcraft_kernel_services::form_curves;
pub use solidcraft_kernel_services::form_fill;
pub use solidcraft_kernel_services::form_match;
pub use solidcraft_kernel_services::form_pipe;
pub use solidcraft_kernel_services::form_subdivision;
pub use solidcraft_kernel_services::forms_view_queries;
pub use solidcraft_kernel_services::ordered_solve;
pub use solidcraft_kernel_services::parameter_line;
pub use solidcraft_kernel_services::rational_rim;

pub use crate::placement::Rigid;

/// The display plan and meshes (`scx_tess`).
pub mod tess {
    pub use scx_tess::FacePlan;
    pub use scx_tess::Form as EvalSurface;
    pub use scx_tess::Mesh;
    pub use scx_tess::PoleNode;
    pub use scx_tess::PoleRule;
    pub use scx_tess::TessPlan;
    pub use scx_tess::plan;
}
