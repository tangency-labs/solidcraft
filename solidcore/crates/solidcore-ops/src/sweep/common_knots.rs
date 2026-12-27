//! A sheet loft's rows on common knots (tangency-labs/solidcraft#34057): each column of the
//! sections (curve `k` of every section) on one knot vector with no more knots than the
//! kernel's approximation tolerance needs ([`common_knots_within`]), so the skin's own exact
//! union of the sections' knots finds nothing left to add. Ops gathers the columns, converts and
//! falls back; the maths and the bound are the kernel's. Whatever is built on the rows so put
//! ([`with_common_knots`]) is built again on the rows as given when it fails for any reason but
//! the job's own stop ([`job_stopped`]), so nothing that built before is refused: the rows as
//! given are main's, and what is built on them is main's result.
//!
//! A column with an arc, a conic or another rational curve is put on common knots in homogeneous
//! space (tangency-labs/solidcraft#35142): the kernel's rows come out with the weights they need,
//! and each section's ends with the point and the weight they were given, so the joints between
//! columns stay joints in homogeneous space too.
//!
//! The common-knot rows are skinned at the parameters the rows as given would have
//! ([`params_as_given`]): the skin's own are averages over control points, which other knots
//! move, and with three sections or more the face between the sections would move with them.
//! A wall that runs through itself and is made again (tangency-labs/solidcraft#38194) leans by
//! how far the control points move, too: it is refused on the common-knot rows and made again on
//! the rows as given.
//!
//! A loft's end frames are read on the rows its sheet stands on: their attempt builds the sheet
//! too (`loft_sheet_end_frames`), so one that goes back to the rows as given takes its frames
//! along.
//!
//! A design saved before this keeps the exact union ([`UnitedKnots`], which the application
//! passes for a loft it marked), in every column or in the rational ones: what was made on its
//! net (an Edit Face's field) still finds it.
//!
//! The bound is the kernel's approximation tolerance ([`context_approx_tol_3d`]), half its zone
//! tolerance: every row lies within it of the face, since the skin interpolates the rows'
//! corresponding control points, so the face passes through each row it is given. Two faces made
//! from one section (two lofts that share it, or a loft and an extrusion of it) then have edges
//! within the zone tolerance of each other, which every kernel comparison takes as one.

use solidcore::geom::tol::{context_approx_tol_3d, SmallTopoType};
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::{CancelToken, Kernel};
use solidcore::nurbs::crv_basic::Curve as NurbCurve;
use solidcore::nurbs::crv_common_knots::{common_knots_within, points_and_weights};
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::sweep::skin_ends::chord_length_section_params;
use solidcore::SolidError;

use super::{flat_len, nurbs, Curve, Out, UnitedKnots, CURVE_MAX_POINTS, FLAT_MAX_LEN, MAX_CURVES};
use crate::Error;

const OP: &str = "solidcore_ops::sweep::common_knots";

/// `attempt` on `all`, the sections' curves (section by section, `columns` to a section), with
/// each column put on common knots ([`on_common_knots`]) but those `united` leaves on the exact
/// union; where that changed a column and the attempt fails for any reason but the job's own stop
/// ([`job_stopped`]), `attempt` again on `all` as given: the loft as it was built before, with
/// main's answer, a refusal included.
/// An attempt on changed columns is given the parameters the sections have as given
/// ([`params_as_given`], spaced as `homogeneous_spacing` says), so the loft between the sections
/// moves with its rows alone; one on `all` as given is given none.
/// Without a column changed, or with [`UnitedKnots::Every`], the one attempt on `all` as given.
/// The curves are copied only once a column of them changes.
///
/// # Errors
/// The attempt's on the curves as given, and the job's stops.
pub(super) fn with_common_knots<T>(
    k: &mut Kernel,
    all: &[Curve],
    columns: usize,
    united: UnitedKnots,
    homogeneous_spacing: bool,
    mut attempt: impl FnMut(&mut Kernel, &[Curve], Option<&[f64]>) -> solidcore::Result<Out<T>>,
) -> solidcore::Result<Out<T>> {
    if let Some(common) = on_common_knots(k, all, columns, united)? {
        let made = match params_as_given(k, all, columns, homogeneous_spacing) {
            Ok(Ok(params)) => attempt(k, &common, params.as_deref()),
            Ok(Err(e)) => Ok(Err(e)),
            Err(e) => Err(e),
        };
        match made {
            Ok(Ok(made)) => return Ok(Ok(made)),
            Ok(Err(e))
                if job_stopped(
                    k,
                    matches!(e, Error::Cancelled),
                    matches!(e, Error::OutOfFuel { .. }),
                ) =>
            {
                return Ok(Err(e))
            }
            Err(e)
                if job_stopped(
                    k,
                    matches!(e, SolidError::Cancelled { .. }),
                    e.is_out_of_fuel(),
                ) =>
            {
                return Err(e)
            }
            // (any other failure, unported work, trims unavailable, a certificate or a work
            // limit given up included: the rows as given, below)
            Ok(Err(_)) | Err(_) => {}
        }
    }
    attempt(k, all, None)
}

/// The parameters the skin through `all` as given spaces its sections at, for the skin through
/// the same sections on other knots ([`SkinStarts::section_params`](solidcore::sweep::skin_ends::SkinStarts)):
/// chord lengths are averaged over the sections' control points or over points placed by their
/// knots, so the common-knot rows' own would be others, and the skin between the sections would
/// move by far more than its rows did. `None` for two sections, at 0 and 1 on any knots.
///
/// # Errors
/// The parse's, inside; the kernel's, the job's stops included.
fn params_as_given(
    k: &Kernel,
    all: &[Curve],
    columns: usize,
    homogeneous_spacing: bool,
) -> solidcore::Result<Out<Option<Vec<f64>>>> {
    if all.len() <= columns.saturating_mul(2) {
        return Ok(Ok(None));
    }
    let made = match super::parse(k, all) {
        Ok(made) => made,
        Err(e) => return Ok(Err(e)),
    };
    chord_length_section_params(k, columns, &made.curves, homogeneous_spacing)
        .map(|params| Ok(Some(params)))
}

/// Whether an error, `cancelled` or `out_of_fuel`, is the job's own stop, which no retry may
/// answer: a cancellation, or fuel run out when the fuel spent is the call's own budget, the
/// tank on the kernel's token ([`Kernel::cancel`]: the session's for this call, joined with the
/// application's), shared by the reduction and both attempts. Fuel a routine gives itself (an
/// optional proof's allowance) running out leaves that tank with fuel, so the rows as given
/// are tried.
fn job_stopped(k: &Kernel, cancelled: bool, out_of_fuel: bool) -> bool {
    cancelled
        || (out_of_fuel
            && k.cancel
                .as_ref()
                .and_then(CancelToken::out_of_fuel)
                .is_some())
}

/// Whether the parse ([`super::parse`]) takes as many curves as `all` holds, and their reals:
/// at most `curves` curves and `reals` reals in all ([`MAX_CURVES`], [`FLAT_MAX_LEN`]).
fn within_parse_budget(all: &[Curve], curves: usize, reals: usize) -> bool {
    all.len() <= curves && all.iter().map(flat_len).fold(0usize, usize::saturating_add) <= reals
}

/// `all` (the sections' curves, section by section, `columns` to a section, lines already NURBS
/// lines) with each column of B-splines, rational or not, put on common knots where the kernel
/// finds knots every curve of the column lets go of within the approximation tolerance. A column
/// with a [`Curve::Arc`], one `united` leaves on the exact union, a column where nothing goes or
/// nothing is proved, and a column the kernel fails on keep their curves as given: the exact
/// union the skin makes of them, as before, and so does a column whose result has more points
/// than a curve may (its union did). A curve put on common knots keeps the end points and end
/// weights it was given, bit for bit. Rows the parse would
/// refuse for their size, and a curve it would refuse, are left to it. The job's own stop
/// (cancellation or its fuel, polled on the kernel's token before each column and all through
/// its reduction) is passed on ([`job_stopped`]). `None`, and nothing copied, where no column
/// changed.
///
/// # Errors
/// The job's stops.
fn on_common_knots(
    k: &Kernel,
    all: &[Curve],
    columns: usize,
    united: UnitedKnots,
) -> solidcore::Result<Option<Vec<Curve>>> {
    if united == UnitedKnots::Every {
        return Ok(None);
    }
    // (a list the parse refuses is left to it, before any work on it or copy of it)
    if columns == 0 || !within_parse_budget(all, MAX_CURVES, FLAT_MAX_LEN) {
        return Ok(None);
    }
    let mut common: Option<Vec<Curve>> = None;
    let tol = context_approx_tol_3d(k, None, SmallTopoType::NormalSize);
    for col in 0..columns {
        k.check_cancelled(OP)?;
        let column = || all.iter().skip(col).step_by(columns);
        if united == UnitedKnots::Rational && column().any(has_weights) {
            continue;
        }
        let Some(taken) = column().map(nurb_of).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let (given, scales): (Vec<NurbCurve>, Vec<f64>) = taken.into_iter().unzip();
        let made = match common_knots_within(&given, tol, k.cancel_token()) {
            Ok(Some(made))
                if made
                    .curves
                    .iter()
                    .all(|c| c.cpts().len() <= CURVE_MAX_POINTS) =>
            {
                made
            }
            Err(e)
                if job_stopped(
                    k,
                    matches!(e, SolidError::Cancelled { .. }),
                    e.is_out_of_fuel(),
                ) =>
            {
                return Err(e)
            }
            // (any other error of the column's reduction: the column as given)
            Ok(Some(_) | None) | Err(_) => continue,
        };
        let rows = common.get_or_insert_with(|| all.to_vec());
        let column = rows.iter_mut().skip(col).step_by(columns);
        for ((slot, c), &scale) in column.zip(&made.curves).zip(&scales) {
            let mut points = points_and_weights(c, scale);
            if let Curve::Nurbs { points: given, .. } = &*slot {
                // (the reduction leaves the ends; dividing by the weight here may round them)
                if let (Some(to), Some(from)) = (points.first_mut(), given.first()) {
                    *to = *from;
                }
                if let (Some(to), Some(from)) = (points.last_mut(), given.last()) {
                    *to = *from;
                }
            }
            *slot = Curve::Nurbs {
                degree: c.degree(),
                points,
                knots: c.knots().to_vec(),
            };
        }
    }
    Ok(common)
}

/// Whether `c` has a weight that is not 1 (an arc's are its own).
fn has_weights(c: &Curve) -> bool {
    match c {
        Curve::Line { .. } => false,
        Curve::Arc { .. } => true,
        Curve::Nurbs { points, .. } => points.iter().any(|p| p[3] != 1.0),
    }
}

/// The kernel's curve of a [`Curve::Nurbs`] the parse takes ([`nurbs`]: its degree, size,
/// numbers and knots) and the scale of its weights: a curve whose weights are all one number is
/// polynomial, as the skin takes it, and that number its scale; another curve is rational, its
/// scale 1. `None` for another curve.
fn nurb_of(c: &Curve) -> Option<(NurbCurve, f64)> {
    let Curve::Nurbs {
        degree,
        points,
        knots,
    } = c
    else {
        return None;
    };
    if nurbs(*degree, points, knots).is_err() {
        return None;
    }
    let scale = points.first()?[3];
    let polynomial = points.iter().all(|p| p[3] == scale);
    let pw = points
        .iter()
        .map(|&[x, y, z, w]| {
            if polynomial {
                CPoint::new(x, y, z, NOW)
            } else {
                CPoint::weighted(Vec3::new(x, y, z), w)
            }
        })
        .collect();
    let c = NurbCurve::new(pw, *degree, knots.clone()).ok()?;
    Some((c, if polynomial { scale } else { 1.0 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval_surface::ExactSurface;
    use solidcore::sweep::skin_ends::{SkinEnd, SkinStarts};
    use solidcore_record::Vec3;

    /// One cubic over `[0, 1]` (the Bézier of `bezier`) with each of `cuts` inserted once: the
    /// same polynomial, one point more for each cut.
    fn cut_cubic(bezier: [[f64; 3]; 4], cuts: &[f64]) -> Curve {
        let pw = bezier
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        let mut c = NurbCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        for &t in cuts {
            c = c.insert_knot(t, 1).unwrap();
        }
        Curve::Nurbs {
            degree: 3,
            points: c.cpts().iter().map(|p| [p.x, p.y, p.z, 1.0]).collect(),
            knots: c.knots().to_vec(),
        }
    }

    /// Two sections whose one column the kernel reduces: each one cubic, cut apart (the ops
    /// test `a_loft_sheet_between_sections_cut_apart_is_skinned_on_the_knots_they_need`).
    fn cut_apart() -> Vec<Curve> {
        vec![
            cut_cubic(
                [
                    [0.0, 0.0, 0.0],
                    [1.0, 2.0, 0.0],
                    [2.0, -2.0, 0.0],
                    [3.0, 0.0, 0.0],
                ],
                &[0.25, 0.5, 0.75],
            ),
            cut_cubic(
                [
                    [0.0, 0.0, 5.0],
                    [1.0, -1.0, 5.0],
                    [2.0, 3.0, 5.0],
                    [3.0, 1.0, 5.0],
                ],
                &[0.3, 0.6],
            ),
        ]
    }

    fn unported() -> SolidError {
        SolidError::Unported {
            upstream: "test",
            unit: "test",
        }
    }

    /// Only the job's own stop is passed on (bherbruck's review of #35144, rev-93): a
    /// cancellation, typed or the kernel's, and fuel out when the tank spent is the kernel's
    /// token's (one with a unit for each poll of the reduction, counted first: the attempt's poll
    /// finds it empty), each after one attempt. Every other failure of the attempt on the
    /// common-knot rows is tried again once on the rows as given, whose answer is the answer:
    /// a typed refusal, and the kernel's errors that its status-ignoring fallbacks may not
    /// swallow (unported work, a curve drop's work limit given up) but that here only lead back
    /// to main's rows, and fuel out with the kernel's token holding none (an allowance of the
    /// routine's own).
    #[test]
    fn only_the_jobs_own_stop_is_passed_on_and_any_other_failure_tried_again() {
        let rows = cut_apart();
        let drop_limit = SolidError::NotConverged {
            operation: solidcore::error::OP_DROP_SHORT_SPANS,
            iterations: 0,
        };
        let own_fuel = SolidError::OutOfFuel {
            operation: "t",
            spent: 2,
            limit: 1,
        };
        assert!(unported().is_unported_or_cancelled() && drop_limit.is_unported_or_cancelled());
        for e in [unported(), drop_limit, own_fuel] {
            let mut k = Kernel::default();
            let mut given = Vec::new();
            let r = with_common_knots(
                &mut k,
                &rows,
                1,
                UnitedKnots::No,
                false,
                |_, all, _| -> solidcore::Result<Out<usize>> {
                    given.push(all.to_vec());
                    if given.len() == 1 {
                        return Err(e.clone());
                    }
                    Ok(Ok(given.len()))
                },
            );
            assert!(matches!(r, Ok(Ok(2))), "{e:?}: {r:?}");
            // the common-knot rows first, then the rows as given
            assert_ne!(given[0], given[1], "{e:?}");
            assert_eq!(given[1], rows, "{e:?}");
        }
        let mut k = Kernel::default();
        let mut given = Vec::new();
        let r = with_common_knots(
            &mut k,
            &rows,
            1,
            UnitedKnots::No,
            false,
            |_, all, _| -> solidcore::Result<Out<()>> {
                given.push(all.to_vec());
                Ok(Err(Error::Argument))
            },
        );
        assert!(matches!(r, Ok(Err(Error::Argument))));
        assert_eq!((given.len(), &given[1]), (2, &rows));

        let mut calls = 0;
        let r = with_common_knots(
            &mut k,
            &rows,
            1,
            UnitedKnots::No,
            false,
            |_, _, _| -> solidcore::Result<Out<()>> {
                calls += 1;
                Err(SolidError::cancelled("t"))
            },
        );
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
        let r = with_common_knots(
            &mut k,
            &rows,
            1,
            UnitedKnots::No,
            false,
            |_, _, _| -> solidcore::Result<Out<()>> {
                calls += 1;
                Ok(Err(Error::Cancelled))
            },
        );
        assert!(matches!(r, Ok(Err(Error::Cancelled))), "{r:?}");
        assert_eq!(calls, 2, "one attempt each");

        let counting = CancelToken::after_polls(u64::MAX);
        k.cancel = Some(counting.clone());
        assert!(on_common_knots(&k, &rows, 1, UnitedKnots::No)
            .unwrap()
            .is_some());
        k.cancel = Some(CancelToken::with_fuel(counting.polls().unwrap()));
        let r = with_common_knots(
            &mut k,
            &rows,
            1,
            UnitedKnots::No,
            false,
            |k, _, _| -> solidcore::Result<Out<()>> {
                calls += 1;
                k.check_cancelled("t")?;
                Ok(Ok(()))
            },
        );
        assert!(matches!(r, Err(SolidError::OutOfFuel { .. })), "{r:?}");
        assert_eq!(calls, 3, "one attempt");
    }

    /// With [`UnitedKnots::Every`] (a loft a design saved before #34057) the one attempt is on the rows
    /// as given, the exact union main skins, and without it on the common-knot rows.
    #[test]
    fn a_loft_on_united_knots_is_skinned_on_its_rows_as_given() {
        let rows = cut_apart();
        let mut k = Kernel::default();
        let mut skinned_on = |united: UnitedKnots| {
            let mut given = Vec::new();
            let r = with_common_knots(
                &mut k,
                &rows,
                1,
                united,
                false,
                |_, all, _| -> solidcore::Result<Out<()>> {
                    given.push(all.to_vec());
                    Ok(Ok(()))
                },
            );
            assert!(matches!(r, Ok(Ok(()))));
            assert_eq!(given.len(), 1);
            given.concat()
        };
        assert_eq!(skinned_on(UnitedKnots::Every), rows);
        // (no curve here has a weight)
        for united in [UnitedKnots::No, UnitedKnots::Rational] {
            assert_ne!(skinned_on(united), rows, "the common-knot rows");
        }
    }

    /// The points, 21 across the sections by 9 along them, of the one-face sheet of degree 2
    /// across `rows`, a section each.
    fn sheet_points(rows: &[Curve], united: UnitedKnots) -> Vec<Vec3> {
        let sections: Vec<Vec<Curve>> = rows.iter().map(|r| vec![r.clone()]).collect();
        let (body, _) = super::super::skinned_sheet(
            &sections,
            2,
            [SkinEnd::Free; 2],
            SkinStarts::default(),
            united,
        )
        .unwrap();
        let (record, _) = body.to_record().unwrap();
        assert_eq!(record.faces.len(), 1);
        let face = &record.faces[0];
        let surface = ExactSurface::new(&face.surface).unwrap();
        let [[u0, u1], [v0, v1]] = face.domain;
        let mut out = Vec::new();
        for i in 0..=20 {
            for j in 0..=8 {
                let u = u0 + (u1 - u0) * f64::from(i) / 20.0;
                let v = v0 + (v1 - v0) * f64::from(j) / 8.0;
                out.push(surface.point([u, v]).unwrap());
            }
        }
        out
    }

    /// The largest distance between a point of `a` and the one at its place in `b`.
    #[allow(clippy::disallowed_methods)] // the test's own distance, not ops geometry
    fn apart(a: &[Vec3], b: &[Vec3]) -> f64 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .map(|(p, q)| {
                let [x, y, z] = [p.x - q.x, p.y - q.y, p.z - q.z];
                (x * x + y * y + z * z).sqrt()
            })
            .fold(0.0, f64::max)
    }

    /// Three sections, each one cubic with knots of its own cut in (sevenths, elevenths and
    /// thirteenths): the common knots are the union's first and last, 1/13 and 12/13, 6 points a
    /// row. In the powers of t the rows are (30t, 4t², 0), (30t, 12t², 20) and (90t, 20t³, 60), so
    /// the mean chord ratio that places the middle row is 0.28543 over the 32 points of the exact
    /// union and 0.28307 over the 6: the skin at its own parameters would lie up to 0.215 from the
    /// one before between the rows. At the parameters of the rows as given it lies within the
    /// rows' own movement (at most the approximation tolerance) times the most the quadratic
    /// across the rows makes of it, the largest sum of the absolute values of its three weights:
    /// 1.9 for a middle row at 0.285. The common rows given as sections of their own are skinned
    /// at the parameters of their 6 points: the 0.215 is seen.
    #[test]
    fn fewer_knots_leave_the_loft_between_three_sections_where_it_was() {
        let cut = |bezier: [[f64; 3]; 4], n: u32| {
            let cuts: Vec<f64> = (1..n).map(|i| f64::from(i) / f64::from(n)).collect();
            cut_cubic(bezier, &cuts)
        };
        let rows = [
            cut(
                [
                    [0.0, 0.0, 0.0],
                    [10.0, 0.0, 0.0],
                    [20.0, 4.0 / 3.0, 0.0],
                    [30.0, 4.0, 0.0],
                ],
                7,
            ),
            cut(
                [
                    [0.0, 0.0, 20.0],
                    [10.0, 0.0, 20.0],
                    [20.0, 4.0, 20.0],
                    [30.0, 12.0, 20.0],
                ],
                11,
            ),
            cut(
                [
                    [0.0, 0.0, 60.0],
                    [30.0, 0.0, 60.0],
                    [60.0, 0.0, 60.0],
                    [90.0, 20.0, 60.0],
                ],
                13,
            ),
        ];
        let k = Kernel::default();
        let common = on_common_knots(&k, &rows, 1, UnitedKnots::No)
            .unwrap()
            .unwrap();
        for row in &common {
            assert!(matches!(row, Curve::Nurbs { points, .. } if points.len() == 6));
        }
        let united = sheet_points(&rows, UnitedKnots::Every);
        let made = apart(&united, &sheet_points(&rows, UnitedKnots::No));
        let tol = context_approx_tol_3d(&k, None, SmallTopoType::NormalSize);
        assert!(made <= 1.9 * tol, "{made}");
        let own = apart(&united, &sheet_points(&common, UnitedKnots::Every));
        assert!((0.2..0.23).contains(&own), "{own}");
    }

    /// The same with two arcs, whose sections are placed by points at the averages of the knots and
    /// halfway between those: quarter circles of radius 20 at z = 0 and 30 at z = 60, and between
    /// them a cubic with thirteenths cut in, 20 up. The common knots are 1/13 and 12/13. The mean
    /// chord ratio is 0.328649 over the places of the union and 0.329318 over those of the common
    /// knots, which is up to 0.0465 between the sections. At the parameters of the rows as given
    /// it lies within the rows' movement times 1.7 (the three weights at 0.329) over 0.85, the
    /// least homogeneous weight between the rows, so within twice the tolerance.
    #[test]
    fn fewer_knots_leave_the_loft_between_two_arcs_and_a_curve_where_it_was() {
        let quarter = |r: f64, z: f64| {
            let w = std::f64::consts::FRAC_1_SQRT_2;
            Curve::Nurbs {
                degree: 2,
                points: vec![[r, 0.0, z, 1.0], [r, r, z, w], [0.0, r, z, 1.0]],
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            }
        };
        let cuts: Vec<f64> = (1..13).map(|i| f64::from(i) / 13.0).collect();
        let bezier = [
            [20.0, 0.0, 20.0],
            [18.0, 24.0, 20.0],
            [8.0, 10.0, 20.0],
            [0.0, 24.0, 20.0],
        ];
        let rows = [
            quarter(20.0, 0.0),
            cut_cubic(bezier, &cuts),
            quarter(30.0, 60.0),
        ];
        let k = Kernel::default();
        let common = on_common_knots(&k, &rows, 1, UnitedKnots::No)
            .unwrap()
            .unwrap();
        for row in &common {
            assert!(matches!(row, Curve::Nurbs { points, .. } if points.len() == 6));
        }
        let united = sheet_points(&rows, UnitedKnots::Every);
        let made = apart(&united, &sheet_points(&rows, UnitedKnots::No));
        let tol = context_approx_tol_3d(&k, None, SmallTopoType::NormalSize);
        assert!(made <= 2.0 * tol, "{made}");
        let own = apart(&united, &sheet_points(&common, UnitedKnots::Every));
        assert!((0.04..0.05).contains(&own), "{own}");
    }

    /// Two sections are at 0 and 1 on any knots: no parameters are worked out for them.
    #[test]
    fn two_sections_are_given_no_parameters() {
        let k = Kernel::default();
        assert!(matches!(
            params_as_given(&k, &cut_apart(), 1, false),
            Ok(Ok(None))
        ));
    }

    /// A cancelled kernel stops before the first column (`CodeRabbit` on #35144): the
    /// cancellation is the answer.
    #[test]
    fn a_cancelled_kernel_reduces_no_column() {
        let mut k = Kernel::default();
        let token = CancelToken::new();
        token.cancel();
        k.cancel = Some(token);
        let r = on_common_knots(&k, &cut_apart(), 1, UnitedKnots::No);
        assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{r:?}");
    }

    /// A stop inside the one column's reduction is the job's (`CodeRabbit` on #35144): cancelled
    /// at any of its polls past the one before the column, or out of fuel there, the reduction
    /// answers with the stop, and nothing is attempted on the rows as given.
    #[test]
    fn a_stop_inside_a_column_is_passed_on() {
        let rows = cut_apart();
        let mut k = Kernel::default();
        let counting = CancelToken::after_polls(u64::MAX);
        k.cancel = Some(counting.clone());
        assert!(on_common_knots(&k, &rows, 1, UnitedKnots::No)
            .unwrap()
            .is_some());
        let polls = counting.polls().unwrap();
        assert!(polls > 2, "{polls}");
        for n in 2..=polls {
            k.cancel = Some(CancelToken::after_polls(n));
            let r = on_common_knots(&k, &rows, 1, UnitedKnots::No);
            assert!(matches!(r, Err(SolidError::Cancelled { .. })), "{n}: {r:?}");
        }
        k.cancel = Some(CancelToken::with_fuel(2));
        let mut calls = 0;
        let r = with_common_knots(
            &mut k,
            &rows,
            1,
            UnitedKnots::No,
            false,
            |_, _, _| -> solidcore::Result<Out<()>> {
                calls += 1;
                Ok(Ok(()))
            },
        );
        assert!(matches!(r, Err(SolidError::OutOfFuel { .. })), "{r:?}");
        assert_eq!(calls, 0);
    }

    /// Rows past the parse's budget are left to it before any work (`CodeRabbit` on #35144): the
    /// budget counts curves and the parse's reals ([`flat_len`]: 6 for a line, 12 for an arc,
    /// five a point and one a knot for a NURBS curve). The cut-apart rows hold 2 curves and
    /// 7 × 5 + 11 + 6 × 5 + 10 = 86 reals.
    #[test]
    fn rows_past_the_parse_budget_are_left_to_it() {
        let rows = cut_apart();
        assert!(within_parse_budget(&rows, 2, 86));
        assert!(!within_parse_budget(&rows, 1, 86));
        assert!(!within_parse_budget(&rows, 2, 85));
        let line = Curve::Line {
            start: [0.0; 3],
            end: [1.0, 0.0, 0.0],
        };
        assert_eq!(flat_len(&line), 6);
    }

    /// A curve the parse refuses is no column's (`CodeRabbit` on #35144): a cubic of seven points
    /// on `0³, 0.125, 0.5, 1, 1.5, 2⁴` (three zeros) is not clamped, so it is left to the parse,
    /// which refuses it, and the reparameterisation never makes it a clamped curve.
    #[test]
    fn a_curve_the_parse_refuses_is_left_to_it() {
        let points = match &cut_apart()[0] {
            Curve::Nurbs { points, .. } => points.clone(),
            _ => Vec::new(),
        };
        let bad = Curve::Nurbs {
            degree: 3,
            points,
            knots: vec![0.0, 0.0, 0.0, 0.125, 0.5, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0],
        };
        assert!(nurb_of(&bad).is_none());
        assert!(nurb_of(&cut_apart()[0]).is_some());
        let k = Kernel::default();
        let mut rows = cut_apart();
        rows[0] = bad;
        assert_eq!(
            on_common_knots(&k, &rows, 1, UnitedKnots::No).unwrap(),
            None
        );
    }
}
