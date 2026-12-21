//! A lofted sheet kept between two of the sections it runs through: each wall's surface cut back,
//! exactly, to the lines of its surface those two sections lie along. A loft skins its sections
//! as lines of one parameter of each wall's surface (a spline face, untrimmed), so the piece
//! between two of them is that surface's patch between the two parameter values, by knot
//! insertion (the kernel's `extract_patch`): the same surface point for point, never refitted.
//! Ops finds the two parameter values from points of the sections and checks them.

use solidcore::geom::tol::ZONE_TOL_3D;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::geom::Rectangle;
use solidcore::nurbs::srf_tool::p1::extract_patch;
use solidcore_record::brep::{Brep, Shell};

use crate::eval_surface::ExactSurface;
use crate::measure::point_distance;
use crate::session::run;
use crate::surface::{record, sheet_starting};
use crate::surface_cvs::{kernel_surface, untrimmed_face};
use crate::{Error, Result};

/// The fewest points of each section that must lie on a wall for its parameter line to be read.
const MIN_POINTS_ON_WALL: usize = 2;

/// The steps along each piece of a section it is first read by.
const FIRST_STEPS: usize = 8;

/// A section is read by steps half as long while a wall holds too few of its points, up to this
/// many steps along a piece, and points of one section.
const MAX_SECTION_POINTS: usize = 1 << 16;

/// How far a section's line may stray from one parameter value, as a fraction of the wall's
/// parameter range, and still be that parameter line.
const SAME_LINE: f64 = 1e-6;

/// Points along the two sections, each piece of them by the number of steps asked for, in the
/// sheet's space.
pub type SectionPoints = [Vec<[f64; 3]>; 2];

/// The walls of the lofted sheet `sheet` cut back to the part between two of its sections.
/// `sample(n)` gives points along the two sections by `n` steps along each of their pieces: a
/// loft may cut one piece into many walls (it halves the pieces of a section with fewer than
/// another), so a section is read by finer steps until each wall holds enough of its points.
/// The result lists one one-face sheet per face of `sheet`, in its face order, each on its
/// face's side (the side the shell uses it from); a wall the cut leaves whole is that wall again.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points in a section, or points that are not finite;
/// [`Error::Unsupported`] for a wall that is not one untrimmed spline face, a section that does
/// not lie on a wall along one line of its surface, two sections on the same line, or both
/// sections not along the same direction of a wall's surface; the kernel's refusals of the
/// patch otherwise.
pub fn relimit_between_sections(
    sheet: &Brep,
    sample: &dyn Fn(usize) -> SectionPoints,
) -> Result<Vec<Brep>> {
    let forward = |face: usize| {
        sheet.shells.iter().find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|u| usize::try_from(u.face).is_ok_and(|i| i == face))
                .map(|u| u.forward),
            _ => None,
        })
    };
    let mut out = Vec::new();
    for (i, (face, lines)) in sheet
        .faces
        .iter()
        .zip(wall_lines(sheet, sample)?)
        .enumerate()
    {
        let [a, b] = lines;
        if a.held != b.held {
            return Err(Error::Unsupported(
                "two sections that run across a loft wall in different directions",
            ));
        }
        let (lo, hi) = (a.at.min(b.at), a.at.max(b.at));
        let [[u0, u1], [v0, v1]] = face.domain;
        let rect = if a.held == 0 {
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
        let ((u_knots, v_knots), net) =
            untrimmed_face(face).map_err(|_| Error::Unsupported(NOT_A_WALL))?;
        let whole = kernel_surface(u_knots, v_knots, net)?;
        let made = record(run("loft_relimit::relimit_between_sections", |k| {
            let patch = extract_patch(&whole, rect)?;
            sheet_starting(k, BSplineSurface::from_gw_nurb(&patch), None)
        }))?;
        out.push(on_side(made, forward(i).unwrap_or(true)));
    }
    Ok(out)
}

/// The refusal of a face that is no loft wall.
const NOT_A_WALL: &str = "a loft wall that is not one untrimmed spline face";

/// The refusal of a section that is no line of a wall.
const NOT_ALONG: &str = "a section that does not lie on a loft wall along one line of its surface";

/// The parameter line a section lies along on a wall.
#[derive(Clone, Copy)]
struct Line {
    /// The parameter it holds fixed (0: u, 1: v).
    held: usize,
    /// That parameter's value.
    at: f64,
}

/// The lines of the two sections on each wall of `sheet`, in its face order, read by finer and
/// finer steps of `sample` while a wall holds too few points of one.
// How near a point must be to be on a wall is the sheet's tolerance scaled, not geometry.
#[allow(clippy::float_arithmetic)]
fn wall_lines(sheet: &Brep, sample: &dyn Fn(usize) -> SectionPoints) -> Result<Vec<[Line; 2]>> {
    let mut walls = Vec::new();
    for face in &sheet.faces {
        let (_, net) = untrimmed_face(face).map_err(|_| Error::Unsupported(NOT_A_WALL))?;
        let eval = ExactSurface::new(&face.surface)
            .map_err(|_| Error::Unsupported("a loft wall whose surface cannot be evaluated"))?;
        walls.push((eval, face.domain, net.hull_box()));
    }
    let accept = sheet.tolerance.max(1e-7) * 10.0;
    let mut found: Vec<Option<[Line; 2]>> = vec![None; walls.len()];
    let mut steps = FIRST_STEPS;
    loop {
        let sections = sample(steps);
        if sections
            .iter()
            .any(|s| s.len() < MIN_POINTS_ON_WALL || s.iter().flatten().any(|c| !c.is_finite()))
        {
            return Err(Error::Argument);
        }
        for (slot, (eval, domain, hull)) in found.iter_mut().zip(&walls) {
            if slot.is_some() {
                continue;
            }
            let a = section_line(eval, *domain, *hull, &sections[0], accept)?;
            let b = section_line(eval, *domain, *hull, &sections[1], accept)?;
            if let (Some((a, on_a)), Some((b, _))) = (a, b) {
                if a.held == b.held && lies_along(eval, &on_a, a.held, b.at) {
                    return Err(Error::Unsupported(
                        "two sections on the same line of a loft wall",
                    ));
                }
                *slot = Some([a, b]);
            }
        }
        if let Some(all) = found.iter().copied().collect::<Option<Vec<_>>>() {
            return Ok(all);
        }
        let finer = steps.saturating_mul(2);
        if finer > MAX_SECTION_POINTS
            || sections
                .iter()
                .any(|s| s.len().saturating_mul(2) > MAX_SECTION_POINTS)
        {
            return Err(Error::Unsupported(NOT_ALONG));
        }
        steps = finer;
    }
}

/// A section's point on a wall, with its parameters there.
type OnWall = ([f64; 2], [f64; 3]);

/// Whether the section's points `on` lie on the surface's line that holds the parameter `held`
/// at `at`, within the kernel's zone tolerance: a length, whatever the wall's size.
fn lies_along(eval: &ExactSurface, on: &[OnWall], held: usize, at: f64) -> bool {
    on.iter().all(|&(uv, p)| {
        let uv = if held == 0 { [at, uv[1]] } else { [uv[0], at] };
        eval.point(uv)
            .and_then(|q| point_distance(q.into(), p).ok())
            .is_some_and(|d| d.value <= ZONE_TOL_3D)
    })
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

/// The line of the surface `eval` over `domain` the points `pts` of one section lie along, with
/// the points on the face: `None` when fewer than [`MIN_POINTS_ON_WALL`] places of them lie on
/// the face (within `accept`; only those in the net's box `hull` are looked for). A line that is
/// an end of the domain within the kernel's zone tolerance is that end.
///
/// # Errors
/// [`Error::Unsupported`] for points on the face that stray from one value of both parameters by
/// more than [`SAME_LINE`] of its range.
// Bookkeeping of the kernel's projected parameters against the face's box (a spread, a midpoint,
// a share of the range): no geometric quantity of the body is computed here.
#[allow(clippy::float_arithmetic)]
fn section_line(
    eval: &ExactSurface,
    domain: [[f64; 2]; 2],
    hull: Option<[[f64; 3]; 2]>,
    pts: &[[f64; 3]],
    accept: f64,
) -> Result<Option<(Line, Vec<OnWall>)>> {
    let inside = |uv: [f64; 2]| {
        uv.iter().zip(domain).all(|(&x, [lo, hi])| {
            let pad = SAME_LINE * (hi - lo);
            x >= lo - pad && x <= hi + pad
        })
    };
    let near = |p: &[f64; 3]| {
        hull.is_none_or(|[min, max]| {
            p.iter()
                .zip(min.iter().zip(max))
                .all(|(x, (lo, hi))| *x >= lo - accept && *x <= hi + accept)
        })
    };
    let on: Vec<OnWall> = pts
        .iter()
        .filter(|p| near(p))
        .filter_map(|p| Some((eval.project((*p).into(), None, accept)?, *p)))
        .filter(|(uv, _)| inside(*uv))
        .collect();
    if on.len() < MIN_POINTS_ON_WALL {
        return Ok(None);
    }
    let spread = |pick: fn(&[f64; 2]) -> f64| {
        on.iter()
            .map(|(uv, _)| pick(uv))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                (a.min(x), b.max(x))
            })
    };
    let (u, v) = (spread(|uv| uv[0]), spread(|uv| uv[1]));
    let [u_range, v_range] = domain;
    let moves = |(min, max): (f64, f64), [lo, hi]: [f64; 2]| max - min > SAME_LINE * (hi - lo);
    let (held, (min, max), [lo, hi]) = match (moves(u, u_range), moves(v, v_range)) {
        (false, true) => (0, u, u_range),
        (true, false) => (1, v, v_range),
        // one point, met more than once
        (false, false) => return Ok(None),
        // more points of it stray no less
        (true, true) => return Err(Error::Unsupported(NOT_ALONG)),
    };
    let end = [lo, hi]
        .into_iter()
        .find(|&end| lies_along(eval, &on, held, end));
    let at = end.unwrap_or_else(|| (0.5 * (min + max)).clamp(lo, hi));
    Ok(Some((Line { held, at }, on)))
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
        across_by(8, y)
    }

    /// [`across`] by `n` steps.
    fn across_by(n: usize, y: f64) -> Vec<[f64; 3]> {
        let n = u32::try_from(n).unwrap();
        (0..=n)
            .map(|k| {
                let t = f64::from(k) / f64::from(n);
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
        let kept =
            relimit_between_sections(&sheet, &|n| [across_by(n, 6.0), across_by(n, 2.0)]).unwrap();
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
            relimit_between_sections(&sheet, &|_| [line.clone(), line.clone()]),
            Err(Error::Unsupported(_))
        ));
        let off: Vec<[f64; 3]> = across(3.0)
            .iter()
            .map(|p| [p[0], p[1], p[2] + 5.0])
            .collect();
        assert!(matches!(
            relimit_between_sections(&sheet, &|_| [line.clone(), off.clone()]),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            relimit_between_sections(&sheet, &|_| [line[..1].to_vec(), off.clone()]),
            Err(Error::Argument)
        ));
    }

    /// Lines a hundredth of a millimetre from an end of a sheet 80 m long, and a hundredth apart:
    /// under a millionth of its range, but a thousand times the kernel's zone tolerance, so each
    /// is cut where it is and not at the end, nor taken for one line.
    #[test]
    fn lines_close_together_on_a_long_sheet_are_cut_where_they_are() {
        let sheet = ruled(&cubic(0.0), &cubic(80_000.0), false).unwrap();
        for (from, to) in [(0.01, 40_000.0), (0.01, 0.02)] {
            let kept =
                relimit_between_sections(&sheet, &|n| [across_by(n, from), across_by(n, to)])
                    .unwrap();
            let net = control_net(&kept[0]).unwrap();
            let ys = net.points.iter().map(|p| p[1]);
            let (min, max) = ys.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| {
                (a.min(y), b.max(y))
            });
            assert!(
                (min - from).abs() < 1e-6 && (max - to).abs() < 1e-6,
                "rows at {min} and {max}, not {from} and {to}"
            );
        }
    }

    /// Points on only a hundredth of the sheet at the first steps: the sections are read by
    /// finer steps until the sheet holds enough of them.
    #[test]
    fn a_section_with_few_points_on_a_wall_is_read_by_finer_steps() {
        let sheet = ruled(&cubic(0.0), &cubic(8.0), false).unwrap();
        // The section runs on far past this sheet, which holds a hundredth of its steps.
        let long = |n: usize, y: f64| -> Vec<[f64; 3]> {
            (0..=n)
                .map(|k| match k * 800 / n {
                    0 => [0.0, y, 0.0],
                    j if j <= 8 => across(y)[j],
                    j => [9.0 + f64::from(u32::try_from(j).unwrap()), y, 0.0],
                })
                .collect()
        };
        assert_eq!(long(8, 2.0).iter().filter(|p| p[0] <= 9.0).count(), 1);
        let kept = relimit_between_sections(&sheet, &|n| [long(n, 2.0), long(n, 6.0)]).unwrap();
        assert_eq!(kept.len(), 1);
    }
}
