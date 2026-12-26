//! Whether a ruling lies on a face beside the edge it leaves ([`ruling_copies_face`]): a strip
//! all of whose rulings do is a copy of the face, not an extension of it.
//!
//! - The ruling is read against the face at points of it ([`super::ruling_on_face`]), each where
//!   it drops square onto the surface ([`face_beside`]). A point that has left the face settles
//!   it.
//! - Points that all agree prove nothing of what lies between them, except on a plane or a
//!   quadric, whose equation along a line is a polynomial of degree 2 at most. A torus holds no
//!   straight line. On a spline or a surface of revolution the face between two feet is enclosed
//!   by control points: with all of them within the tolerance of a plane through the ruling, and
//!   the sides of the piece enclosed clear of it so that its feet cannot leave that piece, no part
//!   of the face under it rises or falls away. A stretch not proved so is halved and read again,
//!   and one still not proved when no longer than the first read is out counts as left: what is
//!   not proved a copy is none.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use super::{ruling_on_face, FaceBeside};
use crate::blend::fillet_section::interval::{round_down, round_up};
use crate::eval::normal_section::normal_section;
use crate::eval::query::bezier_spans;
use crate::eval::spline::{affine, linear};
use crate::eval::vec::VecExt;
use crate::eval::{uv, EvalSurface, SurfaceEval};
use crate::geom::vector3d::Vec3;
use crate::math::det;
use crate::nurbs::math::gamma;

/// The most points of a ruling [`ruling_copies_face`] reads. Past it the ruling is not proved to
/// lie on the face.
pub const MOST_READS: usize = 1024;

/// The part of the stretch between two feet that the piece of surface enclosed reaches past them
/// each way (twice [`Look::within`] at least), so the feet of the points between them, on a curved line of parameters, are in it.
const PAST: f64 = 1.0 / 16.0;

/// How thick a side of that piece is, as a part of the parameter range.
const SIDE: f64 = 1e-9;

/// The most half turn (radians) between two feet on a surface of revolution that is enclosed
/// whole.
const MOST_HALF_TURN: f64 = 1.0;

/// How a ruling is read against a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How far out the first point is read, and the shortest stretch looked at: more than
    /// `within`, or the edge itself would be beside the face for a ruling that leaves it.
    pub clear: f64,
    /// How far sideways a point may lie from its foot, and the foot from the trimmed face.
    pub within: f64,
    /// How far out the face, to second order, is compared with the ruling.
    pub reach: f64,
    /// How far they may part by `reach` (past it, by the same angle).
    pub tol: f64,
}

/// A ruling's point dropped square onto a surface.
#[derive(Clone, Copy, Debug)]
struct Foot {
    uv: [f64; 2],
    at: Vec3,
    normal: Vec3,
    /// The gradients of the two parameters along the surface.
    climb: [Vec3; 2],
    face: FaceBeside,
}

/// The foot on `surface` of the point `q` of a ruling along the unit `along`, `q` sideways of it
/// no more than `within`, and the surface's reading there. The curvature is 0 where it can't be
/// read or the ruling runs along the normal: its height and slope still count. `None` where `q`
/// has no foot, or the surface no normal there.
fn face_beside(surface: &SurfaceEval, q: Vec3, along: Vec3, within: f64) -> Option<Foot> {
    let uv = surface.project(q, None, f64::INFINITY)?;
    surface.is_foot(uv, q, within)?.then_some(())?;
    let (at, su, sv) = surface.derivs(uv[0], uv[1])?;
    let square = su.cross(sv);
    let normal = square.normalized()?;
    let climb = [sv.cross(square), square.cross(su)].map(|v| v / square.len2());
    let slope = along.dot(normal);
    let bend = |t: Vec3| normal_section(&surface.partials(uv[0], uv[1])?, normal, t);
    let curvature = (along - normal * slope)
        .normalized()
        .and_then(bend)
        .map_or(0.0, |s| s.curvature);
    let height = (q - at).dot(normal);
    let face = FaceBeside {
        height,
        slope,
        curvature,
    };
    Some(Foot {
        uv,
        at,
        normal,
        climb,
        face,
    })
}

/// Whether the ruling from `p` along the unit `along`, `length` long, lies on the face of
/// `surface` that `on_face` says a point of it is on (as the face is trimmed), wherever it is
/// beside it. `Some(false)`: it leaves the face, or is not proved to stay on it; `Some(true)`: it
/// is a copy of a line of it; `None`: no point read is beside the face.
///
/// Where the face ends, or has a hole, between two points read, the end is found within
/// `look.clear`. A stretch with both its ends off the face is taken as off it. Nearer the edge
/// than `look.clear` nothing is read, nor past it for a `length` of 0 (not known): there the
/// first point alone answers.
///
/// # Errors
/// Those of `on_face`.
pub fn ruling_copies_face<E>(
    surface: &SurfaceEval,
    [p, along]: [Vec3; 2],
    length: f64,
    look: &Look,
    mut on_face: impl FnMut(Vec3) -> Result<bool, E>,
) -> Result<Option<bool>, E> {
    let &Look {
        clear,
        within,
        reach,
        tol,
    } = look;
    let mut foot = |s: f64| -> Result<Option<Foot>, E> {
        match face_beside(surface, p + along * s, along, within) {
            Some(f) if on_face(f.at)? => Ok(Some(f)),
            _ => Ok(None),
        }
    };
    let mut read: Vec<(f64, Option<Foot>)> = Vec::new();
    let on = ruling_on_face(clear, length, [reach, tol], |s| {
        let f = foot(s)?;
        read.push((s, f));
        Ok(f.map(|f| f.face))
    })?;
    if on != Some(true) {
        return Ok(on);
    }
    match surface {
        SurfaceEval::Eval(EvalSurface::Plane { .. }, _)
        | SurfaceEval::Cylinder { .. }
        | SurfaceEval::Cone { .. }
        | SurfaceEval::Sphere { .. } => return Ok(on),
        SurfaceEval::Torus { .. } => return Ok(Some(false)),
        SurfaceEval::Eval(..) => {}
    }
    read.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reads = read.len();
    let mut open: Vec<[(f64, Option<Foot>); 2]> = read
        .iter()
        .zip(read.iter().skip(1))
        .map(|(a, b)| [*a, *b])
        .collect();
    while let Some([a, b]) = open.pop() {
        let off = |s: f64| tol * (s / reach).max(1.0);
        match (a.1, b.1) {
            (None, None) => continue,
            (Some(f), Some(g)) => {
                if lies_between(surface, [&f, &g], along, off(b.0), within) {
                    continue;
                }
                if b.0 - a.0 <= clear {
                    return Ok(Some(false));
                }
            }
            _ if b.0 - a.0 <= clear => continue,
            _ => {}
        }
        reads += 1;
        let s = 0.5 * (a.0 + b.0);
        let middle = foot(s)?;
        let leaves = |f: Foot| f.face.height.abs() > off(s) || f.face.parts(reach, tol);
        if reads > MOST_READS || middle.is_some_and(leaves) {
            return Ok(Some(false));
        }
        open.push([a, (s, middle)]);
        open.push([(s, middle), b]);
    }
    Ok(on)
}

/// Whether `surface` lies within `tol` of a plane through a ruling along the unit `along`, all the
/// way between the feet `f` and `g` of two of its points (themselves `within` of them), proved on
/// control points:
///
/// - Every control point of the piece over a box of parameters, the two feet's widened by
///   [`PAST`], is that near the plane through the ruling square to the normal at `f` (made square
///   to `along`).
/// - The feet of the points between start in that box and move with the point, so they could leave
///   it only through a side. Each side, but for those where the surface ends, lies wholly farther
///   out than both feet, by more than `within`.
///
/// The bounds hold their own rounding ([`extent`]). That of the ruling's points, of their heights
/// and of the plane's normal, at most 32 operations on their coordinates, is taken off both tests.
fn lies_between(
    surface: &SurfaceEval,
    [f, g]: [&Foot; 2],
    along: Vec3,
    tol: f64,
    within: f64,
) -> bool {
    let SurfaceEval::Eval(form, _) = surface else {
        return false;
    };
    let Some(normal) = (f.normal - along * f.normal.dot(along)).normalized() else {
        return false;
    };
    let domain = surface.domain();
    let past = ((g.at - f.at).len() * PAST).max(2.0 * within);
    let ways: [Option<Way>; 2] = [0usize, 1].map(|d| {
        let range = domain.range.get(d).copied().flatten()?;
        let period = domain.period.get(d).copied().flatten();
        let (a, b) = (*f.uv.get(d)?, *g.uv.get(d)?);
        Way::new([a, b], range, period, past * f.climb.get(d)?.len())
    });
    let [Some(u), Some(v)] = ways else {
        return false;
    };
    let height = f.face.height;
    let rounding = gamma(32) * (sum(f.at) + sum(g.at) + height.abs() + within);
    let room = tol - rounding;
    let flat = |[from, to]: [f64; 2]| from >= height - room && to <= height + room;
    if !extent(form, &u.parts(), &v.parts(), f.at, normal).is_some_and(flat) {
        return false;
    }
    // Whether the sides across `way`, the first parameter's or the second's, are clear.
    let clear = |way: &Way, climb: Vec3, first: bool| {
        let Some(out) = climb.normalized() else {
            return false;
        };
        way.sides().iter().zip([-out, out]).all(|(side, out)| {
            let Some(side) = side else { return true };
            let farthest = (g.at - f.at).dot(out).max(0.0) + within + rounding;
            let side = way.split(*side);
            let bounds = if first {
                extent(form, &side, &v.parts(), f.at, out)
            } else {
                extent(form, &u.parts(), &side, f.at, out)
            };
            bounds.is_some_and(|[from, _]| from > farthest)
        })
    };
    let [cu, cv] = f.climb;
    clear(&u, cu, true) && clear(&v, cv, false)
}

/// A stretch of one parameter of a surface, which may run over the seam of a periodic one.
struct Way {
    from: f64,
    to: f64,
    range: (f64, f64),
    period: Option<f64>,
}

impl Way {
    /// From `a` to `b`, the short way round, and `past` more at each end; `None` where that is a
    /// whole turn or more.
    fn new([a, b]: [f64; 2], range: (f64, f64), period: Option<f64>, past: f64) -> Option<Way> {
        let b = uv::unwrap(b, a, period);
        let past = past.max(4.0 * SIDE * (range.1 - range.0));
        let (from, to) = (a.min(b) - past, a.max(b) + past);
        let whole = period.is_some_and(|p| to - from >= p);
        (!whole && from.is_finite() && to.is_finite()).then_some(Way {
            from,
            to,
            range,
            period,
        })
    }

    /// The parts of `[from, to]` in the range, each turn of a periodic one brought back to it.
    fn split(&self, [from, to]: [f64; 2]) -> Vec<[f64; 2]> {
        let (lo, hi) = self.range;
        let turns = self.period.map_or_else(|| vec![0.0], |p| vec![-p, 0.0, p]);
        turns
            .iter()
            .map(|t| [(from + t).max(lo), (to + t).min(hi)])
            .filter(|[from, to]| from < to)
            .collect()
    }

    /// All of it, as [`Way::split`] gives it.
    fn parts(&self) -> Vec<[f64; 2]> {
        self.split([self.from, self.to])
    }

    /// Its two ends, [`SIDE`] thick; `None` for one past the end of the surface. A range shorter
    /// than its period ends too.
    fn sides(&self) -> [Option<[f64; 2]>; 2] {
        let (lo, hi) = self.range;
        let thick = SIDE * (hi - lo);
        let ends = [[self.from, self.from + thick], [self.to - thick, self.to]];
        ends.map(|end| (!self.split(end).is_empty()).then_some(end))
    }
}

/// Bounds of `dir · (S − q)` over the boxes `us` × `vs` of `form`'s parameters, `dir` a unit, from
/// its control points, their rounding included ([`Cut`]). `None` where they can't be read, or for
/// no box.
///
/// The control points are moved to `q`, or to a turned profile's own origin, before they are cut,
/// so only the move itself rounds by where they are stored.
fn extent(
    form: &EvalSurface,
    us: &[[f64; 2]],
    vs: &[[f64; 2]],
    q: Vec3,
    dir: Vec3,
) -> Option<[f64; 2]> {
    let mut bounds: Option<[f64; 2]> = None;
    let mut add = |at: f64, by: f64| {
        let [from, to] = bounds.unwrap_or([f64::INFINITY, f64::NEG_INFINITY]);
        bounds = Some([from.min(round_down(at - by)), to.max(round_up(at + by))]);
        (at.is_finite() && by.is_finite()).then_some(())
    };
    for u in us {
        for v in vs {
            match form {
                EvalSurface::Plane { .. } => return None,
                EvalSurface::Nurbs(n) => {
                    let net = Cut::moved(n.ctrl(), q);
                    let cut = patch(n.knots(), n.count(), &net, [*u, *v])?;
                    for c in &cut.points {
                        let (at, by) = cut.point(c)?;
                        // The dot product, 5 operations.
                        let by = 2.0 * by + gamma(8) * sum(at);
                        add(at.dot(dir), by)?;
                    }
                }
                EvalSurface::Revolved {
                    profile,
                    origin,
                    axis,
                    transform,
                    swap,
                } => {
                    let (t, [from, to]) = if *swap { (*v, *u) } else { (*u, *v) };
                    let half = 0.5 * (to - from);
                    if half.is_nan() || half > MOST_HALF_TURN {
                        return None;
                    }
                    let (sin, cos) = det::sin_cos(0.5 * (from + to));
                    let (aside, near) = det::sin_cos(half);
                    let cut = Cut::moved(profile.ctrl(), *origin).over(profile.knots(), t)?;
                    // The origin's place, sized on where the three are stored.
                    let base = affine(transform, *origin) - q;
                    let [size, shift] = sizes(transform);
                    let stored = gamma(16) * (size * sum(*origin) + shift + sum(q));
                    // An angle rounds by a part of itself, its sine and cosine by that and an ulp.
                    let angles = 1.0 + from.abs() + to.abs();
                    // At every angle a point of the piece is a mean of the profile's control points
                    // turned that far. Turned by d from the middle angle, one at r from the axis
                    // moves by r (cos d − 1) outward and r sin d along the turn.
                    for c in &cut.points {
                        let (from_axis, off) = cut.point(c)?;
                        let up = *axis * from_axis.dot(*axis);
                        let radial = from_axis - up;
                        let out = radial * cos + axis.cross(radial) * sin;
                        let at = linear(transform, up + out).dot(dir) + base.dot(dir);
                        let [out, turn] =
                            [out, axis.cross(out)].map(|w| linear(transform, w).dot(dir));
                        let moved = (1.0 - near) * out.abs() + aside * turn.abs();
                        // Its own error through three maps of length 1 at most (it, and the two
                        // moves), and under 64 operations on it, the angles' among them.
                        let by = size * (6.0 * off + gamma(64) * angles * sum(from_axis));
                        add(at, moved + by + stored)?;
                    }
                }
            }
        }
    }
    bounds
}

/// The sum of the sizes of a vector's coordinates: no less than its length.
fn sum(v: Vec3) -> f64 {
    v.x.abs() + v.y.abs() + v.z.abs()
}

/// The sums of the sizes of `m`'s linear entries, which it lengthens no vector by more than, and
/// of its shift's.
fn sizes(m: &[[f64; 4]; 3]) -> [f64; 2] {
    let sizes = |of: fn(&[f64; 4]) -> f64| m.iter().map(of).sum();
    [
        sizes(|[x, y, z, _]| x.abs() + y.abs() + z.abs()),
        sizes(|[_, _, _, shift]| shift.abs()),
    ]
}

/// Homogeneous control points `(w x, w y, w z, w)` with what they may be off by.
struct Cut {
    points: Vec<[f64; 4]>,
    /// The error of each of their first three coordinates, at most.
    off: f64,
    /// The error of each weight, at most.
    weight_off: f64,
}

impl Cut {
    /// The control points `ctrl` seen from `q`: `w x − w q`, a product and a difference.
    fn moved(ctrl: &[[f64; 4]], q: Vec3) -> Cut {
        let points = ctrl
            .iter()
            .map(|[x, y, z, w]| [x - w * q.x, y - w * q.y, z - w * q.z, *w]);
        let stored = |[x, y, z, w]: &[f64; 4]| {
            let place = x.abs().max(y.abs()).max(z.abs());
            place + w.abs() * sum(q)
        };
        Cut {
            points: points.collect(),
            off: gamma(4) * ctrl.iter().map(stored).fold(0.0, f64::max),
            weight_off: 0.0,
        }
    }

    /// The Bézier control points over `range` of the spline on `knots` with these control points.
    /// `None` where it is no such spline, a weight is not positive, or `range` misses it.
    ///
    /// Cutting inserts knots: each insertion replaces a point by a mean of two, at most 14
    /// roundings of the larger one and 5 more on the error they carry. No point goes through
    /// more of them than the degree at each end and at each knot between two pieces.
    fn over(&self, knots: &[f64], range: [f64; 2]) -> Option<Cut> {
        let spans = bezier_spans(knots, &self.points, range)?;
        let degree = knots.len().checked_sub(self.points.len() + 1)?;
        let rounding = gamma(20 * degree * (spans.len() + 2));
        let largest = |of: fn(&[f64; 4]) -> f64| self.points.iter().map(of).fold(0.0, f64::max);
        let place = largest(|[x, y, z, _]| x.abs().max(y.abs()).max(z.abs()));
        let weight = largest(|[_, _, _, w]| w.abs());
        let grown = 1.0 + rounding;
        (!spans.is_empty()).then(|| Cut {
            points: spans.into_iter().flat_map(|(_, c)| c).collect(),
            off: grown * self.off + rounding * place,
            weight_off: grown * self.weight_off + rounding * weight,
        })
    }

    /// The point of `c`, one of these, and how far it may be off, as a length. `None` where its
    /// weight may be 0.
    fn point(&self, c: &[f64; 4]) -> Option<(Vec3, f64)> {
        let [x, y, z, w] = *c;
        let least = w - self.weight_off;
        let at = Vec3::new(x / w, y / w, z / w);
        // Each coordinate, `(x + a) / (w + b) − x / w`; the division rounds once.
        let off = (2.0 * self.off + sum(at) * self.weight_off) / least + gamma(4) * sum(at);
        (least > 0.0).then_some((at, off))
    }
}

/// The Bézier control points of the part over the box `u` × `v` of the tensor spline on `knots`
/// with `net`, `across` × `along` control points (u fastest): cut along v, column by column, then
/// along u. `None` where it is no such spline, or a weight is not positive.
fn patch(
    knots: &[Vec<f64>; 2],
    [across, along]: [usize; 2],
    net: &Cut,
    [u, v]: [[f64; 2]; 2],
) -> Option<Cut> {
    let [ku, kv] = knots;
    let part = |points: Option<Vec<[f64; 4]>>, off: f64, weight_off: f64| {
        Some(Cut {
            points: points?,
            off,
            weight_off,
        })
    };
    let columns: Vec<Cut> = (0..across)
        .map(|i| {
            let column = (0..along).map(|j| net.points.get(j * across + i).copied());
            part(column.collect(), net.off, net.weight_off)?.over(kv, v)
        })
        .collect::<Option<_>>()?;
    let most = |of: fn(&Cut) -> f64| columns.iter().map(of).fold(0.0, f64::max);
    let (off, weight_off) = (most(|c| c.off), most(|c| c.weight_off));
    let mut out = Cut {
        points: Vec::new(),
        off: 0.0,
        weight_off: 0.0,
    };
    for k in 0..columns.first()?.points.len() {
        let row = columns.iter().map(|c| c.points.get(k).copied());
        let row = part(row.collect(), off, weight_off)?.over(ku, u)?;
        out.points.extend(row.points);
        out.off = out.off.max(row.off);
        out.weight_off = out.weight_off.max(row.weight_off);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{Axes, Domain, EvalCurve};

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);
    /// Off a body of size 50.
    const LOOK: Look = Look {
        clear: 0.004,
        within: 5e-4,
        reach: 2.5,
        tol: 5e-4,
    };

    fn copies(surface: &SurfaceEval, from: Vec3, along: Vec3, length: f64) -> Option<bool> {
        ruling_copies_face(surface, [from, along], length, &LOOK, |_| Ok::<_, ()>(true)).unwrap()
    }

    /// A wall over y 0…20 whose section is the clamped spline of `degree` on `knots` through the
    /// control points `(s, z)`, s along x: v runs along x.
    fn wall(degree: usize, knots: &[f64], section: &[[f64; 2]]) -> SurfaceEval {
        let row = |[s, z]: &[f64; 2]| [[*s, 0.0, *z, 1.0], [*s, 20.0, *z, 1.0]];
        let form = EvalSurface::nurbs(
            [1, degree],
            [vec![0.0, 0.0, 1.0, 1.0], knots.to_vec()],
            [2, section.len()],
            section.iter().flat_map(row).collect(),
        );
        let domain = uv::domain(&form);
        SurfaceEval::Eval(form, domain)
    }

    /// A cubic wall on knots every quarter from 0 to 8, its control points at the Greville points,
    /// so x is the parameter itself, all at z = 0 but those `lifted` gives.
    fn cubic(lifted: impl Fn(usize) -> f64) -> SurfaceEval {
        let inner = (0..=32).map(|k| f64::from(k) * 0.25);
        let knots: Vec<f64> = [0.0; 3].into_iter().chain(inner).chain([8.0; 3]).collect();
        let section: Vec<[f64; 2]> = (0..knots.len() - 4)
            .map(|i| {
                [
                    (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0,
                    lifted(i),
                ]
            })
            .collect();
        wall(3, &knots, &section)
    }

    /// A cylinder of radius 20 about y and the ruling along x touching it at (0, 0, 20). At s out
    /// the foot is at 20 · (s, 0, 20) / l, l = √(400 + s²): the height l − 20, the slope s / l,
    /// and the section across the axis bends 1/20 toward the axis, against the height. On a plane
    /// and square to it: the slope 1, no bend.
    #[test]
    fn a_face_is_read_at_the_foot_of_a_rulings_point() {
        let can = can();
        for s in [0.1, 3.0, 15.0] {
            let q = Vec3::new(s, 0.0, 20.0);
            let Foot { at, face, .. } = face_beside(&can, q, X, 1e-6).unwrap();
            let l = q.length();
            assert!((at - q * (20.0 / l)).length() < 1e-12, "{at:?}");
            assert!((face.height.abs() - (l - 20.0)).abs() < 1e-12, "{face:?}");
            assert!((face.slope.abs() - s / l).abs() < 1e-12, "{face:?}");
            assert!((face.curvature.abs() - 0.05).abs() < 1e-12, "{face:?}");
            assert!(face.height * face.slope > 0.0 && face.height * face.curvature < 0.0);
        }
        let Foot { at, face, .. } =
            face_beside(&flat(), Vec3::new(0.2, 0.3, 4.0), Z, 1e-6).unwrap();
        assert_eq!(at, Vec3::new(0.2, 0.3, 0.0));
        assert_eq!((face.height, face.slope, face.curvature), (4.0, 1.0, 0.0));
    }

    fn can() -> SurfaceEval {
        SurfaceEval::Cylinder {
            axes: Axes {
                o: Vec3::ZERO,
                x: Z,
                y: X,
                z: Y,
            },
            radius: 20.0,
        }
    }

    fn flat() -> SurfaceEval {
        let form = EvalSurface::Plane {
            origin: Vec3::ZERO,
            du: X,
            dv: Y,
        };
        let domain: Domain = uv::domain(&form);
        SurfaceEval::Eval(form, domain)
    }

    /// Along a plane and along a cylinder's axis a ruling is a copy whatever its length; across
    /// the axis, or 0.5° off the plane (0.022 at 2.5 out), it is none. On a torus no line lies.
    #[test]
    fn a_ruling_copies_a_plane_and_a_cylinders_line() {
        let top = Vec3::new(0.0, 0.0, 20.0);
        for length in [0.0, 0.1, 15.0, 1000.0] {
            assert_eq!(copies(&flat(), Vec3::ZERO, X, length), Some(true));
            assert_eq!(copies(&can(), top, Y, length), Some(true));
            assert_eq!(copies(&can(), top, X, length), Some(false));
            let turned = Vec3::new(det::sqrt(1.0 - 0.0087 * 0.0087), 0.0, 0.0087);
            assert_eq!(copies(&flat(), Vec3::ZERO, turned, length), Some(false));
        }
        let ring = SurfaceEval::Torus {
            axes: Axes {
                o: Vec3::ZERO,
                x: X,
                y: Y,
                z: Z,
            },
            major: 1e6,
            minor: 5.0,
            tube: 0.0,
        };
        assert_eq!(copies(&ring, Vec3::new(1e6, 0.0, 5.0), Y, 2.0), Some(false));
    }

    /// A spline wall 8 long, flat but for one control point 0.3 up: a smooth bump from 4 to 5 (its
    /// four spans), 0.2 high at 4.5. A ruling 8 long read at the whole numbers, at halvings of 1
    /// and at 0.004 finds the wall flat at every one: 4 and 5 are where the bump starts and ends,
    /// with no slope and no bend. It leaves the wall all the same. Up to 4 it lies on it, as it
    /// does all along the wall with no bump.
    #[test]
    fn a_bump_between_the_points_read_is_found() {
        // The spline on knots 4, 4.25, 4.5, 4.75, 5: the first of them is knot 3 + 16.
        let bump = cubic(|i| if i == 19 { 0.3 } else { 0.0 });
        let from = Vec3::new(0.0, 7.0, 0.0);
        let mut seen = Vec::new();
        let sampled = ruling_on_face(LOOK.clear, 8.0, [LOOK.reach, LOOK.tol], |s| {
            let f = face_beside(&bump, from + X * s, X, LOOK.within);
            seen.push(s);
            Ok::<_, ()>(f.map(|f| f.face))
        });
        assert_eq!(sampled, Ok(Some(true)), "{seen:?}");
        let top = bump.point([0.35, 4.5]).unwrap();
        assert!((top - Vec3::new(4.5, 7.0, 0.2)).length() < 1e-12, "{top:?}");
        assert_eq!(copies(&bump, from, X, 8.0), Some(false));
        assert_eq!(copies(&bump, from, X, 4.0), Some(true));
        let level = cubic(|_| 0.0);
        assert_eq!(copies(&level, from, X, 8.0), Some(true));
        // Across its parameter lines too, 10 long at 3 : 4.
        let slanted = Vec3::new(0.6, 0.8, 0.0);
        assert_eq!(copies(&level, from, slanted, 10.0), Some(true));
        assert_eq!(copies(&bump, from, slanted, 10.0), Some(false));
    }

    /// The bounds of a cut piece hold what cutting it rounds off. A strip 1 by 1 whose control
    /// points are all at one height lies at that height exactly, but the points cut from it are
    /// means `a h + (1 − a) h`, some of them an ulp off it: of these 380 pieces a few have all
    /// theirs on one side. Seen from a point on it 10⁶ out the bounds are as wide as a rounding of
    /// that place, and no wider. A turned profile's are the same.
    #[test]
    fn the_bounds_of_a_cut_piece_hold_its_rounding() {
        let ends = [0.0, 0.0, 1.0, 1.0];
        let whole = [[0.0, 1.0]];
        let mut missed = 0;
        for h in [0.1, 0.3, 0.7, 0.9] {
            for place in [0.0, 1e6] {
                let corner = |x: f64, y: f64| [x + place, y, h, 1.0];
                let ctrl = vec![
                    corner(0.0, 0.0),
                    corner(1.0, 0.0),
                    corner(0.0, 1.0),
                    corner(1.0, 1.0),
                ];
                let strip = EvalSurface::nurbs([1, 1], [ends.into(), ends.into()], [2, 2], ctrl);
                let rod = EvalSurface::Revolved {
                    profile: EvalCurve::new(
                        1,
                        ends.into(),
                        vec![[place + 1.0, 0.0, h, 1.0], [place + 2.0, 0.0, h, 1.0]],
                    ),
                    origin: X * place,
                    axis: Z,
                    transform: [
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                    ],
                    swap: false,
                };
                for k in 1..96 {
                    let part = [f64::from(k) / 97.0, f64::from(k + 1) / 97.0];
                    for form in [&strip, &rod] {
                        let [from, to] = extent(form, &[part], &whole, X * place, Z).unwrap();
                        assert!(from <= h && h <= to, "{part:?}: {h} not in {from}…{to}");
                        assert!(to - from < 1e-11 + 1e-13 * place, "{from}…{to}");
                    }
                    let cut = bezier_spans(&ends, &[[0.0, 0.0, h, 1.0]; 2], part).unwrap();
                    let cut = cut.iter().flat_map(|(_, c)| c).map(|c| c[2] / c[3]);
                    let cut: Vec<f64> = cut.collect();
                    missed += u32::from(cut.iter().all(|z| *z < h) || cut.iter().all(|z| *z > h));
                }
            }
        }
        assert!(missed > 0, "no piece shows it");
    }

    /// A ruling that runs on past the end of a spline wall, at 3 here, is still a copy of it; with
    /// no point beside the wall there is no answer.
    #[test]
    fn a_ruling_past_the_end_of_a_spline_face_copies_it() {
        let level = cubic(|_| 0.0);
        let ends = |end: f64, length: f64| {
            let from = Vec3::new(0.0, 7.0, 0.0);
            ruling_copies_face(&level, [from, X], length, &LOOK, |q| Ok::<_, ()>(q.x < end))
        };
        for length in [2.0, 8.0, 500.0] {
            assert_eq!(ends(3.0, length), Ok(Some(true)), "{length}");
        }
        assert_eq!(ends(0.0, 8.0), Ok(None));
        let from = Vec3::new(0.0, 7.0, 0.0);
        let fails = ruling_copies_face(&level, [from, X], 8.0, &LOOK, |_| Err("no"));
        assert_eq!(fails, Err("no"));
    }

    /// A disc of radius 8 turned from a flat profile with a ring 4 to 5 from its centre raised, and
    /// a ruling along a chord 4.7 from the centre. It is read 3.5 apart, at x = ±1.75, 5.02 from
    /// the centre, with the ring between them: at one radius, so the box of just their parameters
    /// misses it. A chord of the flat disc is a copy.
    #[test]
    fn a_chord_over_a_raised_ring_of_a_disc_is_none() {
        let disc = |lifted: &dyn Fn(usize) -> f64| {
            let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = cubic(lifted) else {
                panic!("a spline")
            };
            let section = n.ctrl().iter().step_by(2);
            let ctrl = section.map(|c| [c[0], 0.0, c[2], 1.0]).collect();
            turned(EvalCurve::new(3, n.knots()[1].clone(), ctrl))
        };
        let from = Vec3::new(-5.25, 4.7, 0.0);
        let raised = disc(&|i| if i == 19 { 0.3 } else { 0.0 });
        let read = |s: f64| {
            let f = face_beside(&raised, from + X * s, X, LOOK.within);
            Ok::<_, ()>(f.map(|f| f.face))
        };
        assert_eq!(
            ruling_on_face(LOOK.clear, 28.0, [LOOK.reach, LOOK.tol], read),
            Ok(Some(true))
        );
        assert_eq!(copies(&raised, from, X, 28.0), Some(false));
        assert_eq!(copies(&disc(&|_| 0.0), from, X, 28.0), Some(true));
    }

    /// `profile` turned about z.
    fn turned(profile: EvalCurve) -> SurfaceEval {
        let form = EvalSurface::Revolved {
            profile,
            origin: Vec3::ZERO,
            axis: Z,
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            swap: false,
        };
        let domain = uv::domain(&form);
        SurfaceEval::Eval(form, domain)
    }

    /// A profile turned about z: straight up at 10 from the axis to z = 8, a cylinder, on which a
    /// ruling up is a copy and one along the turn is none; and one that is straight but for the
    /// bump of the wall above, which it leaves.
    #[test]
    fn a_ruling_on_a_turned_profile_is_proved_on_the_profile() {
        let can = |lifted: &dyn Fn(usize) -> f64| {
            let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = cubic(lifted) else {
                panic!("a spline")
            };
            let section = n.ctrl().iter().step_by(2);
            let ctrl = section.map(|c| [10.0 + c[2], 0.0, c[0], 1.0]).collect();
            turned(EvalCurve::new(3, n.knots()[1].clone(), ctrl))
        };
        let from = Vec3::new(6.0, 8.0, 0.0);
        let level = can(&|_| 0.0);
        assert_eq!(copies(&level, from, Z, 8.0), Some(true));
        let round = Vec3::new(-0.8, 0.6, 0.0);
        let up = Vec3::new(6.0, 8.0, 4.0);
        assert_eq!(copies(&level, up, round, 8.0), Some(false));
        let bump = can(&|i| if i == 19 { 0.3 } else { 0.0 });
        assert_eq!(copies(&bump, from, Z, 8.0), Some(false));
        assert_eq!(copies(&bump, from, Z, 4.0), Some(true));
    }
}
