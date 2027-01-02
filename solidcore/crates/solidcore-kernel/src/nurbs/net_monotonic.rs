//! Whether the rows or columns of a control net turn back (`SmPointGrid::SetUpMonotonic`,
//! `HasNonMonotonicPoints`), and when a step of a net is within the rounding of its two points.
//! `surface::surface::assert_valid` asks it of a surface's net, and
//! `nurbs::b_spline_curve::p3` of a curve that a wall is to be swept from.
//!
//! Deviations from upstream: a closed line's last turn is read as well (#2683), and a step
//! within rounding carries no direction (WR-737); each is described at its function. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::extent3d::Extent3d;
use crate::math::{rad_to_deg, Point3, Vec3, EFF_ZERO_SQ};
use crate::nurbs::b_spline_surface::p1::ControlPointNet;
use crate::nurbs::math::{gamma, UNIT};

const OP: &str = "nurbs::net_monotonic";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// `SmPointGrid(sPoints, lRowSize, dTol3d, bClosedCol, bClosedRow, ...)` followed by
/// `HasNonMonotonicPoints` (`SetUpMonotonic`): whether a row or column of the grid of
/// `points` (`row_size` per row) turns back by more than 170 degrees between
/// neighbouring differences (coincident pairs skipped). As upstream, a failing column
/// clears the row flag.
///
/// Closed rows and columns compare the final difference with the closing difference
/// as well (#2683); upstream omits that last turn.
///
/// A pair counts as coincident below an absolute `SM_EFF_ZERO`, as upstream. Test #5 of
/// `AssertValid` takes [`grid_has_non_monotonic_points_to_rounding`] instead, which counts
/// a step within the rounding of the two points it is between; this entry point is left
/// for the curved Setback fill's net certificate (#2366), whose own criterion is #2243's
/// question.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a zero row size (upstream divides by zero) or
/// an index past the points (a partial last row).
pub fn grid_has_non_monotonic_points(
    points: &[Point3],
    row_size: usize,
    closed_col: bool,
    closed_row: bool,
) -> Result<bool> {
    grid_non_monotonic(
        points,
        row_size,
        closed_col,
        closed_row,
        Zero::Absolute,
        Poles::default(),
        0.0,
    )
}

/// [`grid_has_non_monotonic_points`] taking a step for no step when it is within the
/// rounding of the two control points it is between ([`step_within_rounding`]), instead
/// of upstream's absolute `SM_EFF_ZERO`, and keeping the last step that had a direction
/// as the one the next is compared against. This is what `AssertValid` test #5 asks, so
/// it is solidcore's result for a B-spline surface; the difference from
/// `SmPointGrid::SetUpMonotonic` is recorded in `WR-737`.
///
/// A direction is what the pass reads off a step, and a step shorter than the rounding of
/// its own endpoints has none: the two points are one point as far as the numbers can
/// say. Upstream tests an absolute `SM_EFF_ZERO` instead, and one ulp of a coordinate is
/// above 1e-12 past about 8192 mm from the origin, so a collapsed or repeated row that
/// carries one-ulp noise there reads as a zigzag reversing at every point, where the whole
/// row is one point to rounding (WR-737, #2560). A width fixed in millimetres is not the
/// criterion either: a net whose steps really are that short would hide a reversal behind
/// it. The bound grows with the coordinates instead, and stays exact at any distance from
/// the origin.
///
/// Upstream replaces the last difference with the skipped one, which costs nothing at an
/// absolute `SM_EFF_ZERO` but here would make the step after a passed-over one be passed
/// over too, so a reversal across a step of rounding would go unseen. A step within
/// rounding carries no direction, so it is passed over instead and the last one that had a
/// direction is kept (#2560).
/// For a closed line this includes the comparison between the last and first steps
/// carrying a direction, across any coincident steps at the seam (#2683).
///
/// # Errors
///
/// Those of [`grid_has_non_monotonic_points`].
pub fn grid_has_non_monotonic_points_to_rounding(
    points: &[Point3],
    row_size: usize,
    closed_col: bool,
    closed_row: bool,
) -> Result<bool> {
    grid_non_monotonic(
        points,
        row_size,
        closed_col,
        closed_row,
        Zero::Rounding,
        Poles::default(),
        0.0,
    )
}

/// A bound on the rounding of the step from `p0` to `p1`, both Euclidean control points of
/// a net: within it the step is no step.
///
/// The bound is the one the pole classifier of the layer split certifies, `eval::collapse`
/// (`crates/solidcore/src/eval/collapse.rs`); both use the shared `u` and `gamma_k` from
/// [`crate::nurbs::math`]:
/// `Hom::euclid` returns each Euclidean point `P = x / w` with a bound
/// `e = (sqrt(3) ex + |P| ew) / (|w| - ew) + 2 u |P|` on its rounding, from the error
/// `(ex, ew)` of the homogeneous point it comes from, and a step is zero when
/// `|P1 - P0| <= e0 + e1 + gamma_3 (|P0| + |P1|)`, the last term covering the subtraction.
/// A net read off a surface (`GetControlPointNet`) divides the stored homogeneous points,
/// which are exact as stored, so `ex = ew = 0` and `e = 2 u |P|` per point: the
/// homogeneous half of `Hom::euclid` has nothing to contribute here. The weight is
/// in the bound through `|P| = |x| / |w|`, which a bound on the coordinates alone misses
/// (a sphere's pole rows carry `w = sqrt(2) / 2`).
pub(crate) fn step_within_rounding(p0: Point3, p1: Point3) -> f64 {
    let (l0, l1) = (p0.length(), p1.length());
    2.0 * UNIT * (l0 + l1) + gamma(3) * (l0 + l1)
}

/// How the monotonicity pass recognises a step too short to carry a direction, and what
/// becomes of it.
#[derive(Clone, Copy)]
pub(crate) enum Zero {
    /// Upstream: shorter than an absolute `SM_EFF_ZERO`, and carried forward as the
    /// difference the next step is compared against.
    Absolute,
    /// Within the rounding of the two points it is between
    /// ([`step_within_rounding`]), and passed over, so that the last step that had a
    /// direction stays the one the next is compared against.
    Rounding,
}

impl Zero {
    /// Whether the `step` from `p0` to `p1` is too short to carry a direction.
    fn is_zero(self, step: Vec3, p0: Point3, p1: Point3) -> bool {
        match self {
            Zero::Absolute => step.length_squared() < EFF_ZERO_SQ,
            Zero::Rounding => step.length() <= step_within_rounding(p0, p1),
        }
    }

    /// Whether such a step becomes the difference the next step is compared against.
    fn carries_forward(self) -> bool {
        matches!(self, Zero::Absolute)
    }
}

/// The end rows and columns of a net that are poles: every control point within a tolerance
/// of the others. The surface is one point along such a line, so its steps are the noise of
/// whatever made the net and carry no direction, however they compare with the rounding of
/// their own points ([`Zero::Rounding`]): the corner patch of a shell, 3000 mm from the
/// origin, has a pole whose five points alternate by 7.3e-12, sixteen units in the last
/// place (tangency-labs/solidcraft#32234). An interior line within the tolerance is no
/// pole; tests #2 and #3 speak for it, at the same tolerance and by the same box.
///
/// The surface along the line lies in the hull of its control points only where their weights
/// are positive. With a zero or negative weight a line of close points can carry a long curve,
/// so a line with such a weight, or one that is not finite, is no pole.
#[derive(Clone, Copy, Default)]
pub(crate) struct Poles {
    /// The first and the last row.
    pub(crate) rows: [bool; 2],
    /// The first and the last column.
    pub(crate) cols: [bool; 2],
}

impl Poles {
    /// The poles of `net`: its end lines whose points lie in a box no side of which is
    /// longer than `tol` and whose weights are finite and positive.
    pub(crate) fn of(net: &ControlPointNet, tol: f64) -> Result<Self> {
        let (rows, cols) = (net.u_count, net.v_count);
        if rows == 0 || cols == 0 {
            return Ok(Self::default());
        }
        let pole = |start: usize, step: usize, len: usize| -> Result<bool> {
            let mut line = Extent3d::new();
            for l in 0..len {
                let at = start + l * step;
                // (a non-rational net has no weights)
                if net
                    .weights
                    .get(at)
                    .is_some_and(|w| !w.is_finite() || *w <= 0.0)
                {
                    return Ok(false);
                }
                let p = net.points.get(at);
                line.add_point(*p.ok_or_else(|| invalid("point grid index past the points"))?);
            }
            Ok(line.size().max_dimension() <= tol)
        };
        Ok(Self {
            rows: [pole(0, 1, cols)?, pole((rows - 1) * cols, 1, cols)?],
            cols: [pole(0, cols, rows)?, pole(cols - 1, cols, rows)?],
        })
    }

    /// Whether row `i` of `count` is a pole.
    const fn row(self, i: usize, count: usize) -> bool {
        (self.rows[0] && i == 0) || (self.rows[1] && i + 1 == count)
    }

    /// Whether column `j` of `count` is a pole.
    const fn col(self, j: usize, count: usize) -> bool {
        (self.cols[0] && j == 0) || (self.cols[1] && j + 1 == count)
    }
}

/// Test #5's turn between two successive differences that carry a direction.
pub(crate) fn turns_back(v1: Vec3, v0: Vec3) -> bool {
    let ang_rad = v1.angle_between(v0).unwrap_or(0.0); // out: 0 to Pi
    rad_to_deg(ang_rad) > 170.0
}

/// (not upstream) Whether one open line of control points turns back on itself, read as test #5
/// reads a net's rows and columns ([`grid_has_non_monotonic_points_to_rounding`]): two steps
/// that follow each other, those within rounding passed over, more than 170 degrees apart.
pub(crate) fn control_line_turns_back(line: &[Point3]) -> bool {
    let mut last = None;
    line.iter().zip(line.iter().skip(1)).any(|(&p, &q)| {
        let step = q - p;
        if Zero::Rounding.is_zero(step, p, q) {
            return false;
        }
        last.replace(step)
            .is_some_and(|last| turns_back(step, last))
    })
}

/// Whether a closed line turns back at its seam, `last` being its last step and `first` its
/// first, over a closing step `gap` that is only the line's closure (`None` where the closing
/// step has no direction or is a step of the line, `first` then being that step). The turn
/// between the two has to be a reversal, and one read through the gap as well: two turns that
/// share a sharp corner at the seam between them pass with the gap as a step, and passing over
/// it must not refuse them.
fn seam_turns_back(first: Vec3, last: Vec3, gap: Option<Vec3>) -> bool {
    turns_back(first, last) && gap.is_none_or(|gap| turns_back(gap, last) || turns_back(first, gap))
}

/// [`grid_has_non_monotonic_points`] over a way of recognising a step that carries no
/// direction (`zero`), passing over such a step instead of making it the last difference
/// where `zero` says so, and over the steps along the net's `poles`.
///
/// The step of a closed line from its last point to its first carries no direction where it
/// is `seam_gap` or shorter: the tolerance the line was found closed within, 0 for none. A
/// section whose end misses its start by a rounding error closes with a step of that error,
/// which points any way, and read as a direction it refuses a sound loft. The turn between the
/// steps on either side of the seam is still compared ([`seam_turns_back`]), so a `seam_gap`
/// only ever passes more lines than 0 does.
pub(crate) fn grid_non_monotonic(
    points: &[Point3],
    row_size: usize,
    closed_col: bool,
    closed_row: bool,
    zero: Zero,
    poles: Poles,
    seam_gap: f64,
) -> Result<bool> {
    let at = |i: usize| -> Result<Point3> {
        points
            .get(i)
            .copied()
            .ok_or_else(|| invalid("point grid index past the points"))
    };
    let size = points.len();
    let col_cnt = row_size;
    let row_cnt = size
        .checked_div(row_size)
        .ok_or_else(|| invalid("point grid row size is zero"))?;
    let monotonic_col = true;
    let mut monotonic_row = true;

    // First the rows (constant i, varying j)
    let mut idx = 0;
    let mut ii = 0;
    while ii < row_cnt && monotonic_row {
        if poles.row(ii, row_cnt) {
            idx += row_size;
            ii += 1;
            continue;
        }
        // pick iteration bounds for closed and open cases
        let (mut j0, mut j1) = if closed_row {
            (idx + row_size - 1, idx)
        } else {
            (idx, idx + 1)
        };

        // get first point pair difference
        let mut vec0 = at(j1)? - at(j0)?;
        let mut zero0 = zero.is_zero(vec0, at(j0)?, at(j1)?);
        let gap = (closed_row && !zero0 && vec0.length() <= seam_gap).then_some(vec0);
        zero0 |= gap.is_some();
        let mut first_direction = (!zero0).then_some(vec0);

        // next row start
        idx += row_size;

        // for every pair of points in this row
        j1 += 1;
        j0 = j1 - 1;
        while j1 < idx {
            let vec1 = at(j1)? - at(j0)?;
            let zero1 = zero.is_zero(vec1, at(j0)?, at(j1)?);

            // skip coincident control points
            if zero0 || zero1 {
                // A directionless closing step must not prevent the rounding walk
                // from closing against the first real direction it encounters.
                if !zero.carries_forward() && !zero1 && first_direction.is_none() {
                    first_direction = Some(vec1);
                }
                // a step that carries no direction does not become the difference the
                // next step is compared against unless `zero` carries it forward
                // (upstream does, and a reversal across it goes unseen); until a step
                // with a direction has been seen there is nothing to keep
                if zero.carries_forward() || zero0 {
                    vec0 = vec1;
                    zero0 = zero1;
                }
                j1 += 1;
                j0 = j1 - 1;
                continue;
            }

            // look for change in direction
            if turns_back(vec1, vec0) {
                monotonic_row = false;
                break;
            }

            vec0 = vec1;
            zero0 = zero1;
            j1 += 1;
            j0 = j1 - 1;
        }
        if closed_row
            && !zero0
            && first_direction.is_some_and(|first| seam_turns_back(first, vec0, gap))
        {
            monotonic_row = false;
        }
        ii += 1;
    }

    // for every col
    let mut idx = 0;
    let mut jj = 0;
    while jj < col_cnt && monotonic_col {
        if poles.col(jj, col_cnt) {
            idx += 1;
            jj += 1;
            continue;
        }
        // pick iteration bounds for closed and open cases
        let (mut i0, mut i1) = if closed_col {
            ((idx + size).wrapping_sub(row_size), idx)
        } else {
            (idx, idx + row_size)
        };

        // get first point pair difference
        let mut vec0 = at(i1)? - at(i0)?;
        let mut zero0 = zero.is_zero(vec0, at(i0)?, at(i1)?);
        let gap = (closed_col && !zero0 && vec0.length() <= seam_gap).then_some(vec0);
        zero0 |= gap.is_some();
        let mut first_direction = (!zero0).then_some(vec0);

        // next col start
        idx += 1;

        // for every pair of points in this col
        i1 += row_size;
        i0 = i1 - row_size;
        while i1 < size {
            let vec1 = at(i1)? - at(i0)?;
            let zero1 = zero.is_zero(vec1, at(i0)?, at(i1)?);

            // skip coincident control points (as in the row pass above)
            if zero0 || zero1 {
                if !zero.carries_forward() && !zero1 && first_direction.is_none() {
                    first_direction = Some(vec1);
                }
                if zero.carries_forward() || zero0 {
                    vec0 = vec1;
                    zero0 = zero1;
                }
                i1 += row_size;
                i0 = i1 - row_size;
                continue;
            }

            // look for change in direction
            if turns_back(vec1, vec0) {
                // (upstream marks the row flag here)
                monotonic_row = false;
                break;
            }

            vec0 = vec1;
            zero0 = zero1;
            i1 += row_size;
            i0 = i1 - row_size;
        }
        if closed_col
            && !zero0
            && first_direction.is_some_and(|first| seam_turns_back(first, vec0, gap))
        {
            monotonic_row = false;
        }
        jj += 1;
    }

    // HasNonMonotonicPoints
    Ok(!(monotonic_col && monotonic_row))
}
