//! The section of a surface of revolution (a cylinder, cone, sphere or torus) by a plane through
//! its axis, in closed form (not upstream, #17496, #17498, #17499, #17500): the plane meets the
//! surface in its meridians, the profile turned into the plane, which are lines for a cylinder
//! or a cone and circles for a sphere or a torus. A face of the surface keeps the pieces of them
//! between the points where its boundary crosses the plane that lie on the face. A plane is
//! revolved about any axis along its normal: a plane through such an axis meets it in one line.
//! [`common_axis`] finds the axis a set of them share.

use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::math::PI;

/// A surface of revolution, as a face's analytic surface gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Revolved {
    /// A cylinder: a point on its axis, the axis and the radius.
    Cylinder {
        /// A point on the axis.
        origin: Point3,
        /// The axis direction (any length).
        axis: Vec3,
        /// The radius.
        radius: f64,
    },
    /// A cone: its apex, its axis pointing into the cone and its half angle (radians).
    Cone {
        /// The apex.
        apex: Point3,
        /// The axis direction from the apex into the cone (any length).
        axis: Vec3,
        /// The angle between the axis and each line of the cone (radians).
        half_angle: f64,
    },
    /// A sphere: every plane through its centre holds its axis.
    Sphere {
        /// The centre.
        centre: Point3,
        /// The radius.
        radius: f64,
    },
    /// A plane: revolved about any axis along its normal, so a plane through such an axis meets
    /// it in one line.
    Plane {
        /// A point on the plane.
        point: Point3,
        /// Its normal (any length).
        normal: Vec3,
    },
    /// A torus: its centre, axis, ring (major) and tube (minor) radii.
    Torus {
        /// The centre of the ring.
        centre: Point3,
        /// The axis direction (any length).
        axis: Vec3,
        /// The radius of the circle the tube's centre runs on.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

/// A piece of an axial section, in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AxialPiece {
    /// A segment of a line of a cylinder or a cone.
    Line {
        /// Where it starts.
        start: Point3,
        /// Where it ends.
        end: Point3,
    },
    /// An arc of a circle of a sphere or a torus, counter-clockwise about the plane's normal
    /// from `start` to `end`.
    Arc {
        /// The circle's centre.
        centre: Point3,
        /// Where it starts.
        start: Point3,
        /// Where it ends.
        end: Point3,
    },
    /// A whole circle of a sphere or a torus.
    Circle {
        /// The circle's centre.
        centre: Point3,
        /// Its radius.
        radius: f64,
    },
}

/// A meridian of the surface in the plane: a line `base + t dir` (from `t = 0` only for a
/// cone's, which starts at the apex), or the circle `centre + radius (cos θ e1 + sin θ e2)`.
#[derive(Clone, Copy, Debug)]
pub enum Meridian {
    /// The line `base + t dir`.
    Line {
        /// A point of the line.
        base: Point3,
        /// Its direction.
        dir: Vec3,
        /// From `t = 0` only (a cone's meridian, which starts at the apex).
        from_base: bool,
    },
    /// The circle `centre + radius (cos θ e1 + sin θ e2)`.
    Circle {
        /// Its centre.
        centre: Point3,
        /// Its radius.
        radius: f64,
        /// The direction of `θ = 0`.
        e1: Vec3,
        /// The direction of `θ = π/2`.
        e2: Vec3,
    },
}

impl Meridian {
    /// Whether every number of the meridian is finite (one computed from coordinates near the
    /// largest float can overflow).
    fn is_finite(&self) -> bool {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        match *self {
            Meridian::Line { base, dir, .. } => finite(base) && finite(dir),
            Meridian::Circle {
                centre,
                radius,
                e1,
                e2,
            } => finite(centre) && radius.is_finite() && finite(e1) && finite(e2),
        }
    }

    /// How far `p` lies from the meridian, and its parameter there.
    fn foot(&self, p: Point3) -> (f64, f64) {
        match *self {
            Meridian::Line {
                base,
                dir,
                from_base,
            } => {
                let t = (p - base).dot(dir);
                let t = if from_base { t.max(0.0) } else { t };
                ((base + dir * t).distance(p), t)
            }
            Meridian::Circle {
                centre,
                radius,
                e1,
                e2,
            } => {
                let d = p - centre;
                let (x, y) = (d.dot(e1), d.dot(e2));
                let theta = det::atan2(y, x).rem_euclid(2.0 * PI);
                let out_of_plane = d.dot(e1.cross(e2));
                (
                    det::hypot((x * x + y * y).sqrt() - radius, out_of_plane),
                    theta,
                )
            }
        }
    }

    /// The point at parameter `t`.
    fn at(&self, t: f64) -> Point3 {
        match *self {
            Meridian::Line { base, dir, .. } => base + dir * t,
            Meridian::Circle {
                centre,
                radius,
                e1,
                e2,
            } => centre + (e1 * det::cos(t) + e2 * det::sin(t)) * radius,
        }
    }

    /// How long the meridian is from parameter `a` to `b`.
    fn length(&self, a: f64, b: f64) -> f64 {
        match *self {
            Meridian::Line { .. } => (b - a).abs(),
            Meridian::Circle { radius, .. } => radius * (b - a).abs(),
        }
    }
}

/// The meridians of `surface` in the plane through `plane_point` with unit normal `n`, when the
/// plane holds the axis within `tol` wherever it passes the points `extent` (the face's box:
/// along the axis as far as they reach, wherever the surface's own point is), or at its point
/// when there are none (a sphere's: when it holds the centre); `None` otherwise. The axis is taken into the plane, so the meridians lie in it.
fn meridians(
    surface: &Revolved,
    plane_point: Point3,
    n: Vec3,
    extent: &[Point3],
    tol: f64,
) -> Option<Vec<Meridian>> {
    let into_plane = |p: Point3| p - n * (p - plane_point).dot(n);
    let on_plane = |p: Point3| (p - plane_point).dot(n).abs() <= tol;
    // The axis through `o`, in the plane: its point and its unit direction there, and the unit
    // direction square to it in the plane (counter-clockwise from it about `n`).
    let axial = |o: Point3, axis: Vec3| -> Option<(Point3, Vec3, Vec3)> {
        let a = axis.unitize().ok()?;
        // The axis's height above the plane changes linearly along it, so it is greatest at
        // one of the points of the axis abreast of the extent's farthest points each way.
        let along: Vec<f64> = extent.iter().map(|p| (*p - o).dot(a)).collect();
        let lo = along.iter().copied().reduce(f64::min).unwrap_or(0.0);
        let hi = along.iter().copied().reduce(f64::max).unwrap_or(0.0);
        if !(on_plane(o + a * lo) && on_plane(o + a * hi)) {
            return None;
        }
        let e1 = (a - n * a.dot(n)).unitize().ok()?;
        Some((into_plane(o), e1, n.cross(e1)))
    };
    let pair = |make: &dyn Fn(f64) -> Meridian| vec![make(1.0), make(-1.0)];
    Some(match *surface {
        Revolved::Cylinder {
            origin,
            axis,
            radius,
        } => {
            let (o, e1, e2) = axial(origin, axis)?;
            pair(&|s| Meridian::Line {
                base: o + e2 * (s * radius),
                dir: e1,
                from_base: false,
            })
        }
        Revolved::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let (o, e1, e2) = axial(apex, axis)?;
            let (sin, cos) = det::sin_cos(half_angle);
            pair(&|s| Meridian::Line {
                base: o,
                dir: e1 * cos + e2 * (s * sin),
                from_base: true,
            })
        }
        Revolved::Sphere { centre, radius } => {
            if !on_plane(centre) {
                return None;
            }
            let [_, e1, _] = n.make_unit_ortho_vectors(None).ok()?;
            vec![Meridian::Circle {
                centre: into_plane(centre),
                radius,
                e1,
                e2: n.cross(e1),
            }]
        }
        Revolved::Plane { point, normal } => {
            let m = normal.unitize().ok()?;
            // The plane's normal lies in the cutting plane: the plane leans across it by no more
            // than `tol` over the extent's reach from `plane_point`.
            let reach = extent
                .iter()
                .map(|p| (*p - plane_point).length())
                .fold(0.0, f64::max);
            if m.dot(n).abs() * reach > tol {
                return None;
            }
            let dir = n.cross(m).unitize().ok()?;
            // `point` taken into the cutting plane, then along it to the plane.
            let q = into_plane(point);
            let e = (m - n * m.dot(n)).unitize().ok()?;
            vec![Meridian::Line {
                base: q + e * ((point - q).dot(m) / e.dot(m)),
                dir,
                from_base: false,
            }]
        }
        Revolved::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let (o, e1, e2) = axial(centre, axis)?;
            pair(&|s| Meridian::Circle {
                centre: o + e2 * (s * major),
                radius: minor,
                e1,
                e2,
            })
        }
    })
}

/// Closed-form section curves of `surface` in the plane through `plane_point` with unit normal
/// `n` that are not axial meridians: circles where a plane cuts a cylinder, cone or torus square
/// to its axis or any sphere, and lines where a non-parallel plane meets it (empty when a
/// parallel plane, cone, sphere or torus misses the plane; `None` for a coplanar plane or a
/// tilted cylinder, cone or torus).
fn transverse_meridians(
    surface: &Revolved,
    plane_point: Point3,
    n: Vec3,
    extent: &[Point3],
    tol: f64,
) -> Option<Vec<Meridian>> {
    let into_plane = |p: Point3| p - n * (p - plane_point).dot(n);
    let parallel = |o: Point3, axis: Vec3| -> Option<(f64, Point3)> {
        let a = axis.unitize().ok()?;
        let (lo, hi) = extent
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                let s = (*p - o).dot(a);
                (lo.min(s), hi.max(s))
            });
        let span = if lo.is_finite() {
            (hi - lo).max(1.0)
        } else {
            1.0
        };
        if a.cross(n).length() * span > tol {
            return None;
        }
        let an = a.dot(n);
        if an.abs() < 0.5 {
            return None;
        }
        let t = (plane_point - o).dot(n) / an;
        Some((t, into_plane(o + a * t)))
    };
    let circle_frame = || -> Option<(Vec3, Vec3)> {
        let [_, e1, _] = n.make_unit_ortho_vectors(None).ok()?;
        Some((e1, n.cross(e1)))
    };
    match *surface {
        Revolved::Cylinder {
            origin,
            axis,
            radius,
        } => {
            if radius <= tol {
                return None;
            }
            let (_, centre) = parallel(origin, axis)?;
            let (e1, e2) = circle_frame()?;
            Some(vec![Meridian::Circle {
                centre,
                radius,
                e1,
                e2,
            }])
        }
        Revolved::Cone {
            apex,
            axis,
            half_angle,
        } => {
            if half_angle <= 0.0 || half_angle >= 0.5 * PI {
                return None;
            }
            let (t, centre) = parallel(apex, axis)?;
            if t <= 0.0 {
                return Some(Vec::new());
            }
            let (sin, cos) = det::sin_cos(half_angle);
            if cos <= 0.0 {
                return None;
            }
            let radius = t * (sin / cos);
            if !radius.is_finite() || radius <= tol {
                return Some(Vec::new());
            }
            let (e1, e2) = circle_frame()?;
            Some(vec![Meridian::Circle {
                centre,
                radius,
                e1,
                e2,
            }])
        }
        Revolved::Sphere { centre, radius } => {
            if radius <= tol {
                return None;
            }
            let d = (centre - plane_point).dot(n);
            if d.abs() >= radius {
                return Some(Vec::new());
            }
            let r_sec = (radius * radius - d * d).sqrt();
            if !r_sec.is_finite() || r_sec <= tol {
                return Some(Vec::new());
            }
            let (e1, e2) = circle_frame()?;
            Some(vec![Meridian::Circle {
                centre: into_plane(centre),
                radius: r_sec,
                e1,
                e2,
            }])
        }
        Revolved::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            if major <= tol || minor <= tol {
                return None;
            }
            let (_, on_plane) = parallel(centre, axis)?;
            let d = (centre - plane_point).dot(n);
            if d.abs() > minor + tol {
                return Some(Vec::new());
            }
            let w = (minor * minor - d * d).max(0.0).sqrt();
            if !w.is_finite() {
                return None;
            }
            let (e1, e2) = circle_frame()?;
            if w <= tol {
                // Tangent cut: the two concentric circles coincide at the spine circle.
                return Some(vec![Meridian::Circle {
                    centre: on_plane,
                    radius: major,
                    e1,
                    e2,
                }]);
            }
            let mut out = vec![Meridian::Circle {
                centre: on_plane,
                radius: major + w,
                e1,
                e2,
            }];
            if major - w > tol {
                out.push(Meridian::Circle {
                    centre: on_plane,
                    radius: major - w,
                    e1,
                    e2,
                });
            }
            Some(out)
        }
        Revolved::Plane { point, normal } => {
            let m = normal.unitize().ok()?;
            let span = if let Some(&first) = extent.first() {
                let (mut lo, mut hi) = (first, first);
                for &p in extent.iter().skip(1) {
                    lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                    hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
                }
                (hi - lo).length().max(1.0)
            } else {
                1.0
            };
            let cross = n.cross(m);
            let cross_len = cross.length();
            if cross_len * span <= tol {
                // Parallel within `tol` over `extent`: disjoint only when the face's plane lies
                // strictly more than `tol` from the cutting plane on the same side across the
                // entire extent (independent of reference points); otherwise `None`.
                let disjoint = if extent.is_empty() {
                    (point - plane_point).dot(n).abs() > tol
                } else {
                    let sep = |c: Point3| {
                        let on_face = c - m * (c - point).dot(m);
                        (on_face - plane_point).dot(n)
                    };
                    extent.iter().all(|&c| sep(c) > tol) || extent.iter().all(|&c| sep(c) < -tol)
                };
                return disjoint.then(Vec::new);
            }
            if cross_len <= 1e-6 {
                return None;
            }
            let dir = cross.unitize().ok()?;
            let q = into_plane(point);
            let e = (m - n * m.dot(n)).unitize().ok()?;
            let denom = e.dot(m);
            if denom.abs() <= 1e-12 {
                return None;
            }
            Some(vec![Meridian::Line {
                base: q + e * ((point - q).dot(m) / denom),
                dir,
                from_base: false,
            }])
        }
    }
}

/// All closed-form plane section curves of `surface` in the plane through `plane_point` with unit
/// normal `n`: axial meridians first, then transverse/general closed-form cuts.
fn plane_meridians(
    surface: &Revolved,
    plane_point: Point3,
    n: Vec3,
    extent: &[Point3],
    tol: f64,
) -> Option<Vec<Meridian>> {
    meridians(surface, plane_point, n, extent, tol)
        .or_else(|| transverse_meridians(surface, plane_point, n, extent, tol))
}

/// The pieces of one meridian between `cuts` (parameters, sorted), each with whether it lies
/// on the face (`on_face` at its middle), joined where neighbours both do.
fn trimmed<E>(
    m: &Meridian,
    cuts: &[f64],
    on_face: &mut impl FnMut(Point3) -> Result<bool, E>,
) -> Result<Vec<AxialPiece>, E> {
    // The spans between the cuts: on a line, between neighbours (a face is bounded, so it ends
    // at a cut each way); on a circle, round it from each to the next.
    let mut spans: Vec<(f64, f64)> = cuts
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((*a, *b)),
            _ => None,
        })
        .collect();
    let circle = matches!(m, Meridian::Circle { .. });
    if circle {
        match (cuts.first(), cuts.last()) {
            (Some(first), Some(last)) => spans.push((*last, *first + 2.0 * PI)),
            _ => spans.push((0.0, 2.0 * PI)),
        }
    }
    let mut kept = Vec::new();
    for &(a, b) in &spans {
        kept.push(on_face(m.at(0.5 * (a + b)))?);
    }
    // Joined runs of kept spans; on a circle a run may wrap past the last cut to the first.
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut open: Option<(f64, f64)> = None;
    for (&(a, b), &keep) in spans.iter().zip(&kept) {
        match (keep, open.as_mut()) {
            (true, Some(run)) => run.1 = b,
            (true, None) => open = Some((a, b)),
            (false, _) => runs.extend(open.take()),
        }
    }
    let whole = circle && !kept.is_empty() && kept.iter().all(|k| *k);
    if let Some(run) = open {
        match runs.first_mut() {
            Some(first) if circle && kept.first() == Some(&true) => first.0 = run.0 - 2.0 * PI,
            _ => runs.push(run),
        }
    }
    Ok(match *m {
        Meridian::Circle { centre, radius, .. } if whole => {
            vec![AxialPiece::Circle { centre, radius }]
        }
        Meridian::Circle { centre, .. } => runs
            .into_iter()
            .map(|(a, b)| AxialPiece::Arc {
                centre,
                start: m.at(a),
                end: m.at(b),
            })
            .collect(),
        Meridian::Line { .. } => runs
            .into_iter()
            .map(|(a, b)| AxialPiece::Line {
                start: m.at(a),
                end: m.at(b),
            })
            .collect(),
    })
}

/// How far a line leaves the plane through `plane_point` spanned by `plane_x` and `plane_y`:
/// `(tilt, offset)`, the line's unit direction's component along the plane's unit normal (the
/// cross product of its axes), and the height of `line_point` above the plane. A plane holds the
/// line when both are within the caller's tolerances. `None` for a number that is not finite,
/// axes that do not span a plane or a direction of no length.
#[must_use]
pub fn line_plane_deviation(
    plane_point: Point3,
    plane_x: Vec3,
    plane_y: Vec3,
    line_point: Point3,
    line_dir: Vec3,
) -> Option<(f64, f64)> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(finite(plane_point)
        && finite(plane_x)
        && finite(plane_y)
        && finite(line_point)
        && finite(line_dir))
    {
        return None;
    }
    let n = plane_x.cross(plane_y).unitize().ok()?;
    let d = line_dir.unitize().ok()?;
    Some((d.dot(n).abs(), (line_point - plane_point).dot(n).abs()))
}

/// Gives the ends of section `pieces` that lie within `gap` of each other one shared point, in
/// place: two faces find the vertex they share each from its own edge, and an edge held as an
/// approximation of the curve the faces meet in (a spline for their circle) crosses the plane a
/// little off it, so each face's foot of that crossing on its own meridian lands elsewhere along
/// it. The ends near the first end of a run (in the pieces' order) move to one point: an arc's
/// end when one is there (an arc keeps to its circle), else the point where the first two lines
/// there that are not parallel meet, when that is within `gap` of the run (both lines are exact,
/// so where they meet is the vertex), else that first end. Arc ends and circles never move, nor
/// does a line end whose other end is the point (no line shrinks to nothing). Nothing moves for
/// a `gap` that is not finite and positive, or a piece with a number that is not finite.
pub fn weld_piece_ends(pieces: &mut [AxialPiece], gap: f64) {
    let finite = |p: &Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    let all_finite = pieces.iter().all(|piece| match piece {
        AxialPiece::Line { start, end } => finite(start) && finite(end),
        AxialPiece::Arc { centre, start, end } => finite(centre) && finite(start) && finite(end),
        AxialPiece::Circle { centre, radius } => finite(centre) && radius.is_finite(),
    });
    if !(gap.is_finite() && gap > 0.0 && all_finite) {
        return;
    }
    // Every end: (piece, which end, where, on an arc).
    let mut ends: Vec<(usize, bool, Point3, bool)> = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        match *piece {
            AxialPiece::Line { start, end } => {
                ends.extend([(i, false, start, false), (i, true, end, false)]);
            }
            AxialPiece::Arc { start, end, .. } => {
                ends.extend([(i, false, start, true), (i, true, end, true)]);
            }
            AxialPiece::Circle { .. } => {}
        }
    }
    let mut taken = vec![false; ends.len()];
    for first in 0..ends.len() {
        if taken.get(first).copied().unwrap_or(true) {
            continue;
        }
        let Some(&(_, _, seed, _)) = ends.get(first) else {
            continue;
        };
        let run: Vec<usize> = (first..ends.len())
            .filter(|&k| {
                !taken.get(k).copied().unwrap_or(true)
                    && ends.get(k).is_some_and(|e| e.2.distance(seed) <= gap)
            })
            .collect();
        for &k in &run {
            if let Some(t) = taken.get_mut(k) {
                *t = true;
            }
        }
        if run.len() < 2 {
            continue;
        }
        let arc_end = run
            .iter()
            .filter_map(|&k| ends.get(k))
            .find(|e| e.3)
            .map(|e| e.2);
        let lines: Vec<(Point3, Vec3)> = run
            .iter()
            .filter_map(|&k| match ends.get(k).and_then(|e| pieces.get(e.0)) {
                Some(AxialPiece::Line { start, end }) => Some((*start, *end - *start)),
                _ => None,
            })
            .collect();
        let target = arc_end
            .or_else(|| {
                lines.iter().enumerate().find_map(|(n, &(p, d))| {
                    lines
                        .iter()
                        .skip(n + 1)
                        .find_map(|&(q, e)| lines_meet(p, d, q, e))
                        .filter(|m| m.distance(seed) <= gap)
                })
            })
            .unwrap_or(seed);
        for &k in &run {
            let Some(&(i, at_end, _, false)) = ends.get(k) else {
                continue;
            };
            if let Some(AxialPiece::Line { start, end }) = pieces.get_mut(i) {
                let (moved, other) = if at_end { (end, *start) } else { (start, *end) };
                if other != target {
                    *moved = target;
                }
            }
        }
    }
}

/// Where the line through `p` along `d` meets the one through `q` along `e`: the middle of their
/// nearest points; `None` when they are parallel (or a direction has no length).
fn lines_meet(p: Point3, d: Vec3, q: Point3, e: Vec3) -> Option<Point3> {
    let (a, b, c) = (d.dot(d), d.dot(e), e.dot(e));
    let w = p - q;
    let (dw, ew) = (d.dot(w), e.dot(w));
    let denom = a * c - b * b;
    if !(denom.is_finite() && denom > 1e-12 * a * c) {
        return None;
    }
    let s = (b * ew - c * dw) / denom;
    let t = (a * ew - b * dw) / denom;
    let m = ((p + d * s) + (q + e * t)) * 0.5;
    (m.x.is_finite() && m.y.is_finite() && m.z.is_finite()).then_some(m)
}

/// The range `(lowest, highest)` of the speed across a plane of `points` on it, under the screw
/// motion about the line through `axis_point` along `axis_dir` that rises `pitch` per turn: per
/// radian of turn a point `r` from `axis_point` moves `k × r + (pitch / 2π) k` (`k` the unit
/// axis), so its speed along the plane's unit normal `n` (the cross product of its axes) is
/// `n · (k × r) + (pitch / 2π)(n · k)`, affine over the plane. A section on the plane sweeps
/// without passing back over itself while that speed keeps one sign over it. `None` for a number
/// that is not finite, axes that do not span a plane, a direction of no length or no points.
#[must_use]
pub fn screw_speed_range(
    plane_x: Vec3,
    plane_y: Vec3,
    axis_point: Point3,
    axis_dir: Vec3,
    pitch: f64,
    points: &[Point3],
) -> Option<(f64, f64)> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(finite(plane_x)
        && finite(plane_y)
        && finite(axis_point)
        && finite(axis_dir)
        && pitch.is_finite())
        || points.is_empty()
    {
        return None;
    }
    let n = plane_x.cross(plane_y).unitize().ok()?;
    let k = axis_dir.unitize().ok()?;
    let rise = pitch / (2.0 * PI) * n.dot(k);
    let mut range = (f64::INFINITY, f64::NEG_INFINITY);
    for &p in points {
        if !finite(p) {
            return None;
        }
        let speed = n.dot(k.cross(p - axis_point)) + rise;
        range = (range.0.min(speed), range.1.max(speed));
    }
    Some(range)
}

/// How `points` lie about the line through `axis_point` along `axis_dir`, with `normals` of the
/// surfaces they lie on: their least and greatest distance from it, the widest turn about it
/// between two of them next to each other in angle (radians, `2π` for a single direction; a set
/// that winds right round the line, as a thread's flanks do, leaves no wide gap) and the most a
/// normal leans along it (`|n · axis|` of the unit normal, 0 with none: a wall extruded along the
/// line never leans, a thread's flank does). A point within `1e-12` of the line's scale of it
/// counts for the distances only; a normal of no length is skipped. `None` for a number that is
/// not finite, a direction of no length or no points.
#[must_use]
pub fn spread_about_axis(
    axis_point: Point3,
    axis_dir: Vec3,
    points: &[Point3],
    normals: &[Vec3],
) -> Option<AxisSpread> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(finite(axis_point) && finite(axis_dir)) || points.is_empty() {
        return None;
    }
    let [k, e1, e2] = axis_dir.make_unit_ortho_vectors(None).ok()?;
    let (mut near, mut far) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut angles = Vec::new();
    for &p in points {
        if !finite(p) {
            return None;
        }
        let w = p - axis_point;
        let r = k.cross(w).length();
        (near, far) = (near.min(r), far.max(r));
        if r > 1e-12 * w.length().max(1.0) {
            angles.push(det::atan2(w.dot(e2), w.dot(e1)).rem_euclid(2.0 * PI));
        }
    }
    angles.sort_by(f64::total_cmp);
    let gap = match (angles.first(), angles.last()) {
        (Some(&a), Some(&b)) => angles
            .iter()
            .zip(angles.iter().skip(1))
            .map(|(x, y)| y - x)
            .fold(a + 2.0 * PI - b, f64::max),
        _ => 2.0 * PI,
    };
    let mut lean: f64 = 0.0;
    for &n in normals {
        if !finite(n) {
            return None;
        }
        if let Ok(n) = n.unitize() {
            lean = lean.max(n.dot(k).abs());
        }
    }
    Some(AxisSpread {
        near,
        far,
        gap,
        lean,
    })
}

/// How a set of points lies about an axis ([`spread_about_axis`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisSpread {
    /// The least distance of a point from the axis.
    pub near: f64,
    /// The greatest.
    pub far: f64,
    /// The widest turn about the axis with no point in it (radians).
    pub gap: f64,
    /// The most a normal leans along the axis: the greatest `|n · axis|` of the unit normals.
    pub lean: f64,
}

/// `count` points `radius` from the line through `axis_point` along `axis_dir`, at `level` along
/// it from `axis_point`, evenly round it: where to probe the material round a hole. `None` for a
/// number that is not finite or a direction of no length.
#[must_use]
pub fn points_round_axis(
    axis_point: Point3,
    axis_dir: Vec3,
    level: f64,
    radius: f64,
    count: usize,
) -> Option<Vec<Point3>> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(finite(axis_point) && finite(axis_dir) && level.is_finite() && radius.is_finite()) {
        return None;
    }
    let [k, e1, e2] = axis_dir.make_unit_ortho_vectors(None).ok()?;
    let centre = axis_point + k * level;
    Some(
        (0..count)
            .map(|i| {
                let (sin, cos) = det::sin_cos(2.0 * PI * i as f64 / count as f64);
                centre + e1 * (radius * cos) + e2 * (radius * sin)
            })
            .collect(),
    )
}

/// Whether the plane through `plane_point` square to `plane_normal` (any length) holds the axis
/// of `surface` within `tol` (the model's tolerance) wherever the axis passes the points
/// `extent` (the corners of a box around the face), or for a sphere its centre: whether
/// [`axial_section`] sections a face there. `false` for a number that is not finite or a normal
/// of no length.
#[must_use]
pub fn holds_axis(
    surface: &Revolved,
    plane_point: Point3,
    plane_normal: Vec3,
    extent: &[Point3],
    tol: f64,
) -> bool {
    usable(surface, plane_point, extent, tol)
        && plane_normal
            .unitize()
            .is_ok_and(|n| meridians(surface, plane_point, n, extent, tol).is_some())
}

/// Whether [`plane_section`] has a closed-form section of `surface` by the plane through
/// `plane_point` square to `plane_normal` over `extent` within `tol`: everything [`holds_axis`]
/// covers plus cylinders, cones and tori whose axis is square to the plane, spheres at any
/// offset, and non-coplanar planes. `false` for a coplanar plane, a tilted cylinder/cone/torus,
/// a non-finite number or a zero normal.
#[must_use]
pub fn has_plane_section(
    surface: &Revolved,
    plane_point: Point3,
    plane_normal: Vec3,
    extent: &[Point3],
    tol: f64,
) -> bool {
    usable(surface, plane_point, extent, tol)
        && plane_normal
            .unitize()
            .is_ok_and(|n| plane_meridians(surface, plane_point, n, extent, tol).is_some())
}

/// The axis a set of surfaces share, as [`common_axis`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommonAxis {
    /// Every surface is revolved about the line through `origin` along the unit `axis`; `by` is
    /// the surface whose axis it is (an index into the surfaces passed).
    About {
        /// A point on the axis.
        origin: Point3,
        /// The unit axis.
        axis: Vec3,
        /// The surface that gave it.
        by: usize,
    },
    /// No surface gives an axis: only planes and spheres.
    Undetermined,
    /// Surface `surface` (an index into the surfaces passed) is not revolved about the first
    /// axis tried, and no other surface's axis holds every surface.
    NotAbout {
        /// The surface.
        surface: usize,
    },
}

/// The axis every surface of `surfaces` (each with the corners of a box around its face) is
/// revolved about within `tol`: each cylinder's, cone's and torus's axis is tried in turn, and
/// the first that two planes through it, square to each other, both hold for every surface
/// within `tol / √2` ([`holds_axis`]: each surface's axis, a sphere's centre, a plane's normal)
/// is the answer, so every surface's axis lies within `tol` of it over its box.
#[must_use]
pub fn common_axis(surfaces: &[(Revolved, Vec<Point3>)], tol: f64) -> CommonAxis {
    let t = tol / core::f64::consts::SQRT_2;
    let mut first = None;
    for (by, (surface, _)) in surfaces.iter().enumerate() {
        let (origin, axis) = match *surface {
            Revolved::Cylinder { origin, axis, .. } => (origin, axis),
            Revolved::Cone { apex, axis, .. } => (apex, axis),
            Revolved::Torus { centre, axis, .. } => (centre, axis),
            Revolved::Sphere { .. } | Revolved::Plane { .. } => continue,
        };
        let Ok([axis, n1, n2]) = axis.make_unit_ortho_vectors(None) else {
            continue;
        };
        let off = surfaces.iter().position(|(s, extent)| {
            !(holds_axis(s, origin, n1, extent, t) && holds_axis(s, origin, n2, extent, t))
        });
        match off {
            None => return CommonAxis::About { origin, axis, by },
            Some(surface) => {
                first.get_or_insert(CommonAxis::NotAbout { surface });
            }
        }
    }
    first.unwrap_or(CommonAxis::Undetermined)
}

/// Whether every number is finite and `tol` positive.
fn usable(surface: &Revolved, plane_point: Point3, points: &[Point3], tol: f64) -> bool {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let numbers_ok = match *surface {
        Revolved::Cylinder {
            origin: p,
            axis,
            radius: r,
        }
        | Revolved::Cone {
            apex: p,
            axis,
            half_angle: r,
        } => finite(p) && finite(axis) && r.is_finite(),
        Revolved::Sphere { centre, radius } => finite(centre) && radius.is_finite(),
        Revolved::Plane { point, normal } => finite(point) && finite(normal),
        Revolved::Torus {
            centre,
            axis,
            major,
            minor,
        } => finite(centre) && finite(axis) && major.is_finite() && minor.is_finite(),
    };
    numbers_ok
        && finite(plane_point)
        && points.iter().all(|p| finite(*p))
        && tol.is_finite()
        && tol > 0.0
}

/// The section of a face on `surface` by the plane through `plane_point` square to
/// `plane_normal` (any length), when the plane holds the surface's axis ([`holds_axis`] over
/// `extent`, the corners of a box around the face). `cuts` are the points where the face's boundary crosses the plane;
/// each lies on a meridian, which it splits. A piece between cuts is the face's when
/// `on_face` says its middle is. Lines start and end at the cuts' feet on them, so on the
/// face's edges; arcs run counter-clockwise about the normal; a circle the face keeps all of
/// is whole. `Ok(None)` when the plane does not hold the axis, or for a number that is not
/// finite or a normal of no length; `Ok(Some(vec![]))` when the plane misses the face.
///
/// # Errors
///
/// `on_face`'s error.
pub fn axial_section<E>(
    surface: &Revolved,
    plane_point: Point3,
    plane_normal: Vec3,
    extent: &[Point3],
    tol: f64,
    cuts: &[Point3],
    on_face: impl FnMut(Point3) -> Result<bool, E>,
) -> Result<Option<Vec<AxialPiece>>, E> {
    if !(usable(surface, plane_point, extent, tol) && usable(surface, plane_point, cuts, tol)) {
        return Ok(None);
    }
    let Ok(n) = plane_normal.unitize() else {
        return Ok(None);
    };
    let Some(lines) = meridians(surface, plane_point, n, extent, tol) else {
        return Ok(None);
    };
    section_from_meridians(&lines, tol, cuts, on_face)
}

/// The closed-form section of a face on `surface` by the plane through `plane_point` square to
/// `plane_normal`, whenever [`has_plane_section`] holds: axial meridians as [`axial_section`]
/// gives them, plus circles for cylinders, cones and tori cut square to their axis and spheres at
/// any offset, and lines for non-parallel planes (empty for disjoint parallel planes or missed
/// spheres/cones/tori). `Ok(None)` when the cut has no line/circle closed form (coplanar plane or
/// tilted cylinder/cone/torus) or an input is not usable.
///
/// # Errors
///
/// `on_face`'s error.
pub fn plane_section<E>(
    surface: &Revolved,
    plane_point: Point3,
    plane_normal: Vec3,
    extent: &[Point3],
    tol: f64,
    cuts: &[Point3],
    on_face: impl FnMut(Point3) -> Result<bool, E>,
) -> Result<Option<Vec<AxialPiece>>, E> {
    if !(usable(surface, plane_point, extent, tol) && usable(surface, plane_point, cuts, tol)) {
        return Ok(None);
    }
    let Ok(n) = plane_normal.unitize() else {
        return Ok(None);
    };
    let Some(lines) = plane_meridians(surface, plane_point, n, extent, tol) else {
        return Ok(None);
    };
    section_from_meridians(&lines, tol, cuts, on_face)
}

fn section_from_meridians<E>(
    lines: &[Meridian],
    tol: f64,
    cuts: &[Point3],
    mut on_face: impl FnMut(Point3) -> Result<bool, E>,
) -> Result<Option<Vec<AxialPiece>>, E> {
    // A meridian whose numbers overflowed gives no section; `holds_axis` keeps its verdict, which
    // is the axis test alone (CodeRabbit on #23751).
    if !lines.iter().all(Meridian::is_finite) {
        return Ok(None);
    }
    if lines.is_empty() {
        return Ok(Some(Vec::new()));
    }
    // Each cut on the meridian it lies on (the nearest: every point of the boundary is on the
    // surface, so where it crosses the plane is on a meridian).
    let mut on: Vec<Vec<f64>> = vec![Vec::new(); lines.len()];
    for p in cuts {
        let nearest = lines
            .iter()
            .map(|m| m.foot(*p))
            .enumerate()
            .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0));
        if let Some((i, (_, t))) = nearest {
            if let Some(ts) = on.get_mut(i) {
                ts.push(t);
            }
        }
    }
    let mut out = Vec::new();
    for (m, ts) in lines.iter().zip(&mut on) {
        if let Meridian::Line {
            from_base: true, ..
        } = m
        {
            ts.push(0.0);
        }
        ts.sort_by(f64::total_cmp);
        // Cuts within the tolerance of each other along the meridian are one (an edge's end
        // and its neighbour's start, a vertex).
        ts.dedup_by(|b, a| m.length(*a, *b) <= tol);
        if let (Meridian::Circle { .. }, Some(first), Some(last)) = (m, ts.first(), ts.last()) {
            if ts.len() > 1 && m.length(*last, *first + 2.0 * PI) <= tol {
                ts.pop();
            }
        }
        out.extend(trimmed(m, ts, &mut on_face)?);
    }
    Ok(Some(out))
}
