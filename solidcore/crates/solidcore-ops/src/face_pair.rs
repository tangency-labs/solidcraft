//! Facing planes for an application: whether two planar faces look at each other across
//! material, how far apart they are, and the plane halfway between them
//! ([`solidcore::surface::face_pair::facing_planes`], at the kernel's angular and zone
//! tolerances), the same for cylinders, and a cylindrical face's material side, the directions
//! that stay on it, and one cylinder's axial range in another's coordinates. Drafted planes (two
//! sides of a wall tilted apart): their bisector and the wall's thickness at points of it
//! ([`solidcore::surface::face_pair::drafted_planes`]), and a plane moved behind itself. Ops
//! converts the arrays; the kernel decides.

use solidcore::surface::face_pair::{
    drafted_contact_offset as kernel_drafted_contact_offset,
    drafted_planes as kernel_drafted_planes, drafted_thickness as kernel_drafted_thickness,
    drafted_thickness_gradient as kernel_drafted_thickness_gradient,
    facing_planes as kernel_facing_planes, inset as kernel_inset, OutwardPlane as Plane,
};
use solidcore::surface::face_pair_cylinder::{
    axial_range_in as kernel_axial_range_in, facing_cylinders_within as kernel_facing_cylinders,
    material_toward_axis as kernel_material_toward_axis,
    round_directions as kernel_round_directions, wall_steps as kernel_wall_steps,
    CylinderFace as KernelCylinder,
};
use solidcore::Vec3;

use crate::session::{run, Answer};
use crate::Result;

/// A planar face's plane: a point on it and the face's outward normal (any nonzero length).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutwardPlane {
    /// A point on the plane.
    pub point: [f64; 3],
    /// The face's outward normal, as its shell has the face's side.
    pub outward: [f64; 3],
}

/// Two planes that face each other across material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingPlanes {
    /// The distance between the planes along the first plane's normal: the wall's thickness.
    pub thickness: f64,
    /// A point on the plane halfway between them.
    pub mid_point: [f64; 3],
    /// The first plane's unit normal: the halfway plane's side toward the first plane.
    pub toward_first: [f64; 3],
}

fn plane(p: &OutwardPlane) -> Plane {
    Plane {
        point: Vec3::new(p.point[0], p.point[1], p.point[2]),
        outward: Vec3::new(p.outward[0], p.outward[1], p.outward[2]),
    }
}

/// Whether `a` and `b` face each other across material, and if so across how much. `reach` is
/// how far each face's points lie from its own plane's point (`a`'s, then `b`'s): the planes are
/// opposite when the lean between them moves the far end of that reach by no more than the
/// kernel's zone tolerance. `None` is an answer, not a failure: the planes are not opposite
/// within that, or bound air, or are no farther apart than its zone tolerance.
///
/// # Errors
/// The kernel's refusal of a point or normal that is not finite, a normal of zero length, or a
/// reach that is negative or no number ([`crate::Error::Status`]).
pub fn facing_planes(
    a: &OutwardPlane,
    b: &OutwardPlane,
    reach: [f64; 2],
) -> Result<Option<FacingPlanes>> {
    run("face_pair::facing_planes", |k| {
        Ok(
            kernel_facing_planes(k, &plane(a), &plane(b), reach)?.map(|f| FacingPlanes {
                thickness: f.thickness,
                mid_point: [f.mid_point.x, f.mid_point.y, f.mid_point.z],
                toward_first: [f.toward_first.x, f.toward_first.y, f.toward_first.z],
            }),
        )
    })
}

/// Two points on the side edges of a prismatic end, and the radius tangent
/// to the two opposite walls. The end may slope across the wall spacing.
pub struct FullRoundSection {
    /// Edge midpoints in wall order.
    pub points: [[f64; 3]; 2],
    /// Half the wall spacing.
    pub radius: f64,
}

impl crate::Body {
    /// Check the two selected walls, their straight edges on the end, and the
    /// caps at either end of the edges. Each wall gives its face, edge index
    /// and edge direction. Indices are in `order`. A non-prismatic section
    /// or walls that do not face each other give no result.
    ///
    /// # Errors
    /// Invalid indices or a kernel failure querying the faces or edges.
    pub fn full_round_section(
        &self,
        order: &crate::Order,
        walls: [(usize, usize, [f64; 3]); 2],
        caps: [usize; 2],
    ) -> Result<Option<FullRoundSection>> {
        let wall = |(face, edge, direction)| -> Result<Option<OutwardPlane>> {
            let Some(normal) = self.face_plane_normal(order, face)? else {
                return Ok(None);
            };
            let point = self.edge_middle(order, edge)?;
            for cap in caps {
                if self
                    .face_square_level(order, cap, direction, point)?
                    .is_none()
                {
                    return Ok(None);
                }
            }
            Ok(Some(OutwardPlane {
                point,
                outward: normal.value,
            }))
        };
        let [first, second] = walls;
        let (Some(a), Some(b)) = (wall(first)?, wall(second)?) else {
            return Ok(None);
        };
        let (lo, hi) = self.bounds()?;
        run("face_pair::full_round_section", |k| {
            let radius = solidcore::surface::face_pair::full_round_radius(
                k,
                [&plane(&a), &plane(&b)],
                [vec(lo), vec(hi)],
            )?;
            Ok(radius.map(|radius| FullRoundSection {
                points: [a.point, b.point],
                radius,
            }))
        })
    }
}

/// Two planes whose outward normals point apart, leaning apart past the kernel's zone tolerance
/// over the faces' reach: a drafted wall's two sides, and the plane halfway between them (their bisector).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DraftedPlanes {
    /// The angle between the two planes, in degrees: more than the kernel's angular tolerance,
    /// less than 90.
    pub draft_degrees: f64,
    /// The bisector: a point on it and its unit normal, toward the first plane's side.
    pub bisector: OutwardPlane,
    /// A frame in the bisector: `x` along the line the two planes meet in, `y` at right angles to
    /// it in the bisector (both unit; `x` cross `y` is the bisector's normal).
    pub x: [f64; 3],
    /// See `x`.
    pub y: [f64; 3],
}

impl Answer for OutwardPlane {}

/// The bisector of the drafted planes `a` and `b`, judged over the faces' `reach` as
/// [`facing_planes`] judges it. `None` is an answer, not a failure: the planes are parallel
/// within that ([`facing_planes`] pairs them), or their normals do not point apart. Whether material lies between them is read from
/// [`drafted_thickness`] where the faces overlap.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a point or normal that is not finite, or a
/// normal of zero length, or a reach that is negative or no number.
pub fn drafted_planes(
    a: &OutwardPlane,
    b: &OutwardPlane,
    reach: [f64; 2],
) -> Result<Option<DraftedPlanes>> {
    run("face_pair::drafted_planes", |k| {
        Ok(
            kernel_drafted_planes(k, &plane(a), &plane(b), reach)?.map(|d| DraftedPlanes {
                draft_degrees: d.draft_degrees,
                bisector: OutwardPlane {
                    point: [d.bisector.point.x, d.bisector.point.y, d.bisector.point.z],
                    outward: [
                        d.bisector.outward.x,
                        d.bisector.outward.y,
                        d.bisector.outward.z,
                    ],
                },
                x: [d.x.x, d.x.y, d.x.z],
                y: [d.y.x, d.y.y, d.y.z],
            }),
        )
    })
}

/// The drafted wall's thickness between `a` and `b` at each of `points`: along the bisector's
/// normal through the point, positive behind both planes (in the wall), negative in front of
/// both.
///
/// # Errors
/// [`crate::Error::Argument`] for more points than the kernel takes, checked before they are
/// converted; the kernel's refusal ([`crate::Error::Status`]) of a plane or point that is not
/// finite, a normal of zero length, or planes that are not drafted.
pub fn drafted_thickness(
    a: &OutwardPlane,
    b: &OutwardPlane,
    points: &[[f64; 3]],
) -> Result<Vec<f64>> {
    // Refused before the conversion: a batch past the kernel's limit is not copied first.
    if points.len() > solidcore::surface::mid_sheet::MAX_POINTS {
        return Err(crate::Error::Argument);
    }
    let points: Vec<Vec3> = points.iter().copied().map(vec).collect();
    run("face_pair::drafted_thickness", |k| {
        kernel_drafted_thickness(k, &plane(a), &plane(b), &points)
    })
}

/// How the drafted wall's thickness between `a` and `b` changes across its bisector, mm per mm
/// ([`solidcore::surface::face_pair::drafted_thickness_gradient`]): in the bisector, square to
/// the line the planes meet in, away from it, `2 tan(draft / 2)` long.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a plane that is not finite, a normal of
/// zero length, or planes that are not drafted.
pub fn drafted_thickness_gradient(a: &OutwardPlane, b: &OutwardPlane) -> Result<[f64; 3]> {
    run("face_pair::drafted_thickness_gradient", |k| {
        let g = kernel_drafted_thickness_gradient(k, &plane(a), &plane(b))?;
        Ok([g.x, g.y, g.z])
    })
}

/// How far apart a drafted wall's mid-sheet region and a neighbour's can stand where they only
/// touch, mm ([`solidcore::surface::face_pair::drafted_contact_offset`]): `thickest` times the
/// draft (`draft_degrees`, in radians) over 2.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a thickness or draft that is not finite or
/// is negative.
pub fn drafted_contact_offset(thickest: f64, draft_degrees: f64) -> Result<f64> {
    run("face_pair::drafted_contact_offset", |_| {
        kernel_drafted_contact_offset(thickest, draft_degrees)
    })
}

/// `p` moved `by` behind itself, against its outward normal (which comes back unit length).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a plane or distance that is not finite, or
/// a normal of zero length.
pub fn inset(p: &OutwardPlane, by: f64) -> Result<OutwardPlane> {
    run("face_pair::inset", |_| {
        let moved = kernel_inset(&plane(p), by)?;
        Ok(OutwardPlane {
            point: [moved.point.x, moved.point.y, moved.point.z],
            outward: [moved.outward.x, moved.outward.y, moved.outward.z],
        })
    })
}

/// A cylindrical face's cylinder: a point on its axis, the axis, the radius, and whether the
/// face's material lies toward the axis (the outside of a tube) and not away from it (a bore).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderFace {
    /// A point on the axis.
    pub axis_point: [f64; 3],
    /// The axis direction (any nonzero length).
    pub axis: [f64; 3],
    /// The radius (positive).
    pub radius: f64,
    /// Whether the material lies toward the axis.
    pub material_toward_axis: bool,
}

/// Two cylinders that face each other across material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingCylinders {
    /// The wall's thickness: the outer radius less the inner.
    pub thickness: f64,
    /// The radius of the cylinder halfway between them.
    pub mid_radius: f64,
    /// A point on the shared axis.
    pub axis_point: [f64; 3],
    /// The shared axis's unit direction.
    pub axis: [f64; 3],
    /// How far apart the two axes are (0 when they are one): the wall is `thickness` thick to
    /// within this everywhere.
    pub apart: f64,
}

fn cylinder(c: &CylinderFace) -> KernelCylinder {
    KernelCylinder {
        axis_point: Vec3::new(c.axis_point[0], c.axis_point[1], c.axis_point[2]),
        axis: Vec3::new(c.axis[0], c.axis[1], c.axis[2]),
        radius: c.radius,
        material_toward_axis: c.material_toward_axis,
    }
}

/// Whether the cylinders `a` and `b` face each other across material (one axis, the outer's
/// material toward it and the inner's away, the radii apart by more than the kernel's zone
/// tolerance), and if so across how much. `None` is an answer, not a failure.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a point, axis or radius that is not finite,
/// a radius that is not positive, or an axis of zero length.
pub fn facing_cylinders(a: &CylinderFace, b: &CylinderFace) -> Result<Option<FacingCylinders>> {
    facing_cylinders_within(a, b, 0.0)
}

/// [`facing_cylinders`], with the two axes parallel and up to `apart` from each other
/// ([`solidcore::surface::face_pair_cylinder::facing_cylinders_within`]).
///
/// # Errors
/// As [`facing_cylinders`], and for an `apart` that is negative or not finite.
pub fn facing_cylinders_within(
    a: &CylinderFace,
    b: &CylinderFace,
    apart: f64,
) -> Result<Option<FacingCylinders>> {
    run("face_pair::facing_cylinders", |k| {
        Ok(
            kernel_facing_cylinders(k, &cylinder(a), &cylinder(b), apart)?.map(|f| {
                FacingCylinders {
                    thickness: f.thickness,
                    mid_radius: f.mid_radius,
                    axis_point: [f.axis_point.x, f.axis_point.y, f.axis_point.z],
                    axis: [f.axis.x, f.axis.y, f.axis.z],
                    apart: f.apart,
                }
            }),
        )
    })
}

fn vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// Whether a cylindrical face's material lies toward its axis (through `axis_point` along `axis`),
/// read at the face's `point` from its `outward` normal there
/// ([`solidcore::surface::face_pair_cylinder::material_toward_axis`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a point or vector that is not finite, an
/// axis or normal of zero length, or a point on the axis.
pub fn material_toward_axis(
    axis_point: [f64; 3],
    axis: [f64; 3],
    point: [f64; 3],
    outward: [f64; 3],
) -> Result<bool> {
    run("face_pair::material_toward_axis", |_| {
        kernel_material_toward_axis(vec(axis_point), vec(axis), vec(point), vec(outward))
    })
}

/// The unit directions that stay on a cylindrical face from one of its points, where a curve runs
/// along `along`: both ways along `axis`, then both ways round it unless the curve runs along the
/// axis ([`solidcore::surface::face_pair_cylinder::round_directions`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a vector that is not finite, or an axis of
/// zero length.
pub fn round_directions(axis: [f64; 3], along: [f64; 3]) -> Result<Vec<[f64; 3]>> {
    run("face_pair::round_directions", |_| {
        Ok(kernel_round_directions(vec(axis), vec(along))?
            .into_iter()
            .map(|d| [d.x, d.y, d.z])
            .collect())
    })
}

/// The unit directions that stay inside a round wall from one of its points, where `across` points
/// across the wall at right angles to `axis`: both ways along the axis, then both ways round it
/// ([`solidcore::surface::face_pair_cylinder::wall_steps`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a vector that is not finite, an axis of
/// zero length, or an `across` that runs along the axis.
pub fn wall_steps(axis: [f64; 3], across: [f64; 3]) -> Result<Vec<[f64; 3]>> {
    run("face_pair::wall_steps", |_| {
        Ok(kernel_wall_steps(vec(axis), vec(across))?
            .into_iter()
            .map(|d| [d.x, d.y, d.z])
            .collect())
    })
}

/// Cylinder `b`'s axial range `range` read in cylinder `a`'s axial coordinates, low end first
/// ([`solidcore::surface::face_pair_cylinder::axial_range_in`]).
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of an axis point, axis or range end that is not
/// finite, or an axis of zero length.
pub fn axial_range_in(a: &CylinderFace, b: &CylinderFace, range: [f64; 2]) -> Result<[f64; 2]> {
    run("face_pair::axial_range_in", |_| {
        kernel_axial_range_in(&cylinder(a), &cylinder(b), range)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cylinders_side_directions_and_range_through_ops() {
        // Axis z: at (10, 0, 5) a normal +x is an outside, -x a bore.
        let (o, z) = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert!(material_toward_axis(o, z, [10.0, 0.0, 5.0], [1.0, 0.0, 0.0]).unwrap());
        assert!(!material_toward_axis(o, z, [10.0, 0.0, 5.0], [-1.0, 0.0, 0.0]).unwrap());
        assert!(material_toward_axis(o, z, [0.0, 0.0, 5.0], [1.0, 0.0, 0.0]).is_err());
        // At (10, 0, 0) on the radius-10 cylinder about z, an edge along +y: the face's tangent
        // plane there is spanned by z and y (both at right angles to the radial +x).
        assert_eq!(
            round_directions([0.0, 0.0, 2.0], [0.0, 3.0, 0.0]).unwrap(),
            vec![
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0]
            ]
        );
        assert!(round_directions([0.0; 3], [0.0, 1.0, 0.0]).is_err());
        // From (9, 0, 5) inside the wall of radii 8 and 10 about z, across +x to the outside:
        // round the axis is z × x = +y.
        assert_eq!(
            wall_steps([0.0, 0.0, 2.0], [1.0, 0.0, 0.0]).unwrap(),
            vec![
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0]
            ]
        );
        assert!(wall_steps([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]).is_err());
        // b from z = 50 downward: its 10..30 is a's 20..40.
        let a = CylinderFace {
            axis_point: o,
            axis: z,
            radius: 10.0,
            material_toward_axis: true,
        };
        let b = CylinderFace {
            axis_point: [0.0, 0.0, 50.0],
            axis: [0.0, 0.0, -1.0],
            radius: 8.0,
            material_toward_axis: false,
        };
        assert_eq!(axial_range_in(&a, &b, [10.0, 30.0]).unwrap(), [20.0, 40.0]);
        assert!(axial_range_in(&a, &b, [f64::NAN, 30.0]).is_err());
    }

    #[test]
    fn a_tube_wall_pairs_through_ops() {
        let outer = CylinderFace {
            axis_point: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            radius: 10.0,
            material_toward_axis: true,
        };
        let bore = CylinderFace {
            axis_point: [0.0, 0.0, 9.0],
            axis: [0.0, 0.0, 2.0],
            radius: 8.0,
            material_toward_axis: false,
        };
        let pair = facing_cylinders(&outer, &bore).unwrap().unwrap();
        assert!(
            (pair.thickness - 2.0).abs() < 1e-12 && (pair.mid_radius - 9.0).abs() < 1e-12,
            "{pair:?}"
        );
        let air = CylinderFace {
            radius: 12.0,
            ..bore
        };
        assert_eq!(facing_cylinders(&outer, &air).unwrap(), None);
        let bad = CylinderFace {
            radius: f64::NAN,
            ..bore
        };
        assert!(facing_cylinders(&outer, &bad).is_err());
    }

    fn at(p: [f64; 3], n: [f64; 3]) -> OutwardPlane {
        OutwardPlane {
            point: p,
            outward: n,
        }
    }

    #[test]
    fn a_plates_faces_pair_through_ops() {
        let top = at([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        let bottom = at([5.0, -3.0, 0.0], [0.0, 0.0, -1.0]);
        let pair = facing_planes(&top, &bottom, [10.0; 2]).unwrap().unwrap();
        assert!((pair.thickness - 2.0).abs() < 1e-12, "{pair:?}");
        assert!((pair.mid_point[2] - 1.0).abs() < 1e-12, "{pair:?}");
        assert!((pair.toward_first[2] - 1.0).abs() < 1e-12, "{pair:?}");
    }

    #[test]
    fn air_between_is_no_pair_and_nonsense_is_refused() {
        let low = at([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let high = at([0.0, 0.0, 2.0], [0.0, 0.0, -1.0]);
        assert_eq!(facing_planes(&low, &high, [10.0; 2]).unwrap(), None);
        assert!(
            facing_planes(&low, &at([f64::NAN, 0.0, 0.0], [0.0, 0.0, -1.0]), [10.0; 2]).is_err()
        );
        assert!(facing_planes(&low, &at([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]), [10.0; 2]).is_err());
    }

    #[test]
    fn a_drafted_wall_pairs_through_ops() {
        // The bottom z = 0 facing down; the top through (0, 0, 2) facing up and back along x,
        // tilted 4 degrees about y: (-sin 4, 0, cos 4), sin 4 = 0.0697564737441253,
        // cos 4 = 0.9975640502598242 (literal: ops computes no geometry, not even in tests).
        let (s4, c4) = (0.069_756_473_744_125_3, 0.997_564_050_259_824_2);
        let top = at([0.0, 0.0, 2.0], [-s4, 0.0, c4]);
        let bottom = at([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        let d = drafted_planes(&top, &bottom, [10.0; 2]).unwrap().unwrap();
        assert!((d.draft_degrees - 4.0).abs() < 1e-9, "{d:?}");
        // At the origin the bisector's normal chord meets the bottom at 0 and the top a little
        // above 2: positive, about 2.
        let t = drafted_thickness(&top, &bottom, &[[0.0, 0.0, 1.0]]).unwrap();
        assert!(t[0] > 1.99 && t[0] < 2.01, "{t:?}");
        assert!(drafted_thickness(&top, &bottom, &[[f64::NAN, 0.0, 0.0]]).is_err());
        // Past the kernel's limit, refused before the batch is converted.
        let over = vec![[0.0, 0.0, 1.0]; solidcore::surface::mid_sheet::MAX_POINTS + 1];
        assert_eq!(
            drafted_thickness(&top, &bottom, &over),
            Err(crate::Error::Argument)
        );
        // Parallel: no draft, and no thickness to read.
        let flat_top = at([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        assert_eq!(drafted_planes(&flat_top, &bottom, [10.0; 2]).unwrap(), None);
        assert!(drafted_thickness(&flat_top, &bottom, &[[0.0, 0.0, 1.0]]).is_err());
        let moved = inset(&at([0.0, 0.0, 2.0], [0.0, 0.0, 4.0]), 0.5).unwrap();
        assert_eq!(moved, at([0.0, 0.0, 1.5], [0.0, 0.0, 1.0]));
        // The thickness grows 2 tan 2 = 0.0698416... mm per mm (literal), square to y, along
        // which the planes meet; moving that way from the origin's bisector point adds as much.
        let g = drafted_thickness_gradient(&top, &bottom).unwrap();
        let len = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).abs();
        assert!(
            (len - 0.069_841_6_f64 * 0.069_841_6).abs() < 1e-8 && g[1].abs() < 1e-15,
            "{g:?}"
        );
        let along =
            drafted_thickness(&top, &bottom, &[[0.0, 0.0, 1.0], [g[0], g[1], 1.0 + g[2]]]).unwrap();
        assert!((along[1] - along[0] - len).abs() < 1e-9, "{along:?} {len}");
        assert!(drafted_thickness_gradient(&flat_top, &bottom).is_err());
        // The contact offset: 3 mm at 6 degrees (0.104719755 rad) over 2.
        let off = drafted_contact_offset(3.0, 6.0).unwrap();
        assert!(
            (off - 3.0 * 0.104_719_755_119_66 * 0.5).abs() < 1e-12,
            "{off}"
        );
        assert!(drafted_contact_offset(f64::NAN, 1.0).is_err());
    }
}
