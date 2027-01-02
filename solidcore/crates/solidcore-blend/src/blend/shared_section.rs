//! Not upstream (#17390): one end section for two blends that end at one ball.
//!
//! A ball whose radius changes along its round touches the round along a circle that leans by the
//! radius's rate, and that rate jumps where a face runs on smoothly into one of another curvature
//! (a cylinder into its round end, under a constant chord). Both blends end at the one ball, each
//! on its own circle of it, through the same two feet, and what lies between the circles is the
//! ball itself. [`lead_in`] continues the second blend over that sliver of the ball up to the
//! first one's circle.

use crate::error::Result;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::nurbs::srf_tool::p1::insert_knots;

/// How far apart, as a part of their chord, two blends' end sections through the same feet may
/// stand for the second to be led to the first's ([`lead_in`]).
const REACH: f64 = 0.1;

/// The part of the blend's own surface the lead-in runs over, in lengths of the sliver at the
/// middle of the section: short, for the surface leaves the round there.
const OWN_PART: f64 = 0.125;

/// The part of the sliver the lead-in's second row of control points stands across. A cubic that
/// comes to a stop at the sliver's far side stays on the ball best with a little over half.
const SECOND_ROW: f64 = 0.53;

/// `net`'s surface led on to the section `section` (control points in the order of `net`'s
/// rows) at its start or end: a short first span from there to the round's own surface, tangent
/// to the ball the two sections lie on at the one and to the round at the other. Everything past
/// that span stays the round, and so do the rails.
///
/// `None` where `net`'s end is on `section` within `dist_tol` already, or cannot be led there: a
/// net that is not cubic along the round, sections that are not one arc each on a common ball
/// through the same feet, that stand more than [`REACH`] of their chord apart, or a `section`
/// the round has already run over (nothing lies between the two then).
///
/// # Errors
/// The knot insertion's errors.
pub(super) fn lead_in(
    net: &Nurb,
    section: &[CPoint],
    at_start: bool,
    dist_tol: f64,
) -> Result<Option<Nurb>> {
    let (degree, last) = (net.p(), net.n());
    let own = |net: &Nurb, i: usize| -> Result<Option<[CPoint; 3]>> {
        let row = if at_start { i } else { net.n() - i };
        Ok(arc_row(net.row(row)?))
    };
    if degree != 3 || last < degree {
        return Ok(None);
    }
    let (Some(from), Some(to), Some(next)) = (arc_row(section), own(net, 0)?, own(net, 1)?) else {
        return Ok(None);
    };
    let Some(ball) = common_ball(&from, &to) else {
        return Ok(None);
    };
    let chord = place(&to[0]).distance(place(&to[2]));
    let control_apart = place(&from[1]).distance(place(&to[1]));
    if control_apart <= dist_tol || control_apart > REACH * chord {
        return Ok(None);
    }

    // the new knot, `OWN_PART` of the sliver along the round
    let knots = net.u_knots();
    let (first, second) = if at_start {
        (knots.get(degree), knots.get(degree + 1))
    } else {
        (knots.get(last + 1), knots.get(last))
    };
    let (Some(&end), Some(&inner)) = (first, second) else {
        return Ok(None);
    };
    let step = place(&next[1]).distance(place(&to[1])) * 3.0;
    let sliver = middle(&from).distance(middle(&to));
    if step <= EFF_ZERO || end == inner {
        return Ok(None);
    }
    let part = (OWN_PART * sliver / step).min(0.5);
    let knot = end + (inner - end) * part;
    let mut led = insert_knots(net, &[knot; 3], Direction::U)?;
    let Some(next) = own(&led, 1)? else {
        return Ok(None);
    };

    let from4 = from.map(|c| ball.lift(&c));
    let to4 = to.map(|c| ball.lift(&c));
    let next4 = next.map(|c| ball.lift(&c));
    let (start, mid, stop) = (from4[0], from4[1], from4[2]);
    let (feet, mid_mid) = (form(&start, &stop), form(&mid, &mid));
    if feet == 0.0 || mid_mid == 0.0 {
        return Ok(None);
    }
    // the middle control point of every arc of the ball through the two feet lies on one circle
    // of the homogeneous space; `across` is its tangent at `section`, towards the round's own
    let across = combine(&[(1.0, to4[1]), (-form(&to4[1], &mid) / mid_mid, mid)]);
    let length = form(&across, &across);
    if length <= 0.0 {
        return Ok(None);
    }
    // how far the round itself moves on across the sliver in its first step
    let ahead = form(&minus(&next4[1], &to4[1]), &across) / length;
    if ahead <= 0.0 {
        return Ok(None);
    }
    // the rails move as they did, and the middle so that the surface touches the ball all along
    // `section`: the form of the section and its derivative is a quartic that must vanish
    let (d_start, d_stop) = (minus(&next4[0], &to4[0]), minus(&next4[2], &to4[2]));
    let d_mid = combine(&[
        (-form(&mid, &d_stop) / feet, start),
        (-form(&mid, &d_start) / feet, stop),
        (
            (form(&start, &d_stop) + form(&stop, &d_start)) / (2.0 * feet),
            mid,
        ),
        (SECOND_ROW + ahead, across),
    ]);
    let second = ball.lower(&combine(&[(1.0, mid), (1.0, d_mid)]));
    if second.w <= 0.0 {
        return Ok(None);
    }
    let (end_row, second_row) = if at_start {
        (0, 1)
    } else {
        (led.n(), led.n() - 1)
    };
    *led.cpt_mut(end_row, 1)? = from[1];
    *led.cpt_mut(second_row, 1)? = second;
    Ok(Some(led))
}

/// A row of three control points with their weights (1 on a polynomial net); `None` for a row
/// of another length or a weight that is not positive.
fn arc_row(row: &[CPoint]) -> Option<[CPoint; 3]> {
    let row: [CPoint; 3] = row.try_into().ok()?;
    let row = row.map(|c| CPoint {
        w: if c.w == NOW { 1.0 } else { c.w },
        ..c
    });
    row.iter().all(|c| c.w > 0.0).then_some(row)
}

fn place(c: &CPoint) -> Point3 {
    Point3::new(c.x, c.y, c.z) / c.w
}

/// The middle of the arc a row is the control points of.
fn middle([a, b, c]: &[CPoint; 3]) -> Point3 {
    let sum = |f: fn(&CPoint) -> f64| f(a) + 2.0 * f(b) + f(c);
    Point3::new(sum(|p| p.x), sum(|p| p.y), sum(|p| p.z)) / sum(|p| p.w)
}

struct Ball {
    centre: Point3,
    radius: f64,
}

impl Ball {
    /// A homogeneous point about the ball's centre, its weight times the radius: on the ball
    /// where [`form`] of it with itself is zero.
    fn lift(&self, c: &CPoint) -> [f64; 4] {
        let o = self.centre;
        [
            c.x - o.x * c.w,
            c.y - o.y * c.w,
            c.z - o.z * c.w,
            self.radius * c.w,
        ]
    }

    /// [`Self::lift`] undone.
    fn lower(&self, &[x, y, z, w]: &[f64; 4]) -> CPoint {
        let (o, w) = (self.centre, w / self.radius);
        CPoint {
            x: x + o.x * w,
            y: y + o.y * w,
            z: z + o.z * w,
            w,
        }
    }
}

/// The ball's quadratic form on two lifted points.
fn form([ax, ay, az, aw]: &[f64; 4], [bx, by, bz, bw]: &[f64; 4]) -> f64 {
    ax * bx + ay * by + az * bz - aw * bw
}

fn combine(terms: &[(f64, [f64; 4])]) -> [f64; 4] {
    let mut sum = [0.0; 4];
    for (factor, v) in terms {
        for (s, x) in sum.iter_mut().zip(v) {
            *s += factor * x;
        }
    }
    sum
}

fn minus(a: &[f64; 4], b: &[f64; 4]) -> [f64; 4] {
    combine(&[(1.0, *a), (-1.0, *b)])
}

/// The ball that two arcs through the same two feet lie on; `None` for arcs of other feet or
/// weights there, in one plane, or on no common ball.
fn common_ball(from: &[CPoint; 3], to: &[CPoint; 3]) -> Option<Ball> {
    let (p, q) = (place(&to[0]), place(&to[2]));
    let chord: Vec3 = q - p;
    for (a, b) in [(&from[0], &to[0]), (&from[2], &to[2])] {
        if place(a).distance(place(b)) > EFF_ZERO.sqrt() * chord.length()
            || (a.w - b.w).abs() > EFF_ZERO * b.w
        {
            return None;
        }
    }
    // both arcs' tangents at the first foot lie in the ball's tangent plane there
    let (_, normal) = (place(&from[1]) - p)
        .cross(place(&to[1]) - p)
        .length_and_unit()?;
    let along = normal.dot(chord);
    if along.abs() <= EFF_ZERO * chord.length() {
        return None;
    }
    let reach = chord.length_squared() / (2.0 * along);
    let ball = Ball {
        centre: p + normal * reach,
        radius: reach.abs(),
    };
    // each arc: its ends on the ball, their tangents meeting in the middle point, and as far
    // round as its middle weight says
    let on_ball = |row: &[CPoint; 3]| {
        let [a, b, c] = row.map(|c| ball.lift(&c));
        let ends = form(&a, &c);
        [
            form(&c, &c),
            form(&a, &b),
            form(&b, &c),
            2.0 * form(&b, &b) + ends,
        ]
        .iter()
        .all(|x| x.abs() <= ON_BALL * ends.abs())
    };
    (on_ball(from) && on_ball(to)).then_some(ball)
}

/// How far, as a part of their chord's square, two sections' control points may miss the form
/// that makes them arcs of one ball.
const ON_BALL: f64 = 1e-6;
