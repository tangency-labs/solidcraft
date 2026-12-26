//! Whether curves keep clear of a surface, proved all along them (not upstream).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`clear_of_surface`] | none |
//!
//! No point of a curve is looked at alone (`docs/definitions-and-certificates.md` §7, rule 6). A
//! curve is cut into rational Bézier pieces, each inside the hull of its control points, so inside
//! the ball about the middle of their box through the farthest of them. A piece is clear where the
//! surface is proved to be farther from that middle than the ball's radius and the gap together;
//! where it isn't, it is halved.
//!
//! How far the surface is from a point, at the least:
//! - a plane, cylinder, cone, sphere or torus by its closed form ([`Implicit::distance`], the whole
//!   surface), less what that can be off by ([`Wall::least`]). A cone's is that of the line a
//!   generator lies on, past its apex too, so no more than the cone's own; a torus's is the lesser of
//!   its two circles in the point's half plane, which one that crosses its axis needs;
//! - a spline by [`BezierPatches::distance_lower_bound`], over its whole net.
//!
//! An answer of [`Clearance::Near`] is no proof that a curve does come near: it may have run out of
//! halvings ([`DEPTH`]) or of points to ask ([`MOST_ASKED`]). [`Clearance::Clear`] is one that it
//! doesn't.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pieces wait on a stack.

use crate::blend::blend_corner::on_face::{bezier_spans, pieces_rounding, Clearance, Hom, Piece};
use crate::curve::curve::CurveKind;
use crate::curve::from_parameters::EdgeCurve;
use crate::error::{Result, SolidError};
use crate::eval::query::split_at;
use crate::eval::{Frame, Surface as Record};
use crate::geom::certified::unit;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::surface::distance_bound::{measurable, BezierPatches};
use crate::surface::from_parameters::from_parameters;
use crate::surface::implicit::Implicit;

const OP: &str = "query::curve_clear::clear_of_surface";

/// The most points the surface's distance is asked from, over all the curves. A curve that crosses
/// needs some tens; one that runs beside the surface at a thousandth of its length, some thousands.
pub const MOST_ASKED: usize = 4096;

/// How far off unit and square a frame's axes may be for its surface to be read by its closed form.
const FRAME_OFF: f64 = 1e-6;

/// A box in space, by its least and its greatest corner.
pub type Bounds = [Point3; 2];

/// Whether every point of `curves` inside the box `within` is farther than `gap` from the surface
/// `surface` over `domain` (see the module notes): [`Clearance::Clear`] only where that is proved.
/// The whole of a plane, cylinder, cone, sphere or torus counts, whatever `domain` is, and the whole
/// net of a spline. `None` where a curve has no rational Bézier form to bound it by, or the surface is
/// of another kind (a ball patch, a placed revolution). The curves are as
/// [`crate::curve::from_parameters::from_parameters`] makes them.
///
/// # Errors
/// `InvalidInput` for a gap that is not positive and finite; those of the surface, of the curves'
/// decomposition into Bézier pieces and of [`BezierPatches::distance_lower_bound`]; a cancellation.
pub fn clear_of_surface(
    k: &Kernel,
    curves: &[EdgeCurve],
    surface: &Record,
    domain: [[f64; 2]; 2],
    within: &Bounds,
    gap: f64,
) -> Result<Option<Clearance>> {
    if !(gap.is_finite() && gap > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the gap is not positive and finite",
        ));
    }
    let mut asked = 0usize;
    let mut stack: Vec<(Piece, f64)> = Vec::new();
    for curve in curves {
        let Some((pieces, off)) = pieces(k, curve)? else {
            return Ok(None);
        };
        for piece in &pieces {
            let Some(piece) = Piece::new(piece) else {
                return Ok(None);
            };
            stack.push((piece, off));
        }
    }
    let Some(wall) = Wall::of(k, surface, domain)? else {
        return Ok(None);
    };
    while let Some((piece, off)) = stack.pop() {
        k.check_cancelled(OP)?;
        let Some(ball) = Ball::of(&piece, off) else {
            return Ok(None);
        };
        if ball.outside(within) {
            continue;
        }
        if asked == MOST_ASKED {
            return Ok(Some(Clearance::Near));
        }
        asked += 1;
        let want = (ball.radius + gap) * (1.0 + gamma(2));
        if wall.least(ball.middle, want)? > want {
            continue;
        }
        // A piece no longer than the gap that isn't clear is as good as in it.
        if piece.depth == 0 || ball.radius <= gap {
            return Ok(Some(Clearance::Near));
        }
        let (left, right) = piece.halves();
        stack.push((right, off));
        stack.push((left, off));
    }
    Ok(Some(Clearance::Clear))
}

/// The rational Bézier pieces of `c` over its interval, and how far one of their points can be from
/// the exact one before the piece is halved ([`Piece::new`] counts the halving). A conic from
/// [`crate::curve::from_parameters::from_parameters`] has its B-spline over its interval alone, at its
/// own parameter, so it is taken whole.
fn pieces(k: &Kernel, c: &EdgeCurve) -> Result<Option<(Vec<Vec<Hom>>, f64)>> {
    let (from, to) = (c.interval.min(), c.interval.max());
    let conic = match c.curve.kind() {
        CurveKind::Line(_) => {
            let ends = [from, to].map(|t| c.curve.evaluate_point(k, t));
            let [p, q] = ends;
            let (p, q) = (p?, q?);
            // an end is a start and a product, each a rounding or two
            let size = p.length().max(q.length());
            let line = vec![[p.x, p.y, p.z, 1.0], [q.x, q.y, q.z, 1.0]];
            return Ok(Some((vec![line], 2.0 * gamma(8) * size)));
        }
        CurveKind::Ellipse(_) => true,
        _ => false,
    };
    let (Some(spans), Some(off)) = (bezier_spans(k, &c.curve)?, pieces_rounding(k, &c.curve)?)
    else {
        return Ok(None);
    };
    let (mut out, mut cut_off) = (Vec::new(), 0.0f64);
    for ([a, b], mut piece) in spans {
        if !conic {
            let (lo, hi) = (a.max(from), b.min(to));
            if lo >= hi {
                continue;
            }
            if hi < b {
                piece = split_at(&piece, (hi - a) / (b - a)).0;
            }
            if lo > a {
                piece = split_at(&piece, (lo - a) / (hi - a)).1;
            }
            // Two cuts, each `degree` levels of a convex combination: the share's three roundings
            // and the combination's four.
            let most = piece.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
            let least = piece.iter().fold(f64::INFINITY, |m, h| m.min(h[3]));
            let levels = piece.len().saturating_mul(16);
            cut_off = cut_off.max(4.0 * gamma(levels) * most / least * (1.0 + most / least));
        }
        out.push(piece);
    }
    let off = off + cut_off;
    Ok((!out.is_empty() && off.is_finite()).then_some((out, off)))
}

/// A ball that holds a piece of a curve, and the piece's box.
struct Ball {
    middle: Point3,
    radius: f64,
    hold: Bounds,
}

impl Ball {
    /// About the middle of the box of the piece's control points, `off` more than what the piece
    /// itself counts. `None` where a point is not finite.
    fn of(piece: &Piece, off: f64) -> Option<Self> {
        let points = piece.euclidean()?;
        let first = *points.first()?;
        let (mut lo, mut hi) = (first, first);
        for p in &points {
            lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        let middle = (lo + hi) * 0.5;
        let far = points
            .iter()
            .fold(0.0f64, |m, p| m.max((*p - middle).length()));
        let room = piece.rounding + off;
        let radius = (far + room) * (1.0 + gamma(8));
        let pad = Vec3::new(room, room, room);
        let finite = |p: Vec3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
        (radius.is_finite() && finite(lo) && finite(hi)).then_some(Self {
            middle,
            radius,
            hold: [lo - pad, hi + pad],
        })
    }

    /// Whether the piece lies outside `within`: an end of the box a rounding inside counts as in it.
    fn outside(&self, [lo, hi]: &Bounds) -> bool {
        let [a, b] = self.hold;
        let slack = |x: f64, y: f64| gamma(2) * (x.abs() + y.abs());
        let past = |x: f64, y: f64| x > y + slack(x, y);
        past(a.x, hi.x)
            || past(a.y, hi.y)
            || past(a.z, hi.z)
            || past(lo.x, b.x)
            || past(lo.y, b.y)
            || past(lo.z, b.z)
    }
}

/// The surface, ready to be asked how far it is at the least.
enum Wall {
    /// By its closed form, with the size of its numbers, the tangent of its slope and how far a
    /// component of its axis or normal can be off.
    Closed {
        form: Implicit,
        size: f64,
        slope: f64,
        tilt: f64,
    },
    Net(BezierPatches),
}

impl Wall {
    fn of(k: &Kernel, surface: &Record, domain: [[f64; 2]; 2]) -> Result<Option<Self>> {
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let axis = |f: &Frame| v(f.x_axis).cross(v(f.y_axis));
        // How far off unit and square a frame's axes are, and so its third, a component each.
        let skew = |f: &Frame| {
            let (x, y) = (v(f.x_axis), v(f.y_axis));
            let unit_off = |a: Vec3| (a.length() - 1.0).abs();
            let off = unit_off(x).max(unit_off(y)).max(x.dot(y).abs());
            (off <= FRAME_OFF).then_some(4.0 * off + gamma(8))
        };
        let closed = |form: Implicit, size: f64, slope: f64, tilt: f64| {
            let finite = size.is_finite() && slope.is_finite() && tilt.is_finite();
            finite.then_some(Self::Closed {
                form,
                size,
                slope,
                tilt,
            })
        };
        // `off`: how far off a component of `along` and `up` can be.
        let plane = |origin: Vec3, along: Vec3, up: Vec3, off: f64| {
            let square = along.cross(up);
            let normal = unit(square)?;
            let (a, b) = (along.length(), up.length());
            let cross_off = 4.0 * (off * (a + b + off) + gamma(3) * a * b);
            let tilt = 4.0 * cross_off / square.length() + gamma(8);
            closed(
                Implicit::Plane { origin, normal },
                origin.length(),
                0.0,
                tilt,
            )
        };
        let about = |frame: &Frame, radius: f64, slope: f64| {
            let origin = v(frame.origin);
            let form = Implicit::Cone {
                origin,
                axis: axis(frame),
                radius,
                tan_angle: slope,
            };
            closed(
                form,
                origin.length() + radius.abs(),
                slope.abs(),
                skew(frame)?,
            )
        };
        Ok(match surface {
            Record::Plane {
                origin,
                u_axis,
                v_axis,
            } => plane(v(*origin), v(*u_axis), v(*v_axis), 0.0),
            Record::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => {
                let (o, a, b) = (v(*origin), v(*u_point), v(*v_point));
                let off = gamma(1) * (o.length() + a.length() + b.length());
                plane(o, a - o, b - o, off)
            }
            Record::Cylinder { frame, radius } => about(frame, *radius, 0.0),
            Record::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => about(frame, *radius_at_origin, det::tan(*half_angle)),
            Record::Sphere { frame, radius } => {
                let centre = v(frame.origin);
                let form = Implicit::Sphere {
                    centre,
                    radius: *radius,
                };
                skew(frame).and_then(|tilt| closed(form, centre.length() + radius.abs(), 0.0, tilt))
            }
            Record::Torus {
                frame,
                major_radius,
                minor_radius,
                ..
            } => {
                let centre = v(frame.origin);
                let form = Implicit::Torus {
                    centre,
                    axis: axis(frame),
                    major: *major_radius,
                    minor: *minor_radius,
                };
                let size = centre.length() + major_radius.abs() + minor_radius.abs();
                skew(frame).and_then(|tilt| closed(form, size, 0.0, tilt))
            }
            Record::Spline { .. } | Record::RationalSpline { .. } => {
                let (net, _) = from_parameters(k, surface, domain)?;
                if measurable(k, &net)? {
                    Some(Self::Net(BezierPatches::of(k, &net)?))
                } else {
                    None
                }
            }
            _ => None,
        })
    }

    /// A distance no point of the surface is nearer to `p` than; one of `want` is enough.
    ///
    /// A closed form's is what it computes less what that can be off by. With `S` the sizes of `p` and
    /// of the surface's numbers together, every length in it is at most `2 S`, a cone's times
    /// `1 + |t|`. Its operations are under 64, so rounding takes `gamma_64` of that; an axis or a
    /// normal off by `e` a component turns by at most `2 e`, and moves a height, and the radius beside
    /// it, by that share of the length.
    fn least(&self, p: Point3, want: f64) -> Result<f64> {
        let (form, size, slope, tilt) = match self {
            Self::Net(patches) => return patches.distance_lower_bound(None, p, want),
            Self::Closed {
                form,
                size,
                slope,
                tilt,
            } => (form, *size, *slope, *tilt),
        };
        let mut far = form.distance(p);
        if let Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } = *form
        {
            let other = Implicit::Torus {
                centre,
                axis,
                major: -major,
                minor,
            };
            far = far.min(other.distance(p));
        }
        let off = 2.0 * (p.length() + size) * (1.0 + slope) * (gamma(64) + 4.0 * tilt);
        Ok(far - off)
    }
}

#[cfg(test)]
mod tests;
