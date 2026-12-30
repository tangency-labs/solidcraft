//! A B-spline given as data (degrees, full knot vectors, control points, optional weights) as the
//! record's spline: the checks a net must pass, the homogeneous products `[x·w, y·w, z·w, w]` (one
//! rounding each), and unclamped knot vectors clamped by knot insertion
//! ([`crate::knot_cut::segment_data`]): no refit, the same surface up to the rounding of the
//! insertion's affine combinations.
//!
//! Moved from `solidcore-step`'s `assembly` (`spline_curve`, `spline_surface` and their helpers)
//! unchanged, so STEP import and a net given to the kernel (`solidcore_ops::net_sheet::sheet_from_net`)
//! make one record from one net by one implementation. The refusals are typed ([`NetFault`]); their
//! text is the words STEP import gave, so its messages are unchanged too.
//!
//! [`split_knots`] holds the check a net given to make one face meets that a file is not held to:
//! no interior knot that splits the surface in two.

use cad_values::brep::{Surface, MAX_SPLINE_CONTROLS, MAX_SPLINE_DEGREE};

use crate::knot_cut::{segment_data, SegmentError};

/// Why clamping a spline's unclamped knot vector failed ([`clamped`]).
#[derive(Clone, Debug, PartialEq)]
pub enum ClampFault {
    /// The knot insertion refused (its own reason).
    Segment(SegmentError),
    /// The clamped spline would have more control points than the record takes.
    TooManyPoints(usize),
}

impl std::fmt::Display for ClampFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Segment(e) => write!(f, "{e}"),
            Self::TooManyPoints(n) => {
                write!(f, "not supported yet: a B-spline with {n} control points")
            }
        }
    }
}

/// Why a net is not a record spline. The text of each is STEP import's message for it.
#[derive(Clone, Debug, PartialEq)]
pub enum NetFault {
    /// A degree outside `1..=MAX_SPLINE_DEGREE`.
    Degree(usize),
    /// A control-point count along one direction outside `2..=MAX_SPLINE_CONTROLS`.
    Count(usize),
    /// A knot vector whose length is not the count plus the degree plus one.
    KnotCount {
        /// The knots given.
        knots: usize,
        /// The control points along that direction.
        count: usize,
        /// The degree along that direction.
        degree: usize,
    },
    /// A knot that is not a finite number, or knots that decrease.
    Knots,
    /// `knots[degree] >= knots[count]`: no parameter range.
    EmptyDomain,
    /// A control point coordinate that is not a finite number.
    Point,
    /// A weight that is not a finite number above zero.
    Weight,
    /// Rows of control points of unequal length.
    Ragged,
    /// Weights not laid out as the control points (`surface`: a surface's, else a curve's).
    WeightLayout {
        /// Whether the net is a surface's.
        surface: bool,
    },
    /// A weighted control point `x·w` (or one clamping makes) that is not a finite number.
    NotFinite,
    /// Clamping an unclamped knot vector failed (`surface`: a surface's, else a curve's).
    Clamp {
        /// Whether the net is a surface's.
        surface: bool,
        /// Why.
        why: ClampFault,
    },
    /// A record spline whose knot vector is not clamped at its domain's ends (`degree + 1` equal
    /// knots at each end), as a face is made on (not a STEP message: STEP clamps first).
    Unclamped,
    /// A control point with a coordinate farther than `bound` from the origin (not a STEP
    /// message).
    TooFar {
        /// The bound, in the net's length unit.
        bound: f64,
    },
}

impl std::fmt::Display for NetFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = |surface: bool| {
            if surface {
                "B-spline surface"
            } else {
                "B-spline curve"
            }
        };
        match self {
            Self::Degree(d) => write!(f, "not supported yet: a B-spline of degree {d}"),
            Self::Count(n) => write!(f, "not supported yet: a B-spline with {n} control points"),
            Self::KnotCount {
                knots,
                count,
                degree,
            } => write!(
                f,
                "B-spline with {knots} knots for {count} points of degree {degree}"
            ),
            Self::Knots => write!(f, "a B-spline whose knots are not finite and increasing"),
            Self::EmptyDomain => write!(f, "a B-spline whose parameter domain is empty"),
            Self::Point => write!(f, "a B-spline control point that is not a finite number"),
            Self::Weight => write!(f, "a B-spline weight that is not a positive number"),
            Self::Ragged => write!(f, "ragged B-spline surface"),
            Self::WeightLayout { surface: true } => {
                write!(f, "B-spline surface weights and points differ in number")
            }
            Self::WeightLayout { surface: false } => {
                write!(f, "B-spline weights and points differ in number")
            }
            Self::NotFinite => write!(
                f,
                "a B-spline whose weighted control points are not finite numbers"
            ),
            Self::Clamp { surface, why } => write!(f, "an unclamped {}: {why}", what(*surface)),
            Self::Unclamped => write!(
                f,
                "a B-spline whose knots are not clamped at the ends of its domain"
            ),
            Self::TooFar { bound } => write!(
                f,
                "a B-spline control point with a coordinate farther than {bound} from the origin"
            ),
        }
    }
}

/// A B-spline curve of `degree` on its full knot vector `knots` over `points`, rational with
/// `weights` when given, as the record holds it: the knots and the homogeneous control points
/// `[x·w, y·w, z·w, w]` (`w` 1 without weights), an unclamped knot vector clamped by knot
/// insertion ([`clamped`]: no refit, the same curve up to the insertion's rounding).
///
/// # Errors
/// The [`NetFault`] the net meets first.
pub fn curve_net(
    degree: usize,
    knots: Vec<f64>,
    points: &[[f64; 3]],
    weights: Option<&[f64]>,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), NetFault> {
    check_spline(degree, knots.len(), points.len())?;
    check_values(
        degree,
        points.len(),
        &knots,
        points.iter(),
        weights.into_iter().flatten().copied(),
    )?;
    let homogeneous: Vec<[f64; 4]> = match weights {
        None => points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
        Some(w) => {
            if w.len() != points.len() {
                return Err(NetFault::WeightLayout { surface: false });
            }
            points
                .iter()
                .zip(w)
                .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
                .collect()
        }
    };
    finite_homogeneous(&homogeneous)?;
    let (knots, homogeneous) =
        clamped(degree, knots, homogeneous).map_err(|why| NetFault::Clamp {
            surface: false,
            why,
        })?;
    finite_homogeneous(&homogeneous)?;
    Ok((knots, homogeneous))
}

/// A B-spline surface of degrees `[u, v]` on full knot vectors `[u, v]` over `points` (row i
/// along u, entry j along v), rational with `weights` when given: the record's spline surface,
/// unclamped knots in either direction clamped by knot insertion, line by line (no refit: the
/// same surface up to the insertion's rounding). A polynomial net's points
/// and knots go into the record as they are given (clamped knots), a rational one's as the
/// products `x·w`, one IEEE multiplication each.
///
/// The caller bounds the total number of points first (STEP import by its reader's budget, a
/// given net by the most a face's net is read back with): this checks each direction's.
///
/// # Errors
/// The [`NetFault`] the net meets first.
pub fn tensor_net(
    [u_degree, v_degree]: [usize; 2],
    [u_knots, v_knots]: [Vec<f64>; 2],
    points: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
) -> Result<Surface, NetFault> {
    let nu = points.len();
    let nv = points.first().map_or(0, Vec::len);
    check_spline(u_degree, u_knots.len(), nu)?;
    check_spline(v_degree, v_knots.len(), nv)?;
    check_values(
        u_degree,
        nu,
        &u_knots,
        std::iter::empty(),
        std::iter::empty(),
    )?;
    check_values(
        v_degree,
        nv,
        &v_knots,
        points.iter().flatten(),
        weights.into_iter().flatten().flatten().copied(),
    )?;
    if points.iter().any(|r| r.len() != nv) {
        return Err(NetFault::Ragged);
    }
    if let Some(w) = weights {
        if w.len() != nu || w.iter().any(|r| r.len() != nv) {
            return Err(NetFault::WeightLayout { surface: true });
        }
    }
    // Control point (i, j) is row i (along u), entry j (along v), homogeneous.
    let weight = |i: usize, j: usize| {
        weights
            .and_then(|w| w.get(i)?.get(j).copied())
            .unwrap_or(1.0)
    };
    let homogeneous = |i: usize, j: usize, p: &[f64; 3]| {
        let w = weight(i, j);
        [p[0] * w, p[1] * w, p[2] * w, w]
    };
    let rows: Vec<Vec<[f64; 4]>> = points
        .iter()
        .enumerate()
        .map(|(i, r)| {
            r.iter()
                .enumerate()
                .map(|(j, p)| homogeneous(i, j, p))
                .collect()
        })
        .collect();
    // Unclamped knots in either direction are clamped by knot insertion, line by line: every row is a
    // spline in v on the v knots, every column one in u on the u knots, and inserting the same
    // knots into each gives the surface's.
    finite_homogeneous(rows.iter().flatten())?;
    let (v_knots, rows) = clamped_lines(v_degree, v_knots, rows)?;
    let (u_knots, columns) = clamped_lines(u_degree, u_knots, transposed(&rows))?;
    let rows = transposed(&columns);
    finite_homogeneous(rows.iter().flatten())?;
    Ok(match weights {
        None => Surface::Spline {
            u_knots,
            v_knots,
            points: rows
                .iter()
                .map(|r| r.iter().map(|h| [h[0], h[1], h[2]]).collect())
                .collect(),
        },
        Some(_) => Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous: rows,
        },
    })
}

/// Every homogeneous control point a finite number: finite coordinates times finite weights can
/// still overflow (`f64::MAX` times 2), and so can clamping's knot insertion.
fn finite_homogeneous<'a>(points: impl IntoIterator<Item = &'a [f64; 4]>) -> Result<(), NetFault> {
    if points.into_iter().any(|h| h.iter().any(|x| !x.is_finite())) {
        return Err(NetFault::NotFinite);
    }
    Ok(())
}

/// Knots that do not decrease and leave the spline of `degree` over `count` points a domain of
/// some width, control points and weights that are finite numbers, and weights above zero.
fn check_values<'a>(
    degree: usize,
    count: usize,
    knots: &[f64],
    points: impl Iterator<Item = &'a [f64; 3]>,
    weights: impl Iterator<Item = f64>,
) -> Result<(), NetFault> {
    if knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| matches!(w, [a, b] if b < a))
    {
        return Err(NetFault::Knots);
    }
    if !matches!((knots.get(degree), knots.get(count)), (Some(a), Some(b)) if a < b) {
        return Err(NetFault::EmptyDomain);
    }
    let mut points = points;
    if points.any(|p| p.iter().any(|x| !x.is_finite())) {
        return Err(NetFault::Point);
    }
    let mut weights = weights;
    if weights.any(|w| !(w.is_finite() && w > 0.0)) {
        return Err(NetFault::Weight);
    }
    Ok(())
}

/// A spline of `degree` with `knots` knots over `count` control points, within the record's
/// budgets.
fn check_spline(degree: usize, knots: usize, count: usize) -> Result<(), NetFault> {
    if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
        return Err(NetFault::Degree(degree));
    }
    if !(2..=MAX_SPLINE_CONTROLS).contains(&count) {
        return Err(NetFault::Count(count));
    }
    if Some(knots) != count.checked_add(degree + 1) {
        return Err(NetFault::KnotCount {
            knots,
            count,
            degree,
        });
    }
    Ok(())
}

/// The degrees `[u, v]` of the record's B-spline surface `surface`, polynomial or rational
/// (`None`: another surface), once it is one a face is made on as it is: rows of equal length,
/// degrees from the knot counts within the record's budgets, knots finite, not decreasing and
/// clamped at the domain's ends, a domain of some width, control points finite with every
/// coordinate within `bound` of the origin (a rational point's `x·w` within `bound·w`), weights
/// finite and above zero. Comparisons and products only: nothing is changed or made, and the
/// work is one pass over the net.
///
/// # Errors
/// The [`NetFault`] the first offending part meets.
pub fn record_spline(surface: &Surface, bound: f64) -> Result<Option<[usize; 2]>, NetFault> {
    let (u, v, rows) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots,
            v_knots,
            points.iter().map(Vec::len).collect::<Vec<_>>(),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (
            u_knots,
            v_knots,
            homogeneous.iter().map(Vec::len).collect::<Vec<_>>(),
        ),
        _ => return Ok(None),
    };
    let nu = rows.len();
    let nv = rows.first().copied().unwrap_or(0);
    if rows.iter().any(|n| *n != nv) {
        return Err(NetFault::Ragged);
    }
    let degree_of = |knots: &[f64], count: usize| {
        knots
            .len()
            .checked_sub(count.saturating_add(1))
            .ok_or(NetFault::KnotCount {
                knots: knots.len(),
                count,
                degree: 0,
            })
    };
    let (du, dv) = (degree_of(u, nu)?, degree_of(v, nv)?);
    check_spline(du, u.len(), nu)?;
    check_spline(dv, v.len(), nv)?;
    let no_points = std::iter::empty::<&[f64; 3]>();
    check_values(du, nu, u, no_points.clone(), std::iter::empty())?;
    check_values(dv, nv, v, no_points, std::iter::empty())?;
    for (knots, d) in [(u, du), (v, dv)] {
        let ends = |run: &[f64]| {
            run.windows(2)
                .all(|w| matches!(w, [a, b] if a.to_bits() == b.to_bits()))
        };
        let head = knots.get(..=d).ok_or(NetFault::Knots)?;
        let tail = knots
            .len()
            .checked_sub(d + 1)
            .and_then(|i| knots.get(i..))
            .ok_or(NetFault::Knots)?;
        if !ends(head) || !ends(tail) {
            return Err(NetFault::Unclamped);
        }
    }
    let within = |x: f64, scale: f64| x.abs() <= bound * scale;
    match surface {
        Surface::Spline { points, .. } => {
            for p in points.iter().flatten() {
                if p.iter().any(|x| !x.is_finite()) {
                    return Err(NetFault::Point);
                }
                if !p.iter().all(|x| within(*x, 1.0)) {
                    return Err(NetFault::TooFar { bound });
                }
            }
        }
        Surface::RationalSpline { homogeneous, .. } => {
            finite_homogeneous(homogeneous.iter().flatten())?;
            for h in homogeneous.iter().flatten() {
                let [x, y, z, w] = *h;
                if !(w > 0.0) {
                    return Err(NetFault::Weight);
                }
                if ![x, y, z].iter().all(|c| within(*c, w)) {
                    return Err(NetFault::TooFar { bound });
                }
            }
        }
        _ => return Ok(None),
    }
    Ok(Some([du, dv]))
}

/// A spline of `degree` on `knots` over `homogeneous` control points with an unclamped knot
/// vector (a periodic spline written with uniform knots, its first points repeated at its end) as
/// the same spline over [knots[degree], knots[n]] clamped there by knot insertion (no refit: the
/// same spline up to the rounding of the insertion's affine combinations): its
/// parameters unchanged, its ends its own points, as every evaluator and pcurve takes a spline,
/// and a closed one's first and last points one. A clamped one comes back as it is.
///
/// # Errors
/// The knot insertion's refusal, or more control points than the record takes.
#[allow(clippy::type_complexity)]
pub fn clamped(
    degree: usize,
    knots: Vec<f64>,
    homogeneous: Vec<[f64; 4]>,
) -> Result<(Vec<f64>, Vec<[f64; 4]>), ClampFault> {
    let (p, n) = (degree, homogeneous.len());
    let (lo, hi) = (knots.get(p).copied(), knots.get(n).copied());
    let repeats = |at: &[f64], x: Option<f64>| x.is_some_and(|x| at.iter().all(|k| *k == x));
    match (knots.get(..=p), knots.get(n..), lo, hi) {
        (Some(head), Some(tail), Some(a), Some(z)) if !(repeats(head, lo) && repeats(tail, hi)) => {
            let (knots, controls) =
                segment_data(p, &knots, &homogeneous, a, z).map_err(ClampFault::Segment)?;
            if controls.len() > MAX_SPLINE_CONTROLS {
                return Err(ClampFault::TooManyPoints(controls.len()));
            }
            Ok((knots, controls))
        }
        _ => Ok((knots, homogeneous)),
    }
}

/// Each of `lines`, a spline of `degree` on `knots`, clamped ([`clamped`]), and the knots they
/// share after it.
#[allow(clippy::type_complexity)]
fn clamped_lines(
    degree: usize,
    knots: Vec<f64>,
    lines: Vec<Vec<[f64; 4]>>,
) -> Result<(Vec<f64>, Vec<Vec<[f64; 4]>>), NetFault> {
    let mut out = Vec::new();
    let mut shared = None;
    for line in lines {
        let (k, c) = clamped(degree, knots.clone(), line)
            .map_err(|why| NetFault::Clamp { surface: true, why })?;
        shared = Some(k);
        out.push(c);
    }
    Ok((shared.unwrap_or(knots), out))
}

/// `grid`'s columns as rows.
pub fn transposed(grid: &[Vec<[f64; 4]>]) -> Vec<Vec<[f64; 4]>> {
    let width = grid.first().map_or(0, Vec::len);
    (0..width)
        .map(|j| grid.iter().filter_map(|r| r.get(j).copied()).collect())
        .collect()
}

/// Why a clamped knot vector cannot bound one face as given ([`split_knots`], and the kernel's
/// knot rule the caller applies).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpacingFault {
    /// Two knots that differ but that the kernel's constructors would merge into one or spread
    /// apart (closer than its parameter tolerance), so a face would not be on the knots given.
    TooClose {
        /// The two knots' values.
        values: [f64; 2],
    },
    /// An interior knot repeated `degree + 1` times or more: the surface is two pieces there,
    /// which no one face is.
    Split {
        /// The knot's value.
        value: f64,
        /// How many times it is repeated.
        multiplicity: usize,
    },
}

impl std::fmt::Display for SpacingFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooClose { values: [a, b] } => write!(
                f,
                "knots {a} and {b} are different but closer than the kernel keeps knots apart (1.2e-8 of the parameter)"
            ),
            Self::Split {
                value,
                multiplicity,
            } => write!(
                f,
                "the interior knot {value} is repeated {multiplicity} times, which splits the surface in two"
            ),
        }
    }
}

/// The check a clamped knot vector of `degree` (as [`tensor_net`] leaves it) meets to bound one
/// face: no interior knot is repeated `degree + 1` times or more. Knots the kernel would read
/// apart from how they are given (too close to tell apart) are the kernel's own rule
/// (`solidcore::nurbs::nurbs_crv::knots_fixup_would_move`), which the caller applies and reports
/// as [`SpacingFault::TooClose`]. Comparisons only: no knot is changed.
///
/// # Errors
/// [`SpacingFault::Split`] for the first such knot.
pub fn split_knots(knots: &[f64], degree: usize) -> Result<(), SpacingFault> {
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return Ok(());
    };
    let mut i = 0;
    while let Some(&value) = knots.get(i) {
        let multiplicity = knots.iter().skip(i).take_while(|k| **k == value).count();
        if value != first && value != last && multiplicity > degree {
            return Err(SpacingFault::Split {
                value,
                multiplicity,
            });
        }
        i += multiplicity.max(1);
    }
    Ok(())
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
