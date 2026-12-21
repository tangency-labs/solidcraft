//! A lofted sheet kept between two of the sections it runs through: each wall's surface cut back,
//! exactly, to the lines of its surface those two sections lie along. A loft skins its sections
//! as lines of one parameter of each wall's surface (a spline face, untrimmed), so the piece
//! between two of them is that surface's patch between the two parameter values, by knot
//! insertion (the kernel's `extract_patch`): the same surface point for point, never refitted.
//! Ops finds the two parameter values from points of the sections and checks them.

use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::geom::Rectangle;
use solidcore::nurbs::srf_tool::p1::extract_patch;
use solidcore_record::brep::{Brep, Shell};

use crate::eval_surface::ExactSurface;
use crate::session::run;
use crate::surface::{record, sheet_starting};
use crate::surface_cvs::{kernel_surface, untrimmed_face};
use crate::{Error, Result};

/// The fewest points of each section that must lie on a wall for its parameter line to be read.
const MIN_POINTS_ON_WALL: usize = 2;

/// How far a section's line may stray from one parameter value, as a fraction of the wall's
/// parameter range, and still be that parameter line.
const SAME_LINE: f64 = 1e-6;

/// The walls of the lofted sheet `sheet` cut back to the part between the two sections whose
/// points `sections` gives (points along each section, in the sheet's space). The result lists
/// one one-face sheet per face of `sheet`, in its face order, each on its face's side (the side
/// the shell uses it from); a wall the cut leaves whole is that wall again.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points in a section, or points that are not finite;
/// [`Error::Unsupported`] for a wall that is not one untrimmed spline face, a section that does
/// not lie on a wall along one line of its surface, two sections on the same line, or both
/// sections not along the same direction of a wall's surface; the kernel's refusals of the
/// patch otherwise.
// The tolerance scaled to accept a projection and the sections' gap as a share of the range
// are bookkeeping of the kernel's numbers, not geometry of the body.
#[allow(clippy::float_arithmetic)]
pub fn relimit_between_sections(sheet: &Brep, sections: [&[[f64; 3]]; 2]) -> Result<Vec<Brep>> {
    if sections
        .iter()
        .any(|s| s.len() < MIN_POINTS_ON_WALL || s.iter().flatten().any(|c| !c.is_finite()))
    {
        return Err(Error::Argument);
    }
    let forward = |face: usize| {
        sheet.shells.iter().find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|u| usize::try_from(u.face).is_ok_and(|i| i == face))
                .map(|u| u.forward),
            _ => None,
        })
    };
    let mut out = Vec::with_capacity(sheet.faces.len());
    for (i, face) in sheet.faces.iter().enumerate() {
        let ((u_knots, v_knots), net) = untrimmed_face(face)
            .map_err(|_| Error::Unsupported("a loft wall that is not one untrimmed spline face"))?;
        let eval = ExactSurface::new(&face.surface)
            .map_err(|_| Error::Unsupported("a loft wall whose surface cannot be evaluated"))?;
        let accept = sheet.tolerance.max(1e-7) * 10.0;
        let [a, b] = sections.map(|pts| section_line(&eval, face.domain, pts, accept));
        let (Some((dir_a, at_a)), Some((dir_b, at_b))) = (a, b) else {
            return Err(Error::Unsupported(
                "a section that does not lie on a loft wall along one line of its surface",
            ));
        };
        if dir_a != dir_b {
            return Err(Error::Unsupported(
                "two sections that run across a loft wall in different directions",
            ));
        }
        let [[u0, u1], [v0, v1]] = face.domain;
        let (lo, hi) = (at_a.min(at_b), at_a.max(at_b));
        let span = if dir_a == 0 { u1 - u0 } else { v1 - v0 };
        if hi - lo <= SAME_LINE * span {
            return Err(Error::Unsupported(
                "two sections on the same line of a loft wall",
            ));
        }
        let rect = if dir_a == 0 {
            Rectangle {
                ul: lo,
                ur: hi,
                vb: v0,
                vt: v1,
            }
        } else {
            Rectangle {
                ul: u0,
                ur: u1,
                vb: lo,
                vt: hi,
            }
        };
        let whole = kernel_surface(u_knots, v_knots, net)?;
        let made = record(run("loft_relimit::relimit_between_sections", |k| {
            let patch = extract_patch(&whole, rect)?;
            sheet_starting(k, BSplineSurface::from_gw_nurb(&patch), None)
        }))?;
        out.push(on_side(made, forward(i).unwrap_or(true)));
    }
    Ok(out)
}

/// The one face of `sheet` used from its natural side (`forward`) or the other.
fn on_side(mut sheet: Brep, forward: bool) -> Brep {
    for shell in &mut sheet.shells {
        if let Shell::Faces { faces, .. } = shell {
            for used in faces {
                used.forward = forward;
            }
        }
    }
    sheet
}

/// Which parameter (0: u, 1: v) the points `pts` of one section hold fixed on the surface
/// `eval` over `domain`, and its value: `None` when fewer than [`MIN_POINTS_ON_WALL`] of them lie
/// on the face (within `accept`), or those that do stray from one value of both parameters by
/// more than [`SAME_LINE`] of its range. The value is snapped to the domain's ends.
// Bookkeeping of the kernel's projected parameters against the face's box (a spread, a midpoint,
// a share of the range): no geometric quantity of the body is computed here.
#[allow(clippy::float_arithmetic)]
fn section_line(
    eval: &ExactSurface,
    domain: [[f64; 2]; 2],
    pts: &[[f64; 3]],
    accept: f64,
) -> Option<(usize, f64)> {
    let [[u0, u1], [v0, v1]] = domain;
    let ranges = [(u0, u1), (v0, v1)];
    let inside = |[u, v]: [f64; 2]| {
        [(u, u0, u1), (v, v0, v1)].iter().all(|&(x, lo, hi)| {
            let pad = SAME_LINE * (hi - lo);
            x >= lo - pad && x <= hi + pad
        })
    };
    let on: Vec<[f64; 2]> = pts
        .iter()
        .filter_map(|p| eval.project((*p).into(), None, accept))
        .filter(|uv| inside(*uv))
        .collect();
    if on.len() < MIN_POINTS_ON_WALL {
        return None;
    }
    let spread = |pick: fn(&[f64; 2]) -> f64| {
        on.iter()
            .map(pick)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                (a.min(x), b.max(x))
            })
    };
    let spreads = [spread(|uv| uv[0]), spread(|uv| uv[1])];
    let [(umin, umax), (vmin, vmax)] = spreads;
    let held = [((umin, umax), (vmin, vmax)), ((vmin, vmax), (umin, umax))];
    held.iter()
        .zip(ranges)
        .enumerate()
        .find_map(|(k, (&((min, max), (omin, omax)), (lo, hi)))| {
            let tol = SAME_LINE * (hi - lo);
            // The other parameter must move along the section, or the points are one point.
            (max - min <= tol && omax - omin > tol).then(|| {
                let at = 0.5 * (min + max);
                let snapped = if (at - lo).abs() <= tol {
                    lo
                } else if (at - hi).abs() <= tol {
                    hi
                } else {
                    at
                };
                (k, snapped)
            })
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::surface::ruled;
    use crate::surface_cvs::control_net;
    use solidcore_record::brep::Curve;

    /// A cubic from x = 0 to 9 at height `y`, bulging in z.
    fn cubic(y: f64) -> Curve {
        Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![[0.0, y, 0.0], [3.0, y, 2.0], [6.0, y, -1.0], [9.0, y, 0.0]],
        }
    }

    /// Points along the ruled sheet's line at height `y` (every point of it is the cubic's
    /// at that height, the sheet being ruled straight along y).
    fn across(y: f64) -> Vec<[f64; 3]> {
        (0..=8)
            .map(|k| {
                let t = f64::from(k) / 8.0;
                let s = 1.0 - t;
                // the cubic's Bernstein form at t
                let x = 3.0 * s * s * t * 3.0 + 3.0 * s * t * t * 6.0 + t * t * t * 9.0;
                let z = 6.0 * s * s * t - 3.0 * s * t * t;
                [x, y, z]
            })
            .collect()
    }

    /// The sheet ruled between the cubic at y = 0 and at y = 8, kept between its lines at y = 2
    /// and y = 6: the same cubic net, its rows now at exactly 2 and 6 (the ruled sheet is linear
    /// across, so the patch's two rows are its lines there, by knot insertion), on the side the
    /// shell used.
    #[test]
    fn a_ruled_sheet_kept_between_two_of_its_lines_is_its_patch_between_them() {
        let sheet = ruled(&cubic(0.0), &cubic(8.0), false).unwrap();
        let (low, high) = (across(2.0), across(6.0));
        let kept = relimit_between_sections(&sheet, [&high, &low]).unwrap();
        let [one] = kept.as_slice() else {
            panic!("one wall, one sheet")
        };
        let net = control_net(one).unwrap();
        let ys: Vec<f64> = net.points.iter().map(|p| p[1]).collect();
        let (min, max) = ys
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                (a.min(*y), b.max(*y))
            });
        assert!(
            (min - 2.0).abs() < 1e-9 && (max - 6.0).abs() < 1e-9,
            "rows at {min} and {max}"
        );
        let xs: Vec<[f64; 3]> = net
            .points
            .iter()
            .filter(|p| (p[1] - 2.0).abs() < 1e-9)
            .copied()
            .collect();
        let want = [
            [0.0, 2.0, 0.0],
            [3.0, 2.0, 2.0],
            [6.0, 2.0, -1.0],
            [9.0, 2.0, 0.0],
        ];
        assert_eq!(xs.len(), 4, "{xs:?}");
        for (got, want) in xs.iter().zip(want) {
            assert!(
                got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
                "{got:?} vs {want:?}"
            );
        }
    }

    /// Two sections on one line, or one off the sheet, are refused by name.
    #[test]
    fn sections_that_do_not_bound_a_part_are_refused() {
        let sheet = ruled(&cubic(0.0), &cubic(8.0), false).unwrap();
        let line = across(3.0);
        assert!(matches!(
            relimit_between_sections(&sheet, [&line, &line]),
            Err(Error::Unsupported(_))
        ));
        let off: Vec<[f64; 3]> = across(3.0)
            .iter()
            .map(|p| [p[0], p[1], p[2] + 5.0])
            .collect();
        assert!(matches!(
            relimit_between_sections(&sheet, [&line, &off]),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            relimit_between_sections(&sheet, [&line[..1], &off]),
            Err(Error::Argument)
        ));
    }
}
