//! The plane geometry of a mid-sheet: what lies inside a thin wall (so a face no wider than the
//! wall, its rim, is told from one that needs a sheet of its own), a planar polygon's area, a
//! point dropped onto a plane, and a point's coordinates in a plane's frame and back.
//!
//! A wall is the material between two faces that face each other
//! ([`face_pair`](crate::surface::face_pair) for planes,
//! [`face_pair_cylinder`](crate::surface::face_pair_cylinder) for cylinders): a flat wall is the
//! slab behind its first face, as thick as the pair is; a drafted wall is the wedge behind both of
//! its faces (two planes tilted apart, [`drafted_planes`](crate::surface::face_pair::drafted_planes));
//! a round wall is the shell between the two radii about the shared axis. A point lies in it when
//! it is within `slack` of that slab, wedge or shell.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::{det, Vec2, PI};
use crate::prism::profile::Region2;
use crate::surface::face_pair::{unit_normal, OutwardPlane};

const HOLDS: &str = "surface::mid_sheet::wall_holds";
const AREA: &str = "surface::mid_sheet::polygon_area";
const FRAME: &str = "surface::mid_sheet::frame";

/// The most points one call takes.
pub const MAX_POINTS: usize = 1_000_000;

/// Nine copies of `regions` whose common part keeps every part of them wider than `width`: the
/// regions themselves, and eight copies each moved `width / 2` along one of eight directions 45°
/// apart (the first along `x`). Every point of the common part lies in the regions (the unmoved
/// copy), and a disc of them wider than `width` keeps its centre in all nine, so every part wider
/// than `width` keeps some area. A straight strip no wider than `width × cos 22.5°` (about
/// 0.92 × `width`), in any direction, keeps none: of the two opposite directions nearest its
/// normal, each within 22.5° of it, the copies stand at least that far apart across it. The
/// eight directions are a sample of the disc's, so a narrow part that bends or branches (a thin
/// ring, a web of strips) may keep some area too: the common part errs toward keeping, never
/// toward losing a part wider than `width`.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `width` that is not finite or not positive (a finite width
/// moves by less than the largest number). A copy past the representable range is the region
/// boolean's to refuse.
pub fn eroding_copies(regions: &[Region2], width: f64) -> Result<Vec<Vec<Region2>>> {
    const OP: &str = "surface::mid_sheet::eroding_copies";
    if !(width.is_finite() && width > 0.0) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "the width must be finite and positive",
        });
    }
    let step = width * 0.5;
    let mut copies = Vec::with_capacity(9);
    copies.push(regions.to_vec());
    for k in 0..8_u8 {
        let angle = f64::from(k) * PI / 4.0;
        let shift = Vec2::new(det::cos(angle) * step, det::sin(angle) * step);
        copies.push(regions.iter().map(|r| r.translated(shift)).collect());
    }
    Ok(copies)
}

/// A thin wall, as two faces that face each other bound it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Wall {
    /// A flat wall: the slab behind `face` (its outward normal points out of the wall),
    /// `thickness` deep.
    Flat {
        /// The wall's first face.
        face: OutwardPlane,
        /// The distance to the other face (positive).
        thickness: f64,
    },
    /// A drafted wall: the wedge behind both faces (each face's outward normal points out of the
    /// wall), two planes tilted apart.
    Drafted {
        /// The wall's first face.
        first: OutwardPlane,
        /// The wall's second face.
        second: OutwardPlane,
    },
    /// A round wall: the shell between two radii about one axis.
    Round {
        /// A point on the axis.
        axis_point: Point3,
        /// The axis direction (any nonzero length).
        axis: Vec3,
        /// The inner face's radius (positive).
        inner: f64,
        /// The outer face's radius (more than the inner).
        outer: f64,
    },
}

/// A plane frame: an origin and two unit axes at right angles in the plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The frame's origin.
    pub origin: Point3,
    /// The first axis (unit length).
    pub x: Vec3,
    /// The second axis (unit length, at right angles to `x`).
    pub y: Vec3,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// Whether every one of `points` lies in `wall`, within `slack`: no farther in front of the
/// first face or behind the second than `slack` (flat), no farther in front of either face than
/// `slack` (drafted), or no nearer the axis than the inner
/// radius less `slack` nor farther than the outer radius and `slack` (round). True for no points.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a wall, point or slack that is not finite, a negative slack, a
/// thickness or radius that is not positive, an outer radius no larger than the inner, a normal
/// or axis of zero length, or more than [`MAX_POINTS`] points.
pub fn wall_holds(wall: &Wall, points: &[Point3], slack: f64) -> Result<bool> {
    let bad = |reason| SolidError::InvalidInput {
        operation: HOLDS,
        reason,
    };
    if points.len() > MAX_POINTS {
        return Err(bad("too many points"));
    }
    if !slack.is_finite() || slack < 0.0 {
        return Err(bad("the slack must be a finite number, zero or more"));
    }
    if !points.iter().all(|p| finite(*p)) {
        return Err(bad("every point must be finite"));
    }
    match *wall {
        Wall::Flat { face, thickness } => {
            if !(finite(face.point) && finite(face.outward) && thickness.is_finite()) {
                return Err(bad("a flat wall's face and thickness must be finite"));
            }
            if thickness <= 0.0 {
                return Err(bad("a flat wall's thickness must be positive"));
            }
            let n = unit_normal(HOLDS, face.outward)?;
            // How deep behind the first face: 0 on it, the thickness on the other face.
            Ok(points.iter().all(|p| {
                let depth = face.point.distance_along(*p, n);
                depth >= -slack && depth <= thickness + slack
            }))
        }
        Wall::Drafted { first, second } => {
            if !(finite(first.point)
                && finite(first.outward)
                && finite(second.point)
                && finite(second.outward))
            {
                return Err(bad("a drafted wall's faces must be finite"));
            }
            let (na, nb) = (
                unit_normal(HOLDS, first.outward)?,
                unit_normal(HOLDS, second.outward)?,
            );
            // How far in front of each face: negative behind it, in the wall.
            Ok(points.iter().all(|p| {
                p.distance_along(first.point, na) <= slack
                    && p.distance_along(second.point, nb) <= slack
            }))
        }
        Wall::Round {
            axis_point,
            axis,
            inner,
            outer,
        } => {
            if !(finite(axis_point) && finite(axis) && inner.is_finite() && outer.is_finite()) {
                return Err(bad("a round wall's axis and radii must be finite"));
            }
            if inner <= 0.0 || outer <= inner {
                return Err(bad(
                    "a round wall's radii must be positive, the outer larger than the inner",
                ));
            }
            let u = axis.unitize()?;
            Ok(points.iter().all(|p| {
                let from = *p - axis_point;
                let radial = (from - (u * from.dot(u))).length();
                radial >= inner - slack && radial <= outer + slack
            }))
        }
    }
}

/// The area of the planar polygon through `corners` in order (the length of half the sum of
/// the cross products of consecutive corners; for a polygon that is not planar, the area of its
/// projection onto its best plane). Zero for fewer than three corners.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a corner that is not finite or more than [`MAX_POINTS`]
/// corners.
pub fn polygon_area(corners: &[Point3]) -> Result<f64> {
    if corners.len() > MAX_POINTS {
        return Err(SolidError::InvalidInput {
            operation: AREA,
            reason: "too many corners",
        });
    }
    if !corners.iter().all(|p| finite(*p)) {
        return Err(SolidError::InvalidInput {
            operation: AREA,
            reason: "every corner must be finite",
        });
    }
    // Measured from the first corner, so the products follow the polygon's size and not its
    // distance from the origin (the sum is the same in exact arithmetic: the terms in the
    // origin's cross product cancel round a closed polygon).
    let Some(&o) = corners.first() else {
        return Ok(0.0);
    };
    let next = corners.iter().cycle().skip(1);
    let sum = corners
        .iter()
        .zip(next)
        .fold(Vec3::new(0.0, 0.0, 0.0), |s, (a, b)| {
            s + (*a - o).cross(*b - o)
        });
    Ok(sum.length() * 0.5)
}

/// `point` dropped onto `plane` along its normal.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point or plane that is not finite, or a normal of zero
/// length.
pub fn onto_plane(plane: &OutwardPlane, point: Point3) -> Result<Point3> {
    if !(finite(point) && finite(plane.point) && finite(plane.outward)) {
        return Err(SolidError::InvalidInput {
            operation: FRAME,
            reason: "the point and the plane must be finite",
        });
    }
    let n = plane.outward.unitize()?;
    Ok(point - (n * point.distance_along(plane.point, n)))
}

fn check_frame(frame: &Frame) -> Result<()> {
    if finite(frame.origin) && finite(frame.x) && finite(frame.y) {
        Ok(())
    } else {
        Err(SolidError::InvalidInput {
            operation: FRAME,
            reason: "the frame must be finite",
        })
    }
}

/// `point`'s coordinates in `frame`: how far along each axis it stands from the origin (the
/// point dropped onto the frame's plane, read in its axes).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a point or frame that is not finite.
pub fn in_frame(frame: &Frame, point: Point3) -> Result<[f64; 2]> {
    check_frame(frame)?;
    if !finite(point) {
        return Err(SolidError::InvalidInput {
            operation: FRAME,
            reason: "the point must be finite",
        });
    }
    Ok([
        point.distance_along(frame.origin, frame.x),
        point.distance_along(frame.origin, frame.y),
    ])
}

/// The point at coordinates `uv` of `frame`.
///
/// # Errors
/// [`SolidError::InvalidInput`] for coordinates or a frame that are not finite.
pub fn from_frame(frame: &Frame, uv: [f64; 2]) -> Result<Point3> {
    check_frame(frame)?;
    let [u, v] = uv;
    if !(u.is_finite() && v.is_finite()) {
        return Err(SolidError::InvalidInput {
            operation: FRAME,
            reason: "the coordinates must be finite",
        });
    }
    Ok(frame.origin + (frame.x * u) + (frame.y * v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn a_wall_read_through_huge_normals_holds_what_it_did() {
        // A plate 2 thick, z = 0 to 2, and the 3 degree wedge behind z = 2 and z = 0, their
        // normals scaled so far up that their squared length overflows: a point outside each is
        // still outside, one inside still inside.
        let t = 3.0_f64.to_radians();
        let plate = |s: f64| Wall::Flat {
            face: OutwardPlane {
                point: v(0.0, 0.0, 2.0),
                outward: v(0.0, 0.0, s),
            },
            thickness: 2.0,
        };
        let wedge = |s: f64| Wall::Drafted {
            first: OutwardPlane {
                point: v(0.0, 0.0, 2.0),
                outward: v(-det::sin(t) * s, 0.0, det::cos(t) * s),
            },
            second: OutwardPlane {
                point: v(0.0, 0.0, 0.0),
                outward: v(0.0, 0.0, -s),
            },
        };
        for s in [1.0, 1e200] {
            assert!(
                wall_holds(&plate(s), &[v(5.0, 0.0, 1.0)], 0.0).unwrap(),
                "{s:e}"
            );
            assert!(
                !wall_holds(&plate(s), &[v(5.0, 0.0, 3.0)], 0.0).unwrap(),
                "{s:e}"
            );
            assert!(
                wall_holds(&wedge(s), &[v(5.0, 0.0, 1.0)], 0.0).unwrap(),
                "{s:e}"
            );
            assert!(
                !wall_holds(&wedge(s), &[v(5.0, 0.0, 5.0)], 0.0).unwrap(),
                "{s:e}"
            );
        }
        assert!(wall_holds(&plate(0.0), &[v(5.0, 0.0, 1.0)], 0.0).is_err());
    }

    #[test]
    fn eroding_copies_are_the_region_moved_eight_ways_and_refuse_a_bad_width() {
        use crate::prism::profile::{Loop2, Seg2};
        let c = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let segs = (0..4)
            .map(|k| Seg2::Line {
                a: c[k],
                b: c[(k + 1) % 4],
            })
            .collect();
        let square = Region2 {
            outer: Loop2 { segs },
            holes: Vec::new(),
        };
        let copies = eroding_copies(std::slice::from_ref(&square), 0.2).unwrap();
        assert_eq!(copies.len(), 9);
        // The square itself, then each corner moved 0.1 one way, the first along x.
        assert_eq!(copies[0], vec![square.clone()]);
        let step = 0.1;
        let first = copies[1][0].outer.segs[0].start();
        assert!(
            (first.x - step).abs() < 1e-12 && first.y.abs() < 1e-12,
            "{first:?}"
        );
        for c in copies.iter().skip(1) {
            let p = c[0].outer.segs[0].start();
            assert!(
                ((p.x * p.x + p.y * p.y).sqrt() - step).abs() < 1e-12,
                "{p:?}"
            );
        }
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                eroding_copies(std::slice::from_ref(&square), bad).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_plates_end_face_lies_in_its_wall_and_a_boss_does_not() {
        // A plate 2 thick: top face z = 2 facing up, so the wall is 0 <= z <= 2.
        let plate = Wall::Flat {
            face: OutwardPlane {
                point: v(7.0, -3.0, 2.0),
                outward: v(0.0, 0.0, 5.0),
            },
            thickness: 2.0,
        };
        // The end face x = 40: its corners at z = 0 and z = 2.
        let end = [
            v(40.0, 0.0, 0.0),
            v(40.0, 30.0, 0.0),
            v(40.0, 30.0, 2.0),
            v(40.0, 0.0, 2.0),
        ];
        assert!(wall_holds(&plate, &end, 0.0).unwrap());
        // A boss standing 14 above the top: its top corners are 14 out of the wall.
        let boss = [v(40.0, 25.0, 2.0), v(40.0, 25.0, 16.0)];
        assert!(!wall_holds(&plate, &boss, 1e-6).unwrap());
        // Just past the face by less than the slack is in; by more is out.
        assert!(wall_holds(&plate, &[v(0.0, 0.0, 2.0 + 1e-7)], 1e-6).unwrap());
        assert!(!wall_holds(&plate, &[v(0.0, 0.0, -2e-6)], 1e-6).unwrap());
        assert!(wall_holds(&plate, &[], 0.0).unwrap());
    }

    #[test]
    fn a_tubes_end_ring_lies_in_its_wall_and_its_axis_does_not() {
        // Radii 8 and 10 about the z axis through (1, 2, 0).
        let tube = Wall::Round {
            axis_point: v(1.0, 2.0, 0.0),
            axis: v(0.0, 0.0, -3.0),
            inner: 8.0,
            outer: 10.0,
        };
        // The end ring at z = 50: radius 8 and 10 on the x side, 9 at 45 degrees (9/sqrt 2 each way).
        let s = 9.0 * 0.5_f64.sqrt();
        let ring = [
            v(9.0, 2.0, 50.0),
            v(11.0, 2.0, 50.0),
            v(1.0 + s, 2.0 + s, 50.0),
        ];
        assert!(wall_holds(&tube, &ring, 0.0).unwrap());
        assert!(!wall_holds(&tube, &[v(1.0, 2.0, 50.0)], 1e-6).unwrap());
        assert!(!wall_holds(&tube, &[v(12.0, 2.0, 0.0)], 1e-6).unwrap());
    }

    #[test]
    fn nonsense_walls_and_points_are_refused() {
        let good = Wall::Flat {
            face: OutwardPlane {
                point: v(0.0, 0.0, 0.0),
                outward: v(0.0, 0.0, 1.0),
            },
            thickness: 1.0,
        };
        let p = [v(0.0, 0.0, 0.5)];
        assert!(wall_holds(&good, &p, f64::NAN).is_err());
        assert!(wall_holds(&good, &p, -1.0).is_err());
        assert!(wall_holds(&good, &[v(f64::INFINITY, 0.0, 0.0)], 0.0).is_err());
        for wall in [
            Wall::Flat {
                face: OutwardPlane {
                    point: v(0.0, 0.0, 0.0),
                    outward: v(0.0, 0.0, 0.0),
                },
                thickness: 1.0,
            },
            Wall::Flat {
                face: OutwardPlane {
                    point: v(0.0, 0.0, 0.0),
                    outward: v(0.0, 0.0, 1.0),
                },
                thickness: -1.0,
            },
            Wall::Round {
                axis_point: v(0.0, 0.0, 0.0),
                axis: v(0.0, 0.0, 1.0),
                inner: 5.0,
                outer: 5.0,
            },
            Wall::Round {
                axis_point: v(0.0, 0.0, 0.0),
                axis: v(0.0, 0.0, 1.0),
                inner: 0.0,
                outer: 5.0,
            },
            Wall::Round {
                axis_point: v(0.0, f64::NAN, 0.0),
                axis: v(0.0, 0.0, 1.0),
                inner: 1.0,
                outer: 5.0,
            },
        ] {
            assert!(wall_holds(&wall, &p, 0.0).is_err(), "{wall:?}");
        }
    }

    #[test]
    fn a_polygons_area_is_its_closed_form_in_any_plane() {
        // A 38 x 20 rectangle in the plane y = 1: 760.
        let rect = [
            v(2.0, 1.0, 0.0),
            v(40.0, 1.0, 0.0),
            v(40.0, 1.0, 20.0),
            v(2.0, 1.0, 20.0),
        ];
        assert!((polygon_area(&rect).unwrap() - 760.0).abs() < 1e-9);
        // An L of legs 40 and 30, 2 wide, in z = 5: 40 * 2 + 28 * 2 = 136, either winding.
        let l = [
            v(0.0, 0.0, 5.0),
            v(40.0, 0.0, 5.0),
            v(40.0, 2.0, 5.0),
            v(2.0, 2.0, 5.0),
            v(2.0, 30.0, 5.0),
            v(0.0, 30.0, 5.0),
        ];
        assert!((polygon_area(&l).unwrap() - 136.0).abs() < 1e-9);
        let back: Vec<Vec3> = l.iter().rev().copied().collect();
        assert!((polygon_area(&back).unwrap() - 136.0).abs() < 1e-9);
        // A triangle tilted 45 degrees: legs 2 along x and 2 sqrt 2 up the slope: area 2 sqrt 2.
        let tri = [v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(0.0, 2.0, 2.0)];
        assert!((polygon_area(&tri).unwrap() - 2.0 * 2.0_f64.sqrt()).abs() < 1e-12);
        assert_eq!(polygon_area(&rect[..2]).unwrap(), 0.0);
        assert_eq!(polygon_area(&[]).unwrap(), 0.0);
        // A unit square 2^27 from the origin has area 1, as it has at the origin.
        let far = det::powi(2.0_f64, 27);
        let square = |l: f64| {
            [
                v(l, l, 0.0),
                v(l + 1.0, l, 0.0),
                v(l + 1.0, l + 1.0, 0.0),
                v(l, l + 1.0, 0.0),
            ]
        };
        assert_eq!(polygon_area(&square(0.0)).unwrap(), 1.0);
        assert_eq!(polygon_area(&square(far)).unwrap(), 1.0);
        assert!(polygon_area(&[v(f64::NAN, 0.0, 0.0), rect[1], rect[2]]).is_err());
    }

    #[test]
    fn a_point_drops_onto_a_plane_and_reads_back_in_its_frame() {
        // The plane x + y = 2 (normal (1, 1, 0)/sqrt 2): (3, 3, 7) is 4/sqrt 2 in front of it and
        // drops to (1, 1, 7).
        let plane = OutwardPlane {
            point: v(2.0, 0.0, 0.0),
            outward: v(4.0, 4.0, 0.0),
        };
        let p = onto_plane(&plane, v(3.0, 3.0, 7.0)).unwrap();
        assert!((p - v(1.0, 1.0, 7.0)).length() < 1e-12, "{p:?}");
        assert!(onto_plane(&plane, v(f64::NAN, 0.0, 0.0)).is_err());
        // A frame at (1, 1, 1) with axes x and z: (4, 9, -2) reads (3, -3), and back to (4, 1, -2).
        let frame = Frame {
            origin: v(1.0, 1.0, 1.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        };
        let uv = in_frame(&frame, v(4.0, 9.0, -2.0)).unwrap();
        assert!(
            (uv[0] - 3.0).abs() < 1e-12 && (uv[1] + 3.0).abs() < 1e-12,
            "{uv:?}"
        );
        let back = from_frame(&frame, uv).unwrap();
        assert!((back - v(4.0, 1.0, -2.0)).length() < 1e-12, "{back:?}");
        assert!(from_frame(&frame, [f64::INFINITY, 0.0]).is_err());
        let broken = Frame {
            origin: v(f64::NAN, 0.0, 0.0),
            ..frame
        };
        assert!(in_frame(&broken, v(0.0, 0.0, 0.0)).is_err());
    }

    #[test]
    fn a_drafted_wall_holds_the_wedge_behind_both_faces() {
        // The bottom z = 0 facing down, the top through (0, 0, 2) tilted 5 degrees about y.
        let t = 5.0_f64.to_radians();
        let wall = Wall::Drafted {
            first: OutwardPlane {
                point: v(0.0, 0.0, 2.0),
                outward: v(-det::sin(t), 0.0, det::cos(t)),
            },
            second: OutwardPlane {
                point: v(0.0, 0.0, 0.0),
                outward: v(0.0, 0.0, -1.0),
            },
        };
        // Inside, on either face, and 10 along x where the top has risen 10 tan 5 degrees.
        let rise = 2.0 + 10.0 * det::tan(t);
        let inside = [
            v(0.0, 0.0, 1.0),
            v(0.0, 5.0, 0.0),
            v(10.0, 0.0, rise - 1e-9),
        ];
        assert!(wall_holds(&wall, &inside, 0.0).unwrap());
        // Above the top, below the bottom, and past the line the faces meet in.
        for p in [v(0.0, 0.0, 2.1), v(0.0, 0.0, -0.1), v(-30.0, 0.0, 0.0)] {
            assert!(!wall_holds(&wall, &[p], 0.0).unwrap(), "{p:?}");
        }
        // The slack reaches a little out of the wall.
        assert!(wall_holds(&wall, &[v(0.0, 0.0, -0.05)], 0.1).unwrap());
        let bad = Wall::Drafted {
            first: OutwardPlane {
                point: v(0.0, 0.0, 0.0),
                outward: v(0.0, 0.0, 0.0),
            },
            second: OutwardPlane {
                point: v(0.0, 0.0, 0.0),
                outward: v(0.0, 0.0, -1.0),
            },
        };
        assert!(wall_holds(&bad, &[v(0.0, 0.0, 0.0)], 0.0).is_err());
    }
}
