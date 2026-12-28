//! A mid-sheet's plane geometry for an application ([`solidcore::surface::mid_sheet`]): whether
//! points lie inside a thin wall (a face no wider than the wall is its rim), a planar polygon's
//! area, a point dropped onto a plane, a point's coordinates in a plane frame and back, and what
//! is left of planar regions with their narrow parts worn away. Ops converts the arrays and
//! sequences the region booleans; the kernel computes.

use solidcore::surface::face_pair::OutwardPlane as KernelPlane;
use solidcore::surface::mid_sheet::{
    eroding_copies as kernel_eroding_copies, from_frame as kernel_from_frame,
    in_frame as kernel_in_frame, onto_plane as kernel_onto_plane,
    polygon_area as kernel_polygon_area, wall_holds as kernel_wall_holds, Frame as KernelFrame,
    Wall as KernelWall,
};
use solidcore::Vec3;

use solidcore_convert as convert;
use solidcore_record::Region2;

use crate::boolean::BooleanOp;
use crate::face_pair::OutwardPlane;
use crate::prism::planar_regions_boolean;
use crate::session::{run, Answer};
use crate::Result;

/// Plane coordinates are no refusal.
impl Answer for [f64; 2] {}

/// A thin wall, as two faces that face each other bound it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wall {
    /// The slab behind `face` (its outward normal points out of the wall), `thickness` deep.
    Flat {
        /// The wall's first face.
        face: OutwardPlane,
        /// The distance to the other face (positive).
        thickness: f64,
    },
    /// The wedge behind both faces of a drafted wall (each outward normal points out of it).
    Drafted {
        /// The wall's first face.
        first: OutwardPlane,
        /// The wall's second face.
        second: OutwardPlane,
    },
    /// The shell between two radii about one axis.
    Round {
        /// A point on the axis.
        axis_point: [f64; 3],
        /// The axis direction (any nonzero length).
        axis: [f64; 3],
        /// The inner face's radius.
        inner: f64,
        /// The outer face's radius.
        outer: f64,
    },
}

/// A plane frame: an origin and two unit axes at right angles in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// The frame's origin.
    pub origin: [f64; 3],
    /// The first axis (unit length).
    pub x: [f64; 3],
    /// The second axis (unit length, at right angles to `x`).
    pub y: [f64; 3],
}

fn vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn plane(p: &OutwardPlane) -> KernelPlane {
    KernelPlane {
        point: vec(p.point),
        outward: vec(p.outward),
    }
}

fn frame(f: &Frame) -> KernelFrame {
    KernelFrame {
        origin: vec(f.origin),
        x: vec(f.x),
        y: vec(f.y),
    }
}

/// Whether every one of `points` lies in `wall`, within `slack`. True for no points.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a wall, point or slack that is not finite,
/// a negative slack, a thickness or radius that is not positive, radii in the wrong order, a
/// normal or axis of zero length, or too many points.
pub fn wall_holds(wall: &Wall, points: &[[f64; 3]], slack: f64) -> Result<bool> {
    let wall = match *wall {
        Wall::Flat { face, thickness } => KernelWall::Flat {
            face: plane(&face),
            thickness,
        },
        Wall::Drafted { first, second } => KernelWall::Drafted {
            first: plane(&first),
            second: plane(&second),
        },
        Wall::Round {
            axis_point,
            axis,
            inner,
            outer,
        } => KernelWall::Round {
            axis_point: vec(axis_point),
            axis: vec(axis),
            inner,
            outer,
        },
    };
    let points: Vec<Vec3> = points.iter().copied().map(vec).collect();
    run("mid_sheet::wall_holds", |_| {
        kernel_wall_holds(&wall, &points, slack)
    })
}

/// What is left of `regions` with their narrow parts worn away: what nine copies of them share,
/// the regions themselves and eight moved half of `width` (mm) in directions 45° apart
/// ([`solidcore::surface::mid_sheet::eroding_copies`]), by exact region booleans at `tolerance`
/// ([`planar_regions_boolean`]). Never empty when a part is wider than `width`; empty when every
/// part is a straight strip no wider than about 0.92 × `width`. A narrow part that bends or
/// branches may leave some area: the answer errs toward keeping. Empty for no regions.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a `width` that is not finite or not positive;
/// as [`planar_regions_boolean`] for the regions and `tolerance`.
pub fn eroded(regions: &[Region2], width: f64, tolerance: f64) -> Result<Vec<Region2>> {
    if regions.is_empty() {
        return Ok(Vec::new());
    }
    let kernel: Vec<_> = regions.iter().map(convert::region2).collect();
    let copies = run("mid_sheet::eroded", |_| {
        Ok(Copies(
            kernel_eroding_copies(&kernel, width)?
                .iter()
                .map(|c| c.iter().map(convert::record_region2).collect())
                .collect(),
        ))
    })?
    .0;
    let mut common: Option<Vec<Region2>> = None;
    for copy in copies {
        let next = match common {
            None => copy,
            Some(c) => planar_regions_boolean(&c, &copy, BooleanOp::Intersect, tolerance)?,
        };
        if next.is_empty() {
            return Ok(next);
        }
        common = Some(next);
    }
    Ok(common.unwrap_or_default())
}

/// The moved copies, as the kernel gives them.
struct Copies(Vec<Vec<Region2>>);
impl Answer for Copies {}

/// The area of the planar polygon through `corners` in order; zero for fewer than three.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a corner that is not finite, or too many.
pub fn polygon_area(corners: &[[f64; 3]]) -> Result<f64> {
    let corners: Vec<Vec3> = corners.iter().copied().map(vec).collect();
    run("mid_sheet::polygon_area", |_| kernel_polygon_area(&corners))
}

/// `point` dropped onto `plane` along its normal.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a point or plane that is not finite, or a
/// normal of zero length.
pub fn onto_plane(on: &OutwardPlane, point: [f64; 3]) -> Result<[f64; 3]> {
    run("mid_sheet::onto_plane", |_| {
        Ok(array(kernel_onto_plane(&plane(on), vec(point))?))
    })
}

/// `point`'s coordinates in `f`.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of a point or frame that is not finite.
pub fn in_frame(f: &Frame, point: [f64; 3]) -> Result<[f64; 2]> {
    run("mid_sheet::in_frame", |_| {
        kernel_in_frame(&frame(f), vec(point))
    })
}

/// The point at coordinates `uv` of `f`.
///
/// # Errors
/// The kernel's refusal ([`crate::Error::Status`]) of coordinates or a frame that are not finite.
pub fn from_frame(f: &Frame, uv: [f64; 2]) -> Result<[f64; 3]> {
    run("mid_sheet::from_frame", |_| {
        Ok(array(kernel_from_frame(&frame(f), uv)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
        let p = |x: f64, y: f64| solidcore_record::Vec2::new(x, y);
        Region2 {
            outer: solidcore_record::Loop2::polygon(&[p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]),
            holes: Vec::new(),
        }
    }

    /// The box round regions' line ends: (x0, y0, x1, y1).
    fn extent(regions: &[Region2]) -> [f64; 4] {
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for r in regions {
            for seg in std::iter::once(&r.outer)
                .chain(&r.holes)
                .flat_map(|l| &l.segs)
            {
                if let solidcore_record::Seg2::Line { a, .. } = seg {
                    b = [b[0].min(a.x), b[1].min(a.y), b[2].max(a.x), b[3].max(a.y)];
                }
            }
        }
        b
    }

    #[test]
    fn a_strip_wears_away_and_a_square_beside_or_joined_to_it_does_not() {
        let (w, tol) = (0.087, 1e-6);
        // Each moved copy moves half the width, 0.0435.
        let step = 0.0435;
        let near =
            |b: [f64; 4], want: [f64; 4]| b.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-5);
        // A strip 100 x 0.01: narrower than 0.087 everywhere, nothing is left.
        let strip = rect(50.0, 9.99, 150.0, 10.0);
        assert!(eroded(std::slice::from_ref(&strip), w, tol)
            .unwrap()
            .is_empty());
        // A strip 0.08 wide, under 0.92 x 0.087 = 0.0804: nothing either.
        assert!(eroded(&[rect(0.0, 0.0, 100.0, 0.08)], w, tol)
            .unwrap()
            .is_empty());
        // A square only a little wider than the width, 1.04 x 0.087: some of it is left.
        let side = 1.04 * w;
        assert!(!eroded(&[rect(0.0, 0.0, side, side)], w, tol)
            .unwrap()
            .is_empty());
        // A 1 x 1 square: the square less the move all round.
        let square = rect(0.0, 0.0, 1.0, 1.0);
        let inner = [step, step, 1.0 - step, 1.0 - step];
        let left = eroded(std::slice::from_ref(&square), w, tol).unwrap();
        assert!(left.len() == 1 && near(extent(&left), inner), "{left:?}");
        // The square apart from the strip, and joined to it (one region): the square still
        // shows, and the strip adds nothing.
        let apart = eroded(&[square.clone(), strip.clone()], w, tol).unwrap();
        assert!(apart.len() == 1 && near(extent(&apart), inner), "{apart:?}");
        let one = planar_regions_boolean(
            &[square],
            &[rect(1.0, 0.5, 100.0, 0.51)],
            BooleanOp::Union,
            tol,
        )
        .unwrap();
        assert_eq!(one.len(), 1, "{one:?}");
        let kept = eroded(&one, w, tol).unwrap();
        // Where the strip meets it, a stub as long as the moves leave (under 0.02) stays on.
        let b = extent(&kept);
        assert!(
            kept.len() == 1 && near([b[0], b[1], inner[2], b[3]], inner) && b[2] < inner[2] + 0.02,
            "{kept:?}"
        );
        // No regions: nothing; a bad width is refused.
        assert!(eroded(&[], w, tol).unwrap().is_empty());
        assert!(eroded(std::slice::from_ref(&strip), f64::NAN, tol).is_err());
        assert!(eroded(std::slice::from_ref(&strip), 0.0, tol).is_err());
    }

    #[test]
    fn a_thin_ring_whose_copies_all_cover_its_hole_leaves_nothing() {
        // A ring 0.02 wide between two regular octagons, corners at radius 0.49 and 0.51 in the
        // eight directions the copies move in (sin 45 = cos 45 = 1 / sqrt 2, a constant: ops
        // computes no geometry), worn by a width of 1: each copy moves 0.5, so every moved copy
        // covers the ring's centre, which is no part of the ring. Nothing is left.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let octagon = |r: f64, clockwise: bool| {
            let p = |x: f64, y: f64| solidcore_record::Vec2::new(x * r, y * r);
            let mut pts = vec![
                p(1.0, 0.0),
                p(c, c),
                p(0.0, 1.0),
                p(-c, c),
                p(-1.0, 0.0),
                p(-c, -c),
                p(0.0, -1.0),
                p(c, -c),
            ];
            if clockwise {
                pts.reverse();
            }
            solidcore_record::Loop2::polygon(&pts)
        };
        let ring = Region2 {
            outer: octagon(0.51, false),
            holes: vec![octagon(0.49, true)],
        };
        assert!(eroded(&[ring], 1.0, 1e-6).unwrap().is_empty());
    }

    #[test]
    fn a_plates_end_face_is_in_its_wall_through_ops() {
        // Top face z = 2 facing up, 2 thick: the end face's corners at z 0 and 2 are in.
        let wall = Wall::Flat {
            face: OutwardPlane {
                point: [0.0, 0.0, 2.0],
                outward: [0.0, 0.0, 1.0],
            },
            thickness: 2.0,
        };
        assert!(wall_holds(&wall, &[[40.0, 0.0, 0.0], [40.0, 30.0, 2.0]], 0.0).unwrap());
        assert!(!wall_holds(&wall, &[[40.0, 0.0, 3.0]], 1e-6).unwrap());
        assert!(wall_holds(&wall, &[[0.0, 0.0, 1.0]], f64::NAN).is_err());
        // A bore's rim between radii 8 and 10 about z.
        let tube = Wall::Round {
            axis_point: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            inner: 8.0,
            outer: 10.0,
        };
        assert!(wall_holds(&tube, &[[9.0, 0.0, 4.0], [0.0, -10.0, 0.0]], 0.0).unwrap());
    }

    #[test]
    fn area_projection_and_frames_through_ops() {
        // A 38 x 20 rectangle in y = 1: 760.
        let rect = [
            [2.0, 1.0, 0.0],
            [40.0, 1.0, 0.0],
            [40.0, 1.0, 20.0],
            [2.0, 1.0, 20.0],
        ];
        assert!((polygon_area(&rect).unwrap() - 760.0).abs() < 1e-9);
        // (5, 7, 9) dropped onto z = 1 is (5, 7, 1).
        let floor = OutwardPlane {
            point: [0.0, 0.0, 1.0],
            outward: [0.0, 0.0, -2.0],
        };
        assert_eq!(
            onto_plane(&floor, [5.0, 7.0, 9.0]).unwrap(),
            [5.0, 7.0, 1.0]
        );
        // A frame at (0, 0, 1) with axes y and -x: (5, 7, 1) reads (7, -5) and back.
        let f = Frame {
            origin: [0.0, 0.0, 1.0],
            x: [0.0, 1.0, 0.0],
            y: [-1.0, 0.0, 0.0],
        };
        assert_eq!(in_frame(&f, [5.0, 7.0, 1.0]).unwrap(), [7.0, -5.0]);
        assert_eq!(from_frame(&f, [7.0, -5.0]).unwrap(), [5.0, 7.0, 1.0]);
        assert!(polygon_area(&[[f64::NAN, 0.0, 0.0]]).is_err());
    }
}
