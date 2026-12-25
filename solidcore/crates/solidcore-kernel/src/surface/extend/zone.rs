//! A sphere's zone between two circles through the same two points, extended as itself
//! ([`Surface::extended_sides`] on such a [`BallPatch`]): each circle turned on round the two
//! points, still on the sphere.
//!
//! Not upstream. A dip in a round's radius leaves one: the corner ball between its two sides'
//! touch circles (blend `law_corners::sphere_zone`). Its sides at the two points are collapsed
//! (left). A slight dip leaves a zone a few microns wide, and a shell asks for a wall's length
//! past it, hundreds of widths: the net carried on as a polynomial (`ball`) multiplies its
//! rounding by the square of that. So the new span is made from the circles' own closed form,
//! which does not depend on the zone's width, and the source's net and knots stay bit for bit.
//!
//! **The form.** Inverted about one of the two points, `one`, with the other, `two`, kept in
//! place, the sphere is the plane through `two` across the radius at `one`, and the circles
//! through both points are the plane's lines through `two`. The line of unit direction `d` is
//! the row of homogeneous Bernstein coefficients (from `one`, `q = two - one`, `D = W d`)
//!
//! `(W q |q|^2, W |q|^2)`, `(D |q|^2 / 2, q . D)`, `(0, W)`
//!
//! and a turn by `t` from `d` is the rational quadratic arc of `(W, D)`: `(1, d)`,
//! `(cos(t / 2), d turned by t / 2)`, `(1, d turned by t)`. The source's end row gives `d` and
//! the scale of its parameter from one point to the other, which the new rows keep. The new
//! knot span is as long as gives the arc the source's speed at the side.
//!
//! **How far.** The across length is measured on the circle across the zone's middle, in closed
//! form. It is the distance asked, and no more than the sphere's radius times a quarter of the
//! turn the zone leaves open, as for a side through a pole (`ball`). The turn is no more than
//! half the one left open, nor half the one to where the middle weight `q . D` vanishes, a
//! quarter turn from the great circle through the points.
//!
//! No recursion; the length is met by bisection.

use super::sides::{ExtendedSides, SideExtension};
use super::{exact, extension_surface, keeps, op_err, ExtendRefusal, Local, H};
use crate::error::{Result, SolidError};
use crate::geom::vector3d::Vec3;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::nurbs::srf_basic::Surface as Net;
use crate::surface::ball_patch::BallPatch;
use crate::surface::implicit::{lies_on, Implicit};
use crate::surface::side::{Across, BoxSide, Bracket};
use crate::surface::surface::Surface;
use std::f64::consts::PI;

const OP: &str = "surface::extend::zone::zone_extended_sides";

/// Halvings of the turn: down to neighbouring doubles from any turn under `2 pi`.
const BISECTIONS: usize = 100;
/// The least turn of a span whose sense is read (far under any a round's corner leaves).
const LEAST_TURN: f64 = 1e-12;

fn refused(refusal: ExtendRefusal) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: None,
    }
}

fn no_zone() -> SolidError {
    SolidError::invalid_input(
        OP,
        "the patch is not a zone under a half turn of its sphere",
    )
}

fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The circles of a zone as a net's rows hold them (module docs), from the sphere's centre.
struct Circles {
    one: Vec3,
    /// `two - one`.
    q: Vec3,
    /// The unit radius at `one`, the normal of the inverted sphere.
    normal: Vec3,
}

/// One circle of them: the direction of its line, and the scales of its row's three points.
struct Circle {
    d: Vec3,
    scales: [f64; 3],
}

impl Circles {
    /// The circles through the ends of the row at `i` of `source`, the sphere's centre `c`.
    fn of(source: &Local, i: usize, c: Vec3) -> Result<Self> {
        let [two, _, one] = row(source, i)?;
        let point = |h: H| Vec3::new(h[0], h[1], h[2]) * (1.0 / h[3]) - c;
        let (one, two) = (point(one), point(two));
        let (q, out) = (two - one, one.length());
        if !(q.length() > 0.0 && out > 0.0) {
            return Err(no_zone());
        }
        Ok(Self {
            one,
            q,
            normal: one * (1.0 / out),
        })
    }

    /// The circle the row at `i` of `source` runs along.
    fn circle(&self, source: &Local, i: usize, c: Vec3) -> Result<Circle> {
        let [h0, h1, h2] = row(source, i)?;
        let from_one = Vec3::new(h1[0], h1[1], h1[2]) - (c + self.one) * h1[3];
        let d = from_one - self.normal * from_one.dot(self.normal);
        let len = d.length();
        if !(len > 0.0 && h0[3] > 0.0 && h2[3] > 0.0) {
            return Err(no_zone());
        }
        let first = h0[3] / self.q.dot(self.q);
        Ok(Circle {
            d: d * (1.0 / len),
            scales: [first, (first * h2[3]).sqrt(), h2[3]],
        })
    }

    /// `d` turned by `turn` about [`Self::normal`].
    fn turned(&self, d: Vec3, turn: f64) -> Vec3 {
        let (sin, cos) = det::sin_cos(turn);
        d * cos + self.normal.cross(d) * sin
    }

    /// The row of weight `w` and direction `w d` = `wd`, in the world.
    fn row(&self, scales: [f64; 3], w: f64, wd: Vec3, c: Vec3) -> [H; 3] {
        let q2 = self.q.dot(self.q);
        let made = |scale: f64, from_one: Vec3, w: f64| {
            let p = (from_one + (c + self.one) * w) * scale;
            [p.x, p.y, p.z, w * scale]
        };
        let [s0, s1, s2] = scales;
        [
            made(s0, self.q * (w * q2), w * q2),
            made(s1, wd * (0.5 * q2), self.q.dot(wd)),
            made(s2, Vec3::ZERO, w),
        ]
    }

    /// The point at the middle of `circle`'s row turned by `turn`.
    fn middle(&self, circle: &Circle, turn: f64) -> Vec3 {
        let d = self.turned(circle.d, turn);
        let [s0, s1, s2] = circle.scales;
        let q2 = self.q.dot(self.q);
        let w = s0 * q2 + 2.0 * s1 * self.q.dot(d) + s2;
        self.one + (self.q * (s0 * q2) + d * (s1 * q2)) * (1.0 / w)
    }
}

/// The three homogeneous points of the row at `i` across the side, from one collapsed side to
/// the other.
fn row(source: &Local, i: usize) -> Result<[H; 3]> {
    let mut at = source.rows.iter().map(|r| r.get(i).copied());
    match (at.next(), at.next(), at.next(), at.next()) {
        (Some(Some(a)), Some(Some(b)), Some(Some(c)), None) => Ok([a, b, c]),
        _ => Err(op_err()),
    }
}

/// The turn the net spans from side to side: its spans' turns, each under a half turn.
fn whole_turn(source: &Local, circles: &Circles, c: Vec3) -> Result<f64> {
    let len = source.rows.first().map_or(0, Vec::len);
    let mut turn = 0.0;
    let mut last: Option<Vec3> = None;
    for i in (0..len).step_by(2) {
        let d = circles.circle(source, i, c)?.d;
        turn += last.map_or(0.0, |l| angle(l, d));
        last = Some(d);
    }
    Ok(turn)
}

/// Whether the rows are quadratic both ways, in one span from point to point and in whole
/// spans across, as `sphere_zone` makes them and [`extend_side`] leaves them.
fn is_zone_net(source: &Local) -> bool {
    let len = source.rows.first().map_or(0, Vec::len);
    source.rational
        && source.p == 2
        && source.q == 2
        && source.rows.len() == 3
        && len % 2 == 1
        && source.knots.len() == len + 3
        && source
            .knots
            .get(1..len + 2)
            .is_some_and(|inner| inner.chunks(2).all(|pair| matches!(pair, [a, b] if a == b)))
}

/// `patch`, the zone of its sphere between its two sides other than `poles`, which are
/// collapsed, extended past those of `asked` by `distance` (module docs).
///
/// # Errors
///
/// `InvalidInput` for a patch that is no such zone; [`SolidError::ExtendRefused`] where the
/// result is not proved on the sphere and as long as asked.
pub(super) fn zone_extended_sides(
    patch: &BallPatch,
    poles: [BoxSide; 2],
    asked: &[BoxSide],
    distance: f64,
) -> Result<ExtendedSides> {
    let (c, r) = (patch.centre(), patch.radius());
    let mut cur = patch.net().copy();
    let mut open = None;
    let mut sides = [SideExtension::NotAsked; 4];
    let mut extension = 0.0_f64;
    for (&side, done) in BoxSide::ALL.iter().zip(sides.iter_mut()) {
        if !asked.contains(&side) {
            continue;
        }
        if poles.contains(&side) {
            *done = SideExtension::Collapsed;
            continue;
        }
        let net = cur.gw_nurb().ok_or_else(op_err)?;
        let source = Local::of(net, side)?;
        if !is_zone_net(&source) {
            return Err(no_zone());
        }
        let circles = Circles::of(&source, 0, c)?;
        let open = match open {
            Some(open) => open,
            None => *open.insert(2.0 * PI - whole_turn(&source, &circles, c)?),
        };
        let Some((made, across, bound)) =
            extend_side(net, source, side, &circles, (c, r), open, distance)?
        else {
            *done = SideExtension::Unchanged;
            continue;
        };
        cur = extension_surface(net, &made).ok_or_else(|| refused(ExtendRefusal::NotExact))?;
        extension = extension.max(bound);
        *done = if across.enclosure.upper < distance {
            SideExtension::UpToLimit(across)
        } else {
            SideExtension::Extended(across)
        };
    }
    let on = Implicit::Sphere {
        centre: c,
        radius: r,
    };
    if !lies_on(&cur, &on)? {
        return Err(refused(ExtendRefusal::NotExact));
    }
    Ok(ExtendedSides {
        surface: Surface::from(BallPatch::create(&cur, c, r)?),
        sides,
        source: 0.0,
        extension,
    })
}

/// `net` with one span more past `side`, `source` its rows there: the net, its length across
/// the side and a bound on its distance from the circles' own; `None` where the knots cannot
/// hold so short a span.
fn extend_side(
    net: &Net,
    mut source: Local,
    side: BoxSide,
    circles: &Circles,
    (c, r): (Vec3, f64),
    open: f64,
    distance: f64,
) -> Result<Option<(Net, Across, f64)>> {
    let last = source.rows.first().map_or(0, Vec::len);
    let last = last.checked_sub(1).ok_or_else(op_err)?;
    let end = circles.circle(&source, last, c)?;
    let before = circles.circle(&source, last.checked_sub(2).ok_or_else(op_err)?, c)?;
    let own_turn = angle(before.d, end.d);
    if !(own_turn > LEAST_TURN && open > 0.0) {
        return Err(no_zone());
    }
    let sense = before.d.cross(end.d).dot(circles.normal).signum();
    // the turn from the great circle through the two points, on the way past the side
    let great = circles.q - circles.normal * circles.q.dot(circles.normal);
    let so_far = det::atan2(
        great.cross(end.d).dot(circles.normal) * sense,
        great.dot(end.d),
    );
    let most = (0.5 * open).min(0.5 * (0.5 * PI - so_far));
    if most.is_nan() || most <= 0.0 {
        return Err(refused(ExtendRefusal::WeightVanishes));
    }
    // the circle across the zone's middle, through three points a third of its turn apart
    let third = sense * 2.0 * PI / 3.0;
    let start = circles.middle(&end, 0.0);
    let (x1, x2) = (
        circles.middle(&end, third),
        circles.middle(&end, 2.0 * third),
    );
    let (a, b) = (x1 - start, x2 - start);
    let n = a.cross(b);
    let n2 = n.dot(n);
    if n2.is_nan() || n2 <= 0.0 {
        return Err(no_zone());
    }
    let to_centre = (n.cross(a) * b.dot(b) + b.cross(n) * a.dot(a)) * (0.5 / n2);
    let (centre, n) = (start + to_centre, n * (1.0 / n2.sqrt()));
    let arc = |turn: f64| {
        let (u, v) = (start - centre, circles.middle(&end, sense * turn) - centre);
        let phi = det::atan2(u.cross(v).dot(n), u.dot(v));
        // (a turn too short to tell is no whole circle)
        let phi = if phi < 0.0 && turn > 1e-8 {
            phi + 2.0 * PI
        } else {
            phi.max(0.0)
        };
        to_centre.length() * phi
    };
    let goal = distance.min(r * 0.25 * open);
    let turn = if arc(most) <= goal {
        most
    } else {
        let (mut lo, mut hi) = (0.0, most);
        for _ in 0..BISECTIONS {
            let mid = 0.5 * (lo + hi);
            if arc(mid) < goal {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    };
    let goal = goal.min(arc(most));
    // the new knot span: the source's speed at the side
    let knots = &source.knots;
    let (Some(&to), Some(&from)) = (knots.last(), knots.iter().rev().nth(3)) else {
        return Err(op_err());
    };
    let (half, cos_half) = det::sin_cos(0.5 * turn);
    let span = (to - from) * half / det::sin_cos(0.5 * own_turn).0;
    if span < source.least_step()? {
        return Ok(None);
    }
    // how far the source's end row is from the circle read off it
    let size = c.length() + r;
    let mut off = 0.0_f64;
    for (h, m) in row(&source, last)?
        .iter()
        .zip(circles.row(end.scales, 1.0, end.d, c))
    {
        let d = Vec3::new(h[0] - m[0], h[1] - m[1], h[2] - m[2]);
        off = off.max((d.length() + size * (h[3] - m[3]).abs()) / h[3]);
    }
    let bound = off + gamma(64) * size;
    let middle = circles.row(
        end.scales,
        cos_half,
        circles.turned(end.d, sense * 0.5 * turn),
        c,
    );
    let far = circles.row(end.scales, 1.0, circles.turned(end.d, sense * turn), c);
    for ((kept, m), f) in source.rows.iter_mut().zip(middle).zip(far) {
        if !(m[3] > 0.0 && f[3] > 0.0) {
            return Err(refused(ExtendRefusal::WeightVanishes));
        }
        kept.extend([m, f]);
    }
    source.knots.pop();
    source.knots.extend([to + span; 3]);
    if !source.is_finite() {
        return Err(refused(ExtendRefusal::NotExact));
    }
    let made = source.surface(side)?;
    if !keeps(net, &made, side)? {
        return Err(SolidError::port_invariant(
            OP,
            "the extension moved the source's net",
        ));
    }
    let (length, rounding) = (arc(turn), gamma(64) * size + 4.0 * bound);
    let across = Across {
        enclosure: Bracket {
            lower: (length - rounding).max(0.0),
            upper: length + rounding,
        },
        truncation: 0.0,
        rounding,
        converged: true,
        resolution: 0.0,
    };
    if !exact(&across, bound, goal) {
        return Err(refused(ExtendRefusal::NotExact));
    }
    Ok(Some((made, across, bound)))
}
