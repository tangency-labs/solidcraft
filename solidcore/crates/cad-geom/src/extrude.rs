//! Extents and wall sections of an extrusion along its direction.

use crate::{affine, prelude::*, vector};
use cad_values::{Plane, Region2, Vec3};

/// Positive and negative wing `(start, end)` intervals for a symmetric-offset extrude with
/// clearance `gap` on each side of the symmetry plane and `half` distance per wing.
#[must_use]
pub fn symmetric_offset_intervals(gap: f64, half: f64) -> [(f64, f64); 2] {
    let gap = gap.abs();
    [(gap, gap + half), (-gap - half, -gap)]
}

/// A section through the outer wall at the neutral plane of a drafted extrusion.
#[derive(Clone, Copy, Debug)]
pub struct NeutralWall {
    /// Point on the start rim in world coordinates.
    pub foot: [f64; 3],
    /// In-plane normal pointing away from the material.
    pub outward: [f64; 3],
}

impl NeutralWall {
    /// Return the zero-angle direction and the axis that tilts it outwards
    /// for positive draft, even on a reversed extrusion.
    pub fn turn(&self, axis: Vec3, span: f64) -> Option<[[f64; 3]; 2]> {
        if !span.is_finite() || span == 0. {
            return None;
        }
        let zero = if span < 0. { -axis } else { axis };
        let zero = affine::directed_unit(zero.into())?;
        let [tangent, _] = affine::frame_axes(zero, self.outward)?;
        let turn = vector::scaled(tangent, -1.);
        Some([zero, turn])
    }
}

/// Pick a wall on the plane parallel to the profile through the start point.
/// The view directions rank analytic rim samples, never displace them. The
/// tangent is normal to the section, so a nearly perpendicular view of the
/// tangent leaves the turn edge-on. Return none if no section is usable.
pub fn neutral_wall(
    support: &Plane,
    start: Vec3,
    regions: &[&Region2],
    right: Vec3,
    back: Vec3,
) -> Option<NeutralWall> {
    let plane = support.offset(support.height(start));
    let mut best: Option<(f64, NeutralWall)> = None;
    for region in regions {
        let rim = &region.outer;
        let area = rim.signed_area();
        if !area.is_finite() || area == 0. {
            return None;
        }
        for edge in &rim.segs {
            for t in [0.5, 0.25, 0.75] {
                let Some(tangent) = edge.derivative(t).normalized() else {
                    continue;
                };
                let Some(facing) =
                    affine::direction_cosine(plane.dir_to_world(tangent).into(), back.into())
                else {
                    continue;
                };
                if facing.abs() < 0.05 {
                    continue;
                }
                let radial = if area > 0. {
                    -tangent.perp()
                } else {
                    tangent.perp()
                };
                let outward = plane.dir_to_world(radial).into();
                let score = facing.abs() - affine::direction_cosine(outward, right.into())?;
                if best.is_none_or(|(old, _)| score > old) {
                    let foot = plane.to_world(edge.point_at(t));
                    if foot.is_finite() {
                        best = Some((
                            score,
                            NeutralWall {
                                foot: foot.into(),
                                outward,
                            },
                        ));
                    }
                }
            }
        }
    }
    best.map(|(_, wall)| wall)
}

/// Reach that limits a draft angle. The opposite span is measured along
/// the opposite axis. Opposite signs would place both ends on one side.
/// A shared angle has to be safe at the farther of the two ends.
pub fn draft_height(span: f64, opposite: Option<f64>, linked: bool) -> Option<f64> {
    if !span.is_finite() {
        return None;
    }
    let mut height = span.abs();
    if let Some(other) = opposite {
        if !other.is_finite()
            || (other != 0. && span != 0. && other.is_sign_negative() != span.is_sign_negative())
        {
            return None;
        }
        if linked {
            height = height.max(other.abs());
        }
    }
    (height > 1e-9).then_some(height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::{Loop2, Vec2};

    #[test]
    fn shifted_wall_preserves_outward_draft_for_both_windings_and_spans() {
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
        let start = Vec3::new(5., 2., 3.);
        let rim = Loop2::polygon(&[
            Vec2::ZERO,
            Vec2::new(10., 0.),
            Vec2::new(10., 4.),
            Vec2::new(0., 4.),
        ]);
        for outer in [rim.clone(), rim.reversed()] {
            let region = Region2 {
                outer,
                holes: Vec::new(),
            };
            let wall = neutral_wall(&plane, start, &[&region], Vec3::X, Vec3::Y).unwrap();
            assert_eq!(wall.foot, [0., 2., 3.]);
            assert_eq!(wall.outward, [-1., 0., 0.]);
            for span in [-10., 10.] {
                let [zero, turn] = wall.turn(Vec3::Z, span).unwrap();
                assert_eq!(vector::cross(turn, zero), wall.outward);
            }
            assert!(neutral_wall(&plane, start, &[&region], Vec3::X, Vec3::Z).is_none());
        }
        assert!(neutral_wall(&plane, start, &[], Vec3::X, Vec3::Y).is_none());
    }

    #[test]
    fn wall_turn_requires_an_outward_projection() {
        for outward in [[1., 0., 0.], [-1., 0., 0.], [0.; 3], [0., f64::NAN, 0.]] {
            let wall = NeutralWall {
                foot: [0.; 3],
                outward,
            };
            assert!(wall.turn(Vec3::X, 10.).is_none());
        }
        let wall = NeutralWall {
            foot: [0.; 3],
            outward: [1., 1., 0.],
        };
        assert_eq!(
            wall.turn(Vec3::X, 10.).unwrap(),
            [[1., 0., 0.], [0., 0., 1.]]
        );
    }

    #[test]
    fn draft_reach_uses_only_valid_ends() {
        assert_eq!(draft_height(-10., Some(-30.), true), Some(30.));
        assert_eq!(draft_height(-10., Some(-30.), false), Some(10.));
        assert_eq!(draft_height(0., Some(30.), true), Some(30.));
        assert_eq!(draft_height(-10., Some(30.), false), None);
        assert_eq!(draft_height(10., Some(f64::NAN), true), None);
    }
}
