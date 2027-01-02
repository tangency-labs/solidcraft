//! A sweep's stations from its laws: where along its path, and in what frame, the profile is
//! placed, for a path of lines, circular arcs and helices, with the profile's orientation,
//! twist, end scale and up to two guide rails.
//!
//! Upstream: none (not in SMLib). The laws are SolidCraft's (`crates/kernel/src/sweep_path.rs`
//! at 52afe21, `SweepControl`, `controlled_stations`, `rail_frame`), moved into the kernel so
//! no application computes a frame.
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`Path`], [`Piece`] | (none) |
//! | [`Laws`], [`Orientation`], [`RailFit`] | (none; SolidCraft's `SweepControl`) |
//! | [`Station`]       | (none; SolidCraft's `Station`) |
//! | [`stations`]      | (none; SolidCraft's `controlled_stations`) |
//!
//! **A station** is a point `at` of the path and a linear map `m` (its columns the images of
//! the axes): a point `q` of the profile at the first station is placed at
//! `at + m (q - at_0)`, `at_0` the first station's point.
//!
//! **The frame (exact).** Along the path the profile is carried by the path's
//! rotation-minimizing frame (parallel transport), which never turns about the tangent. The
//! map from the first station's frame to a station's is a rotation `R`, independent of the
//! frame the first station starts in, and in closed form on every piece:
//! - a **line**: the identity;
//! - a **circular arc** about the unit axis `n`: the rotation about `n` by the angle run, as
//!   the arc's tangent turns (a planar curve's rotation-minimizing frame is its Frenet frame's
//!   turn in its plane);
//! - a **helix** of radius `a` and rise `b` per radian about `n`: the screw's rotation about
//!   `n` by the angle run `phi`, then about the new tangent by `-tau s = -b phi / sqrt(a^2 +
//!   b^2)`. The Frenet frame of a helix is carried by the screw; the rotation-minimizing normal
//!   `U = cos psi N + sin psi B` keeps `U'` along the tangent where `psi' = -tau` (Frenet:
//!   `N' = -kappa T + tau B`), `tau = b / (a^2 + b^2)` and `s = phi sqrt(a^2 + b^2)` (Wang,
//!   Juettler, Zheng and Liu, *Computation of rotation minimizing frames*, ACM TOG 27, 2008, 2;
//!   Guggenheimer, *Computing frames along a trajectory*, CAGD 6, 1989);
//! - a **corner** between pieces, tangents `t_0` to `t_1`: the least rotation taking one to the
//!   other, about `t_0 x t_1` by the angle between them (the limit of the double reflection
//!   across a vanishing segment); none where the pieces meet G1, by the procedural sweep's
//!   rule (unit tangents within `1e-8`, docs/procedural-sweep.md section 3.1).
//!
//! The line and arc are the procedural sweep's closed forms
//! ([`crate::surface::procedural_sweep::path`], `frame_side`), and both use its one rotation
//! (`rodrigues`) and G1 rule (`G1_TANGENTS`). What is not shared is the span: there a span of
//! a B-spline path is classified by samples and carries one normal; here a piece is given as
//! a line, arc or helix and carries the whole transport, through helices and corners, which
//! the procedural sweep has no frame for.
//!
//! Each is a rigid rotation computed by Rodrigues' formula, so a frame is orthonormal to
//! rounding: its defect, the largest of `| |c_i|^2 - 1 |` and `|c_i . c_j|` over its columns,
//! is `O(k eps)` for `k` composed rotations.
//!
//! **The laws (SolidCraft's conventions, carried over, not derived here).** Only geometric
//! limits are refused here (a scale not positive, a path not crossing a parallel profile's
//! plane or running along the orientation direction, a corner doubling back); SolidCraft's
//! limits on them (four turns of twist, scales 0.01 to 100, 5 degrees and `1e-3`) are the
//! ops entry's, labelled there, and reach this module as the caller's limits
//! [`Laws::max_twist`], [`Laws::end_scale_within`], [`Laws::min_crossing`] and
//! [`Laws::min_across`].
//! - `twist` turns the profile about its normal (turned to point the way the path leaves it)
//!   by `twist u` radians, right-handed, and `end_scale` scales it about the path by
//!   `1 + (end_scale - 1) u`, `u` the fraction of the path's arc length run.
//! - A station asked as [`Stop::Corner`] is that corner's mitre (a fraction is never taken for
//!   one): the rotation by half the corner's angle, stretched by `1 / cos(theta / 2)` along
//!   `t_1 - t_0`.
//! - [`Orientation::Parallel`] keeps the profile as drawn (the identity), and needs the path
//!   to cross the profile's plane at every station, at more than [`Laws::min_crossing`] (the
//!   angle between the tangent and the plane); [`Orientation::Direction`] keeps the
//!   direction's projection square to the tangent, and needs the path to stay off the
//!   direction, the sine of the angle between them more than [`Laws::min_across`].
//! - Guide rails take the default orientation, no twist and scale 1, and a path without
//!   corners. The station's plane, square to the path, meets each rail once; with one rail the
//!   profile turns about the path to follow the line from the path to the rail and is scaled
//!   (or stretched across, [`RailFit::Stretch`]) by its length against the start's; with two,
//!   it moves with the first, turns with the line between them and scales with their distance.
//!
//! **Rails.** A rail is a kernel curve with a NURBS form (a line, an arc or circle, a
//! B-spline; a polyline is a degree-1 B-spline). The station's plane meets it at the roots of
//! the plane's signed distance along it, `(X(t) - p W(t)) . t_path` in its homogeneous form,
//! isolated on its Bezier spans by subdividing their Bernstein coefficients
//! ([`crate::query::tangent_edge`]'s `bernstein_roots`). A coefficient within its own
//! rounding (`gamma_5` of the sum of its terms' sizes, derived at `rail_crossing`) is taken
//! as 0: the rail's point there lies in the plane to its rounding; a rail's end point within
//! `1e-9 (1 + |P|)` of the plane (the point rule of docs/procedural-sweep.md section 3.1, by
//! which the path's pieces meet) reaches it there. A root at a knot is
//! one value for both spans that share it (only those exact duplicates merge; no window on
//! the parameter). A plane the rail meets other than exactly once (not at all, more than
//! once, touching it from one side, a double root the distance does not change sign over,
//! or so near it that the roots cannot be isolated at `MAX_DEPTH`) is refused, naming it.
//!
//! **Refused.** A path piece that is not a line, arc or helix: a spline path's
//! rotation-minimizing frame needs a certified enclosure (tangency-labs/solidcore#2572).
//!
//! **Platforms.** The frames use the platform's `sin_cos`, `atan2` and `acos`; they agree
//! across platforms to rounding, not bit for bit.
//!
//! Deviations: no upstream counterpart. At most `MAX_PIECES` pieces, `MAX_STATIONS`
//! stations, `MAX_TURNS` turns of an arc or helix; the root isolation's bounds are
//! `bernstein_roots`'.

use crate::curve::curve::Curve;
use crate::error::mass::MassFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::{gamma, CPoint, NOW};
use crate::query::tangent_edge::{bernstein_roots, MAX_DEPTH, MAX_SUBDIVISIONS};
use crate::surface::procedural_sweep::path::{rodrigues, G1_TANGENTS};

const OP: &str = "sweep::stations";

/// Most path pieces.
pub const MAX_PIECES: usize = 1000;
/// Most stations asked at once.
pub const MAX_STATIONS: usize = 100_000;
/// Most turns of one arc or helix piece.
pub const MAX_TURNS: f64 = 1000.0;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// `v` turned about the unit `axis` by `angle`: the procedural sweep's rotation.
fn rotate(axis: Vec3, angle: f64, v: Vec3) -> Vec3 {
    rodrigues(v, axis, angle)
}

/// A linear map by its columns.
pub(crate) type Map = [Vec3; 3];

const IDENTITY: Map = [Vec3::X, Vec3::Y, Vec3::Z];

/// `m v`.
pub(crate) fn apply(m: &Map, v: Vec3) -> Vec3 {
    let [a, b, c] = *m;
    a * v.x + b * v.y + c * v.z
}

/// `a` after `b`.
fn compose(a: &Map, b: &Map) -> Map {
    b.map(|col| apply(a, col))
}

fn rotation(axis: Vec3, angle: f64) -> Map {
    IDENTITY.map(|e| rotate(axis, angle, e))
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn unit(v: Vec3, why: &'static str) -> Result<Vec3> {
    v.unitize().map_err(|_| invalid(why))
}

/// One piece of a sweep's path.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    /// An exact rational B-spline path.
    Spline(NurbCurve),
    /// From `a` to `b`.
    Line {
        /// Its start.
        a: Point3,
        /// Its end.
        b: Point3,
    },
    /// From `start`, `angle` radians (positive) right-handed about `axis` (unit) through
    /// `centre`.
    Arc {
        /// A point of the axis.
        centre: Point3,
        /// The axis (unit).
        axis: Vec3,
        /// Its start, off the axis.
        start: Point3,
        /// The angle run (radians, positive).
        angle: f64,
    },
    /// From `start`, `angle` radians (positive) right-handed about `axis` (unit) through
    /// `centre`, rising `rise` along the axis per radian (negative: falling).
    Helix {
        /// A point of the axis.
        centre: Point3,
        /// The axis (unit).
        axis: Vec3,
        /// Its start, off the axis.
        start: Point3,
        /// The angle run (radians, positive).
        angle: f64,
        /// The rise per radian.
        rise: f64,
    },
}

impl Piece {
    /// The piece's radius vector at its start (square to the axis), its unit axis and rise.
    fn screw(&self) -> Option<(Point3, Vec3, Vec3, f64, f64)> {
        let (centre, axis, start, angle, rise) = match *self {
            Piece::Line { .. } | Piece::Spline(_) => return None,
            Piece::Arc {
                centre,
                axis,
                start,
                angle,
            } => (centre, axis, start, angle, 0.0),
            Piece::Helix {
                centre,
                axis,
                start,
                angle,
                rise,
            } => (centre, axis, start, angle, rise),
        };
        // `check` accepts an axis within 1e-12 of unit length; it is used normalized, so the
        // rotations about it are rotations to rounding, not to that 1e-12
        let axis = axis.unitize().ok()?;
        let d = start - centre;
        let radial = d - axis * axis.dot(d);
        let foot = start - radial;
        Some((foot, axis, radial, angle, rise))
    }

    fn check(&self) -> Result<()> {
        match *self {
            Piece::Spline(ref curve) => check_spline(curve)?,
            Piece::Line { a, b } => {
                let ends_finite = finite(a) && finite(b);
                if !ends_finite || a.distance(b) <= 1e-9 * (1.0 + a.length()) {
                    return Err(invalid("a line piece with no length or not finite"));
                }
            }
            Piece::Arc { axis, angle, .. } | Piece::Helix { axis, angle, .. } => {
                let unit_axis = (axis.length() - 1.0).abs() <= 1e-12;
                if !unit_axis {
                    return Err(invalid("a piece's axis that is not a unit vector"));
                }
                let turns = angle / std::f64::consts::TAU;
                if !(angle > 0.0 && turns <= MAX_TURNS) {
                    return Err(invalid(
                        "a piece's angle not positive or past the most turns",
                    ));
                }
                let Some((_, _, radial, _, rise)) = self.screw() else {
                    return Err(invalid("a piece's axis"));
                };
                let size = radial.length();
                if !(size > 0.0 && size.is_finite() && rise.is_finite()) {
                    return Err(invalid("a piece's start on its axis or not finite"));
                }
            }
        }
        Ok(())
    }

    /// The piece's arc length.
    fn length(&self) -> Result<f64> {
        if let Piece::Spline(curve) = self {
            let (a, b) = curve.param_bounds();
            return spline_length(curve, a, b);
        }
        Ok(if let Piece::Line { a, b } = *self {
            a.distance(b)
        } else {
            self.screw().map_or(0.0, |(_, _, radial, angle, rise)| {
                angle * det::hypot(radial.length(), rise)
            })
        })
    }

    /// The point, unit tangent and the rotation-minimizing transport from the piece's start, at
    /// the fraction `f` of the piece's length.
    fn at(&self, f: f64) -> Result<(Point3, Vec3, Map)> {
        if let Piece::Spline(curve) = self {
            return spline_at(curve, f);
        }
        if let Piece::Line { a, b } = *self {
            let t = unit(b - a, "a line piece with no length")?;
            return Ok((a + (b - a) * f, t, IDENTITY));
        }
        let Some((foot, axis, radial, angle, rise)) = self.screw() else {
            return Err(invalid("a piece's axis"));
        };
        let phi = angle * f;
        let r = rotate(axis, phi, radial);
        let p = foot + r + axis * (rise * phi);
        let t = unit(axis.cross(r) + axis * rise, "a piece's tangent")?;
        let screw = rotation(axis, phi);
        let a = radial.length();
        let psi = -rise * phi / det::hypot(a, rise);
        let m = if rise == 0.0 {
            screw
        } else {
            compose(&rotation(t, psi), &screw)
        };
        Ok((p, t, m))
    }

    /// How far the piece's tangent turns along it (radians): 0 on a line, the angle run on an
    /// arc, `angle a / sqrt(a^2 + b^2)` on a helix (its curvature times its length).
    fn tangent_turn(&self) -> Result<f64> {
        if let Piece::Spline(curve) = self {
            let (a, b) = curve.param_bounds();
            // Allocate the angular budget over the whole parameter range. Curvature can
            // start at zero: scaling by the integral so far asks for relative accuracy
            // against roundoff there and can exhaust step control on a regular curve.
            let turn = |accuracy| {
                spline_integral(curve, a, b, accuracy, Some(1.0 / (b - a)), |span, u| {
                    let (v, d) = spline_derivatives(span, u)?;
                    Ok(v.cross(d).length() / v.length_squared())
                })
            };
            // Where the curve bends the other way its curvature falls to zero and rises again:
            // a kink no step reaches [`SPLINE_ACCURACY`] across. The turn only sets how many
            // stations there are, one a degree, so there it is taken to [`TURN_ACCURACY`].
            return match turn(SPLINE_ACCURACY) {
                Err(e) if matches!(e.mass_failure(), Some(MassFailure::StepControl)) => {
                    turn(TURN_ACCURACY)
                }
                turned => turned,
            };
        }
        Ok(match self.screw() {
            None => 0.0,
            Some((_, _, radial, angle, rise)) => {
                let a = radial.length();
                angle * a / det::hypot(a, rise)
            }
        })
    }

    /// The unit tangents at the piece's start and end.
    fn ends(&self) -> Result<(Point3, Vec3, Point3, Vec3)> {
        let (p0, t0, _) = self.at(0.0)?;
        let (p1, t1, _) = self.at(1.0)?;
        Ok((p0, t0, p1, t1))
    }
}

/// A sweep's path: pieces end to end, each starting where the last ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// The pieces, in order.
    pub pieces: Vec<Piece>,
}

/// A corner between two pieces: the transport across it and the mitre.
#[derive(Clone, Copy)]
struct Corner {
    /// The least rotation from the arriving tangent to the leaving one.
    turn: Map,
    /// Half of it.
    half: Map,
    /// The mitre's stretch direction and factor (SolidCraft's).
    mitre: Option<(Vec3, f64)>,
}

/// A path measured: each piece's start and length along the whole, and the corner before it.
struct Measured {
    pieces: Vec<(Piece, f64, f64, Corner)>,
    total: f64,
}

impl Measured {
    /// The fraction of the path's length at which piece `j` starts: its start / the total, the
    /// one expression [`Path::joints`] and [`Path::corner_fractions`] give the caller, so a
    /// station asked at that value is compared with it exactly.
    fn fraction(&self, j: usize) -> Option<f64> {
        self.pieces
            .get(j)
            .map(|(_, start, _, _)| start / self.total)
    }
}

/// The corner where a piece ending along the unit `t0` meets one starting along the unit `t1`:
/// none where they meet G1, the procedural sweep's rule (`|t1 - t0| <= 1e-8`,
/// docs/procedural-sweep.md section 3.1, [`G1_TANGENTS`]).
fn corner(t0: Vec3, t1: Vec3) -> Result<Corner> {
    let angle = det::atan2(t0.cross(t1).length(), t0.dot(t1));
    if (t1 - t0).length() <= G1_TANGENTS {
        return Ok(Corner {
            turn: IDENTITY,
            half: IDENTITY,
            mitre: None,
        });
    }
    // past G1 the turn's axis t0 x t1 vanishes only where the path doubles back; it is a
    // direction past the kernel's effective zero (`Vec3::unitize`, `EFF_ZERO` = 1e-12 in
    // |t0 x t1| = sin theta), and then so is the bisector t0 + t1, at least as long
    // (2 cos(theta / 2) >= sin theta). Short of that the mitre's stretch 1 / cos(theta / 2) is
    // the geometry's, however large: a cap on it is a caller's convention
    let Ok(axis) = t0.cross(t1).unitize() else {
        return Err(invalid("a path that doubles back at a corner"));
    };
    let stretch = unit(t1 - t0, "a corner's mitre")?;
    Ok(Corner {
        turn: rotation(axis, angle),
        half: rotation(axis, 0.5 * angle),
        mitre: Some((stretch, 1.0 / det::cos(0.5 * angle))),
    })
}

impl Path {
    fn measure(&self) -> Result<Measured> {
        if self.pieces.is_empty() || self.pieces.len() > MAX_PIECES {
            return Err(invalid("a path of 1 to MAX_PIECES pieces"));
        }
        let mut out = Vec::new();
        let mut run = 0.0;
        let mut last: Option<(Point3, Vec3)> = None;
        for piece in &self.pieces {
            piece.check()?;
            let (p0, t0, p1, t1) = piece.ends()?;
            let c = match last {
                None => corner(t0, t0)?,
                Some((end, t_end)) => {
                    // two points are one by the procedural sweep's rule for a path's ends
                    // (docs/procedural-sweep.md section 3.1: 1e-9 (1 + |P|))
                    if end.distance(p0) > 1e-9 * (1.0 + end.length()) {
                        return Err(invalid("a path whose pieces do not meet end to start"));
                    }
                    corner(t_end, t0)?
                }
            };
            let len = piece.length()?;
            out.push((piece.clone(), run, len, c));
            run += len;
            last = Some((p1, t1));
        }
        if !(run > 0.0 && run.is_finite()) {
            return Err(invalid("a path with no length"));
        }
        Ok(Measured {
            pieces: out,
            total: run,
        })
    }

    /// The fractions of the path's arc length at which its pieces meet.
    ///
    /// # Errors
    ///
    /// As [`stations`] for the path.
    pub fn joints(&self) -> Result<Vec<f64>> {
        let m = self.measure()?;
        Ok((1..m.pieces.len()).filter_map(|j| m.fraction(j)).collect())
    }

    /// The fractions of the path's arc length at its corners (joints where the pieces do not
    /// meet G1), in order: corner `j`'s mitre is asked as [`Stop::Corner`]`(j)`.
    ///
    /// # Errors
    ///
    /// As [`stations`] for the path.
    pub fn corner_fractions(&self) -> Result<Vec<f64>> {
        let m = self.measure()?;
        Ok((1..m.pieces.len())
            .filter(|&j| {
                m.pieces
                    .get(j)
                    .is_some_and(|(_, _, _, c)| c.mitre.is_some())
            })
            .filter_map(|j| m.fraction(j))
            .collect())
    }
}

impl Path {
    /// Whether the path ends where it starts (within `1e-9 (1 + |p|)`, as its pieces must meet).
    ///
    /// # Errors
    ///
    /// As [`stations`] for the path.
    pub fn is_closed(&self) -> Result<bool> {
        self.measure()?;
        let (Some(first), Some(last)) = (self.pieces.first(), self.pieces.last()) else {
            return Err(invalid("a path without pieces"));
        };
        let (p0, _, _, _) = first.ends()?;
        let (_, _, p1, _) = last.ends()?;
        Ok(p0.distance(p1) <= 1e-9 * (1.0 + p0.length()))
    }

    /// The path's arc length.
    ///
    /// # Errors
    ///
    /// As [`stations`] for the path.
    pub fn length(&self) -> Result<f64> {
        Ok(self.measure()?.total)
    }

    /// The path's start and its unit tangent there.
    ///
    /// # Errors
    ///
    /// As [`stations`] for the path.
    pub fn start(&self) -> Result<(Point3, Vec3)> {
        self.measure()?;
        let first = self
            .pieces
            .first()
            .ok_or_else(|| invalid("a path without pieces"))?;
        let (p0, t0, _, _) = first.ends()?;
        Ok((p0, t0))
    }

    /// The fractions of the path's arc length at which it meets the plane through `origin`
    /// square to `normal`, in order along the path. In closed form on every piece: a line
    /// meets the plane where its signed distance from it, linear along the line, is 0; an arc
    /// where `A cos phi + B sin phi + C` is 0, at `phi = atan2(B, A) +- acos(-C / hypot(A, B))`
    /// with `A`, `B` the normal's components along the arc's radius at its start and a
    /// quarter turn on, and `C` the signed distance of the arc's centre. A piece's end within
    /// `1e-9 (1 + |P|)` of the plane (the point rule of docs/procedural-sweep.md section 3.1,
    /// by which the path's pieces meet) is on it, and counted once where two pieces meet there.
    /// An arc that only touches the plane meets it once.
    ///
    /// # Errors
    ///
    /// As [`stations`] for the path; [`SolidError::InvalidInput`] for a normal of no length
    /// and a piece that lies in the plane; [`SolidError::Unsupported`] for a helix piece.
    pub fn plane_crossings(&self, origin: Point3, normal: Vec3) -> Result<Vec<f64>> {
        let m = self.measure()?;
        let n = unit(normal, "a plane's normal of no length")?;
        let on = |p: Point3| (p - origin).dot(n).abs() <= 1e-9 * (1.0 + p.length());
        let mut out: Vec<f64> = Vec::new();
        // whether the piece before ended on the plane: the next one's start is that point
        let mut joint_on = false;
        for (piece, start, len, _) in &m.pieces {
            let (p0, _, p1, _) = piece.ends()?;
            let (on0, on1) = (on(p0), on(p1));
            let mut local: Vec<f64> = Vec::new();
            match *piece {
                Piece::Spline(ref curve) => {
                    for t in spline_plane_roots(curve, origin, n)? {
                        let (a, _) = curve.param_bounds();
                        let f = spline_length(curve, a, t)? / len;
                        let point = curve.eval(t, crate::nurbs::knots::Side::Right)?;
                        let near_start = on0 && point.distance(p0) <= 1e-9 * (1.0 + p0.length());
                        let near_end = on1 && point.distance(p1) <= 1e-9 * (1.0 + p1.length());
                        if f > 0.0 && f < 1.0 && !near_start && !near_end {
                            local.push(f);
                        }
                    }
                }
                Piece::Line { a, b } => {
                    if on0 && on1 {
                        return Err(invalid("a path piece lying in the plane"));
                    }
                    let (d0, d1) = ((a - origin).dot(n), (b - origin).dot(n));
                    if !on0 && !on1 && (d0 < 0.0) != (d1 < 0.0) {
                        local.push(d0 / (d0 - d1));
                    }
                }
                Piece::Arc { .. } => {
                    let Some((foot, axis, radial, angle, _)) = piece.screw() else {
                        return Err(invalid("a piece's axis"));
                    };
                    let (a, b) = (n.dot(radial), n.dot(axis.cross(radial)));
                    let c = (foot - origin).dot(n);
                    let reach = det::hypot(a, b);
                    let radius = radial.length();
                    // the arc's plane is the plane's: every point of it is `c` from the plane
                    if reach <= 1e-9 * radius {
                        if on0 {
                            return Err(invalid("a path piece lying in the plane"));
                        }
                    } else if c.abs() <= reach {
                        let middle = det::atan2(b, a);
                        let half = det::acos((-c / reach).clamp(-1.0, 1.0));
                        let tol = 1e-9 * (1.0 + p0.length().max(p1.length()));
                        // the circle only touches the plane (by the point rule): its two
                        // roots are one, on the plane's side of the centre
                        let bases = if reach - c.abs() <= tol {
                            let side = if c <= 0.0 { 0.0 } else { std::f64::consts::PI };
                            vec![middle + side]
                        } else {
                            vec![middle - half, middle + half]
                        };
                        // an end on the plane is taken at the end, below: a root within the
                        // point rule's angle of an end is that end
                        let near = tol / radius;
                        for base in bases {
                            let mut phi = base.rem_euclid(std::f64::consts::TAU);
                            while phi < angle {
                                let at_start = on0 && phi <= near;
                                let at_end = on1 && angle - phi <= near;
                                if phi > 0.0 && !at_start && !at_end {
                                    local.push(phi / angle);
                                }
                                phi += std::f64::consts::TAU;
                            }
                        }
                    }
                }
                Piece::Helix { .. } => {
                    return Err(unsupported("where a helix piece meets a plane"));
                }
            }
            local.sort_by(f64::total_cmp);
            if on0 && !joint_on {
                out.push(start / m.total);
            }
            out.extend(local.iter().map(|f| (start + f * len) / m.total));
            if on1 {
                out.push((start + len) / m.total);
            }
            joint_on = on1;
        }
        Ok(out)
    }
}

/// How the profile turns as it follows the path.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Orientation {
    /// Square to the path, carried by its rotation-minimizing frame.
    #[default]
    Perpendicular,
    /// As drawn: the profile only moves along the path.
    Parallel,
    /// Square to the path, its turn about the path fixed by a direction: the direction's
    /// projection square to the tangent.
    Direction(Vec3),
}

/// How guide rails size the profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RailFit {
    /// Evenly, by the distance across.
    #[default]
    Scale,
    /// Only across to the rail (between the rails).
    Stretch,
}

/// A sweep's laws (SolidCraft's conventions; module docs). The default is a plain sweep.
#[derive(Debug, Clone)]
pub struct Laws<'a> {
    /// How the profile turns.
    pub orientation: Orientation,
    /// The twist over the path (radians).
    pub twist: f64,
    /// The profile's scale at the end.
    pub end_scale: f64,
    /// Up to two guide rails.
    pub rails: Vec<&'a Curve>,
    /// How the rails size the profile (ignored without rails).
    pub rail_fit: RailFit,
    /// With [`Orientation::Parallel`], the least angle (radians, `[0, pi / 2)`) between the
    /// path's tangent and the profile's plane at a station: the caller's limit (SolidCraft's is
    /// 5 degrees). At 0, only a path that does not cross the plane is refused.
    pub min_crossing: f64,
    /// With [`Orientation::Direction`], the least sine (`[0, 1)`) of the angle between the
    /// path's tangent and the direction at a station: the caller's limit (SolidCraft's is
    /// `1e-3`). At 0, only a path along the direction is refused.
    pub min_across: f64,
    /// The most twist (radians, either way) the caller takes: its limit (SolidCraft's is four
    /// turns). At infinity, any finite twist.
    pub max_twist: f64,
    /// The end scales the caller takes, `[least, most]`: its limits (SolidCraft's are 0.01 and
    /// 100). At `[0, infinity]`, any finite positive scale.
    pub end_scale_within: [f64; 2],
}

impl Default for Laws<'_> {
    fn default() -> Self {
        Laws {
            orientation: Orientation::Perpendicular,
            twist: 0.0,
            end_scale: 1.0,
            rails: Vec::new(),
            rail_fit: RailFit::Scale,
            min_crossing: 0.0,
            min_across: 0.0,
            max_twist: f64::INFINITY,
            end_scale_within: [0.0, f64::INFINITY],
        }
    }
}

impl Laws<'_> {
    fn check(&self) -> Result<()> {
        // the geometric limits only: the caller's conventions (SolidCraft's four turns of
        // twist, its 0.01 to 100 end scale) are the caller's to check
        if !self.twist.is_finite() {
            return Err(invalid("a twist not finite"));
        }
        if !(self.end_scale.is_finite() && self.end_scale > 0.0) {
            return Err(invalid("an end scale not finite and positive"));
        }
        // the caller's limits on them (`max_twist`, `end_scale_within`)
        let twist_taken = self.twist.abs() <= self.max_twist;
        if !twist_taken {
            return Err(invalid("a twist past the most the caller takes"));
        }
        let [least, most] = self.end_scale_within;
        let scale_taken = least <= self.end_scale && self.end_scale <= most;
        if !scale_taken {
            return Err(invalid("an end scale outside the caller's range"));
        }
        if let Orientation::Direction(d) = self.orientation {
            if !(finite(d) && d.length_squared().is_finite()) {
                return Err(invalid("an orientation direction not finite"));
            }
        }
        let crossing = (0.0..std::f64::consts::FRAC_PI_2).contains(&self.min_crossing);
        if !(crossing && (0.0..1.0).contains(&self.min_across)) {
            return Err(invalid(
                "a least crossing angle outside [0, pi / 2) or least sine outside [0, 1)",
            ));
        }
        if self.rails.len() > 2 {
            return Err(invalid("more than two guide rails"));
        }
        let defaults = self.orientation == Orientation::Perpendicular
            && self.twist == 0.0
            && self.end_scale == 1.0;
        if !self.rails.is_empty() && !defaults {
            return Err(invalid(
                "guide rails with an orientation, twist or end scale: the rails set them",
            ));
        }
        Ok(())
    }
}

/// Where a station is asked: at a fraction of the path's arc length, or at a corner's mitre.
/// A corner is named, never found by comparing fractions: a fraction at a corner places the
/// station by its piece (the arriving piece's end below the corner's fraction, the leaving
/// piece's start from it), never at the mitre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stop {
    /// At this fraction of the path's arc length, in `[0, 1]`.
    At(f64),
    /// At the mitre of the path's corner `j` (in order: [`Path::corner_fractions`]).
    Corner(usize),
}

/// A station: its point `at` and the linear map `m` placing the profile there (module docs).
/// Without rails `at` is a point of the path; with rails it is where the map's origin goes,
/// off the path (`anchor - m (a_0 - s_0)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Station {
    /// The point.
    pub at: Point3,
    /// The map's columns, the images of the axes.
    pub m: [Vec3; 3],
}

impl Station {
    /// The translation of the station's affine map `q -> m q + t` with `first` the path's first
    /// station: `t = at - m at_0`, so that `q` at the first station lands at
    /// `at + m (q - at_0)`.
    #[must_use]
    pub fn translation(&self, first: &Station) -> Point3 {
        self.at - apply(&self.m, first.at)
    }
}

/// The smallest number of stations [`fractions`] gives (SolidCraft's).
pub const MIN_SKIN_STATIONS: usize = 16;
/// The largest number of stations [`fractions`] gives (SolidCraft's).
pub const MAX_SKIN_STATIONS: usize = 2048;

/// Where a skin through a sweep's stations puts them: SolidCraft's fit convention, carried
/// over, not derived here. One station per degree of the path's tangent turn plus the twist
/// (corners' turns included), at least as many as a rail's control points less one, between
/// [`MIN_SKIN_STATIONS`] and [`MAX_SKIN_STATIONS`], evenly in arc length, with every joint's
/// fraction ([`Path::joints`]) included exactly. SolidCraft measured the cubic skin's error
/// near its ends falling as the step squared (a square of reach 7.1 twisted a quarter turn
/// over 40 is 2e-7 off in volume at 1.4 degree steps); nothing here bounds the skin's distance
/// from the law surface between the stations (tangency-labs/solidcore#3193).
///
/// # Errors
///
/// As [`stations`] for the path and laws; [`SolidError::InvalidInput`] for a rail with no
/// NURBS form.
pub fn fractions(path: &Path, laws: &Laws<'_>) -> Result<Vec<f64>> {
    laws.check()?;
    let m = path.measure()?;
    let mut turn = laws.twist.abs();
    for (i, (piece, _, _, c)) in m.pieces.iter().enumerate() {
        turn += piece.tangent_turn()?;
        if i > 0 {
            if let Some((_, s)) = c.mitre {
                // the corner's angle back from its mitre factor 1 / cos(theta / 2)
                turn += 2.0 * det::acos(1.0 / s);
            }
        }
    }
    let mut rail_points = 0;
    for rail in &laws.rails {
        let base = rail
            .b_spline_base()
            .ok_or_else(|| unsupported("a guide rail with no NURBS form"))?;
        rail_points = rail_points.max(base.control_polygon()?.0.len());
    }
    let step = std::f64::consts::PI / 180.0;
    let by_turn = (turn / step).ceil();
    let by_turn = if by_turn.is_finite() && by_turn >= 0.0 {
        by_turn as usize
    } else {
        MAX_SKIN_STATIONS
    };
    let n = by_turn
        .max(rail_points.saturating_sub(1))
        .clamp(MIN_SKIN_STATIONS, MAX_SKIN_STATIONS);
    let mut out: Vec<f64> = (0..=n).map(|j| j as f64 / n as f64).collect();
    out.extend((1..m.pieces.len()).filter_map(|j| m.fraction(j)));
    out.sort_by(f64::total_cmp);
    out.dedup();
    Ok(out)
}

/// Where along the measured path a stop is: the point, unit tangent, transport from the
/// path's start, and the corner for a [`Stop::Corner`].
fn locate(m: &Measured, stop: Stop) -> Result<(Point3, Vec3, Map, Option<Corner>)> {
    // a corner is named by its index: which piece a fraction lies on is decided by comparing
    // it with the pieces' start fractions, never a mitre
    let (u, corner) = match stop {
        Stop::At(u) => (u, None),
        Stop::Corner(j) => {
            let i = corner_piece(m, j)?;
            (m.fraction(i).unwrap_or(0.0), Some(i))
        }
    };
    let mut transport = IDENTITY;
    let count = m.pieces.len();
    for (i, (piece, start, len, c)) in m.pieces.iter().enumerate() {
        let before = compose(&c.turn, &transport);
        if corner == Some(i) {
            let (p, t0_piece, _) = piece.at(0.0)?;
            let half = compose(&c.half, &transport);
            let t_prev = apply(&transpose_rotation(&c.turn), t0_piece);
            let bisector = unit(t_prev + t0_piece, "a corner's bisector")?;
            return Ok((p, bisector, half, Some(*c)));
        }
        let last = i + 1 == count;
        let before_next = m.fraction(i + 1).is_some_and(|next| u < next);
        if before_next || last {
            let s = u * m.total;
            let f = if *len > 0.0 {
                ((s - start) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (p, t, local) = piece.at(f)?;
            return Ok((p, t, compose(&local, &before), None));
        }
        let (_, _, whole) = piece.at(1.0)?;
        transport = compose(&whole, &before);
    }
    Err(invalid("a path without pieces"))
}

/// The fraction of the path's arc length a stop is at (a corner's: its start fraction).
fn fraction_of(m: &Measured, stop: Stop) -> Result<f64> {
    match stop {
        Stop::At(u) => Ok(u),
        Stop::Corner(j) => m
            .fraction(corner_piece(m, j)?)
            .ok_or_else(|| invalid("a corner the path does not have")),
    }
}

/// The index of the piece that starts at the path's corner `j` (corners in order).
fn corner_piece(m: &Measured, j: usize) -> Result<usize> {
    (1..m.pieces.len())
        .filter(|&i| {
            m.pieces
                .get(i)
                .is_some_and(|(_, _, _, c)| c.mitre.is_some())
        })
        .nth(j)
        .ok_or_else(|| invalid("a corner the path does not have"))
}

/// The inverse of a rotation: its transpose.
pub(crate) fn transpose_rotation(r: &Map) -> Map {
    let [a, b, c] = *r;
    [
        Vec3::new(a.x, b.x, c.x),
        Vec3::new(a.y, b.y, c.y),
        Vec3::new(a.z, b.z, c.z),
    ]
}

/// The roots of a rail's signed distance from a plane ([`rail_plane_roots`]).
struct RailPlaneRoots {
    /// The rail's parameters there, each once.
    roots: Vec<f64>,
    /// The signed distances at the rail's two ends, 0 for an end in the plane.
    ends: Option<(f64, f64)>,
}

fn rail_plane_roots(rail: &Curve, p: Point3, t: Vec3) -> Result<RailPlaneRoots> {
    let base = rail
        .b_spline_base()
        .ok_or_else(|| unsupported("a guide rail with no NURBS form"))?;
    let r = base.degree()?;
    let (unique, mult) = base.knots(None)?;
    let mut knots = Vec::new();
    for (&x, &n) in unique.iter().zip(&mult) {
        knots.extend(std::iter::repeat_n(x, n));
    }
    let (points, weights) = base.control_polygon()?;
    if !weights.is_empty() && weights.len() != points.len() {
        return Err(invalid("a rail's weights do not match its control points"));
    }
    let mut pw = Vec::new();
    for (i, q) in points.iter().enumerate() {
        if weights.is_empty() {
            pw.push(CPoint::new(q.x, q.y, q.z, NOW));
            continue;
        }
        let Some(&w) = weights.get(i) else {
            return Err(invalid("a rail's weights do not match its control points"));
        };
        let positive = w > 0.0;
        if !positive {
            return Err(invalid("a rail's weight that is not positive"));
        }
        pw.push(CPoint::new(q.x * w, q.y * w, q.z * w, w));
    }
    let nurb = NurbCurve::new(pw, r, knots)?;
    let mut roots: Vec<f64> = Vec::new();
    // the signed distances at the rail's two ends (coefficients within their rounding zeroed)
    let mut ends: Option<(f64, f64)> = None;
    let spans = nurb.decompose_bez()?;
    let last_span = spans.len().saturating_sub(1);
    for (k_span, span) in spans.into_iter().enumerate() {
        let (Some(&a), Some(&b)) = (span.knots().first(), span.knots().last()) else {
            continue;
        };
        let n_cp = span.cpts().len();
        let w = |c: &CPoint| if c.w == NOW { 1.0 } else { c.w };
        // d_i = sum_j (x_ij - p_j w_i) t_j: per term a product, a difference and a product,
        // then two sums, so |fl(d_i) - d_i| <= gamma_5 S_i, S_i = sum_j (|x_ij| + |p_j| w_i) |t_j|.
        // S_i is itself computed in 5 roundings and the product with gamma_5 in one more, so
        // the floor below is at least the bound. A coefficient within it is indistinguishable
        // from 0 and is taken as 0: the rail's point there lies in the plane to its own rounding.
        let c: Vec<f64> = span
            .cpts()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let d =
                    (c.x - p.x * w(c)) * t.x + (c.y - p.y * w(c)) * t.y + (c.z - p.z * w(c)) * t.z;
                let size = (c.x.abs() + p.x.abs() * w(c)) * t.x.abs()
                    + (c.y.abs() + p.y.abs() * w(c)) * t.y.abs()
                    + (c.z.abs() + p.z.abs() * w(c)) * t.z.abs();
                let floor = gamma(5) * size * (1.0 + gamma(6));
                // the rail's own ends (its first and last control points, the clamped curve's
                // end points) lie in the plane where they are one point with their foot on it,
                // by the rule the path's pieces meet by (1e-9 (1 + |P|), docs/procedural-sweep.md
                // section 3.1): a rail made to start on the path's first station, whose end is
                // off it by its construction's rounding (an arc's cos 90 degrees), reaches it
                let rail_end = (k_span == 0 && i == 0) || (k_span == last_span && i + 1 == n_cp);
                let wc = w(c);
                let at = Vec3::new(c.x / wc, c.y / wc, c.z / wc);
                let touches = rail_end && (d / wc).abs() <= 1e-9 * (1.0 + at.length());
                if d.abs() <= floor || touches {
                    0.0
                } else {
                    d
                }
            })
            .collect();
        if c.iter().all(|x| *x == 0.0) {
            return Err(invalid("a guide rail lying in a station's plane"));
        }
        if let (Some(&first), Some(&last)) = (c.first(), c.last()) {
            ends = Some((ends.map_or(first, |(s, _)| s), last));
        }
        let mut found = Vec::new();
        let mut work = MAX_SUBDIVISIONS;
        if !bernstein_roots(&c, 0.0, 1.0, MAX_DEPTH, &mut work, &mut found) {
            return Err(invalid(
                "a guide rail running too near a station's plane to tell where it crosses",
            ));
        }
        for s in found {
            // a span's ends are its knots exactly, so a root at a knot is one value for both
            // spans that share it; only those exact duplicates merge
            let x = if s == 0.0 {
                a
            } else if s == 1.0 {
                b
            } else {
                a + (b - a) * s
            };
            if !roots.contains(&x) {
                roots.push(x);
            }
        }
    }
    Ok(RailPlaneRoots { roots, ends })
}

/// Where `rail` crosses the plane through `p` square to the unit `t`, and its parameter there:
/// the root in its parameter of its signed distance from the plane, taken span by span in
/// Bernstein form.
/// Refused unless exactly one root, at which the distance changes sign over the rail (a touch
/// is not a crossing), and refused where the roots could not be isolated.
pub(crate) fn rail_crossing(k: &Kernel, rail: &Curve, p: Point3, t: Vec3) -> Result<(f64, Point3)> {
    let RailPlaneRoots { roots, ends } = rail_plane_roots(rail, p, t)?;
    match roots.as_slice() {
        [x] => {
            // one root, but a crossing only where the distance changes sign over the rail: a
            // rail touching the plane from one side (a root of even multiplicity) does not
            let touches = ends.is_some_and(|(s, e)| (s > 0.0 && e > 0.0) || (s < 0.0 && e < 0.0));
            if touches {
                return Err(invalid(
                    "a guide rail touching a station's plane without crossing it",
                ));
            }
            Ok((*x, rail.evaluate_point(k, *x)?))
        }
        [] => Err(invalid(
            "a guide rail that does not reach a station's plane: it must run the path's length",
        )),
        _ => Err(invalid(
            "a guide rail that crosses a station's plane more than once",
        )),
    }
}

/// The parameters, ascending, where `rail` crosses the plane through `p` square to the unit `t`:
/// the roots of its signed distance with the rail on different sides before and after. A root
/// the rail comes back from to the side it came from is a touch and is left out; one at the
/// rail's own end is kept.
/// Refuses a rail that never reaches the plane, lies in it, only touches it, or runs too near
/// it to isolate its roots.
fn rail_crossing_parameters(k: &Kernel, rail: &Curve, p: Point3, t: Vec3) -> Result<Vec<f64>> {
    let RailPlaneRoots { mut roots, ends } = rail_plane_roots(rail, p, t)?;
    if roots.is_empty() {
        return Err(invalid(
            "a guide rail that does not reach a station's plane: it must run the path's length",
        ));
    }
    roots.sort_by(f64::total_cmp);
    // the rail's side of the plane before the first root, between each two and after the last
    let (start, end) = ends.unwrap_or((0.0, 0.0));
    let mut sides = vec![start];
    for pair in roots.windows(2) {
        if let [a, b] = *pair {
            let between = rail.evaluate_point(k, a + 0.5 * (b - a))?;
            sides.push((between - p).dot(t));
        }
    }
    sides.push(end);
    let crossings: Vec<f64> = roots
        .into_iter()
        .zip(sides.windows(2))
        .filter(|(_, around)| {
            !matches!(**around, [before, after]
                if (before > 0.0 && after > 0.0) || (before < 0.0 && after < 0.0))
        })
        .map(|(x, _)| x)
        .collect();
    if crossings.is_empty() {
        return Err(invalid(
            "a guide rail touching a station's plane without crossing it",
        ));
    }
    Ok(crossings)
}

/// Every crossing of `rail` with the plane through `p` square to the unit `t`, touches left out
/// ([`rail_crossing_parameters`], whose refusals it has).
pub(crate) fn rail_crossings_all(
    k: &Kernel,
    rail: &Curve,
    p: Point3,
    t: Vec3,
) -> Result<Vec<(f64, Point3)>> {
    rail_crossing_parameters(k, rail, p, t)?
        .into_iter()
        .map(|x| Ok((x, rail.evaluate_point(k, x)?)))
        .collect()
}

/// The one crossing of `rail` with the plane through `p` square to the unit `t` inside the
/// parameter interval `bracket` (unordered endpoints). With none inside, the one the rail runs
/// on to from an end of the interval within a length of `reach`, proved: a rail meets its
/// sections within the loft's tolerance, so a station beside a section may cross it a hair past
/// there. A crossing near that end where the rail comes back after going away is not it.
pub(crate) fn rail_crossing_in(
    k: &Kernel,
    rail: &Curve,
    p: Point3,
    t: Vec3,
    bracket: (f64, f64),
    reach: f64,
) -> Result<(f64, Point3)> {
    /// The most pieces the rail is halved into to prove its length past the interval.
    const MOST_PIECES: usize = 1 << 10;
    let (lo, hi) = (bracket.0.min(bracket.1), bracket.0.max(bracket.1));
    let mut inside = Vec::new();
    let mut beside = Vec::new();
    for (x, hit) in rail_crossings_all(k, rail, p, t)? {
        if lo <= x && x <= hi {
            inside.push((x, hit));
            continue;
        }
        let past = if x < lo {
            Extent1d::from_min_max(x, lo)
        } else {
            Extent1d::from_min_max(hi, x)
        };
        if rail.proved_length_at_most(k, &past, reach, MOST_PIECES)? == Some(true) {
            beside.push((x, hit));
        }
    }
    let found = if inside.is_empty() { beside } else { inside };
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err(invalid(
            "a guide rail that does not cross a station's plane between the sections beside it",
        )),
        _ => Err(invalid(
            "a guide rail that crosses a station's plane more than once",
        )),
    }
}

/// How guide rails turn and size a section (SolidCraft's `rail_frame`): `along` (unit) turns
/// onto `along_to`, `across` (unit, square to `along`) onto `across_to` sized by `k`, and the
/// third way follows, sized by `k` ([`RailFit::Scale`]) or kept ([`RailFit::Stretch`]).
pub(crate) fn rail_frame(
    along: Vec3,
    across: Vec3,
    along_to: Vec3,
    across_to: Vec3,
    k: f64,
    fit: RailFit,
) -> Map {
    let k_other = match fit {
        RailFit::Scale => k,
        RailFit::Stretch => 1.0,
    };
    let (w0, w1) = (along.cross(across), along_to.cross(across_to));
    let map = |v: Vec3| {
        along_to * v.dot(along) + across_to * (k * v.dot(across)) + w1 * (k_other * v.dot(w0))
    };
    IDENTITY.map(map)
}

/// The stations of a sweep along `path` at the fractions `at` of its arc length, placing a
/// profile whose plane's normal is `profile_normal`, by `laws` (module docs).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a path or laws out of range (pieces not meeting, a corner
/// doubling back, a twist not finite, an end scale not finite and positive, a parallel
/// profile the path crosses at no more than `min_crossing`, a path along the orientation
/// direction (within `min_across`), a rail not crossing a station's plane exactly once (one
/// touching it, lying in it, or too near it to tell), rails meeting each other or the path),
/// fractions outside `[0, 1]`, a corner the path does not have, or more than `MAX_STATIONS`
/// stops; [`SolidError::Unsupported`] for rails along a path with corners and a rail with no
/// NURBS form; those of the rails' evaluations.
pub fn stations(
    k: &Kernel,
    path: &Path,
    profile_normal: Vec3,
    laws: &Laws<'_>,
    at: &[Stop],
) -> Result<Vec<Station>> {
    laws.check()?;
    if at.is_empty() || at.len() > MAX_STATIONS {
        return Err(invalid("1 to MAX_STATIONS stations"));
    }
    if at
        .iter()
        .any(|s| matches!(s, Stop::At(u) if !(0.0..=1.0).contains(u)))
    {
        return Err(invalid("a station's fraction outside [0, 1]"));
    }
    let measured = path.measure()?;
    let n = unit(profile_normal, "a profile normal of no length")?;
    let (p0, t0, _, _) = locate(&measured, Stop::At(0.0))?;
    let axis = if n.dot(t0) < 0.0 { n * -1.0 } else { n };
    if !laws.rails.is_empty() {
        return railed(k, &measured, laws, at, p0, t0);
    }
    let mut out = Vec::new();
    for &stop in at {
        let u = fraction_of(&measured, stop)?;
        let (p, t, transport, at_corner) = locate(&measured, stop)?;
        let turn = match laws.orientation {
            Orientation::Perpendicular => transport,
            Orientation::Parallel => {
                // the angle between the tangent and the plane is asin(t . axis)
                if t.dot(axis) <= det::sin(laws.min_crossing) {
                    return Err(invalid(
                        "a parallel profile the path does not cross by the least angle asked",
                    ));
                }
                IDENTITY
            }
            Orientation::Direction(d) => {
                let frame = |t: Vec3| -> Result<Map> {
                    let d = unit(d, "an orientation direction of no length")?;
                    // |across| is the sine of the angle between the tangent and the direction
                    let across = d - t * t.dot(d);
                    if across.length() <= laws.min_across {
                        return Err(invalid("a path running along the orientation direction"));
                    }
                    let r = unit(across, "a path running along the orientation direction")?;
                    Ok([t, r, t.cross(r)])
                };
                let (f0, fi) = (frame(t0)?, frame(t)?);
                compose(&fi, &transpose_rotation(&f0))
            }
        };
        let (sin, cos) = det::sin_cos(laws.twist * u);
        let scale = 1.0 + (laws.end_scale - 1.0) * u;
        let shape = |v: Vec3| {
            let along = axis * v.dot(axis);
            let r = (v - along) * scale;
            along + r * cos + axis.cross(r) * sin
        };
        let mut m = IDENTITY.map(|e| apply(&turn, shape(e)));
        if laws.orientation != Orientation::Parallel {
            if let Some(Corner {
                mitre: Some((b, s)),
                ..
            }) = at_corner
            {
                for c in &mut m {
                    *c += b * ((s - 1.0) * c.dot(b));
                }
            }
        }
        out.push(Station { at: p, m });
    }
    Ok(out)
}

/// The stations shaped by guide rails (module docs).
fn railed(
    k: &Kernel,
    measured: &Measured,
    laws: &Laws<'_>,
    at: &[Stop],
    s0: Point3,
    t0: Vec3,
) -> Result<Vec<Station>> {
    if measured.pieces.iter().any(|(_, _, _, c)| c.mitre.is_some()) {
        return Err(unsupported("guide rails along a path with corners"));
    }
    let near = |d: Vec3| d.length() <= 1e-9 * (1.0 + measured.total);
    let across_at = |stop: Stop| -> Result<(Point3, Vec3, Point3, Vec3)> {
        let (p, t, _, _) = locate(measured, stop)?;
        let mut hits = Vec::new();
        for rail in &laws.rails {
            hits.push(rail_crossing(k, rail, p, t)?.1);
        }
        let (anchor, v) = match hits.as_slice() {
            [r] => (p, *r - p),
            [a, b] => (*a, *b - *a),
            _ => return Err(invalid("one or two guide rails")),
        };
        Ok((p, t, anchor, v - t * v.dot(t)))
    };
    let (_, _, a0, d0) = across_at(Stop::At(0.0))?;
    if near(d0) {
        return Err(invalid(
            "a guide rail starting on the path, or two starting at one point",
        ));
    }
    let u0 = unit(d0, "a guide rail's start")?;
    let mut out = Vec::new();
    for &stop in at {
        let (_, t, anchor, d) = across_at(stop)?;
        if near(d) {
            return Err(invalid(
                "a guide rail meeting the path, or two meeting: the profile shrinks to nothing",
            ));
        }
        let ud = unit(d, "a guide rail's direction across")?;
        let m = rail_frame(t0, u0, t, ud, d.length() / d0.length(), laws.rail_fit);
        // the anchor's start lands on the anchor
        out.push(Station {
            at: anchor - apply(&m, a0 - s0),
            m,
        });
    }
    Ok(out)
}

// Reserve at most 1/16 of the existing G1 angular budget across MAX_PIECES.
// The same relative budget controls length integration and inversion; neither sets a new
// geometric coincidence tolerance. All integrands evaluate the exact rational curve.
const SPLINE_ACCURACY: f64 = G1_TANGENTS / (16.0 * MAX_PIECES as f64);

/// The accuracy (radians) of a spline's total turn where its curvature has a zero: far below
/// the degree a station is given for.
const TURN_ACCURACY: f64 = 1e-6;

/// The accuracy of a spline's frame at a bend too sharp for [`SPLINE_ACCURACY`]: a hundredth of
/// what two tangents may differ by and still meet.
const BENT_FRAME_ACCURACY: f64 = G1_TANGENTS / 100.0;

/// The rotation-minimizing transport from the start of `span` to its parameter `u`, where `span`
/// is flat within `tol` (`None` where it is not, or is straight): in a plane that is the turn
/// about the plane's normal from the one tangent to the other, however the curve bends between.
fn flat_transport(span: &NurbCurve, u: f64, tol: f64) -> Result<Option<Map>> {
    let flat = span.is_planar(tol)?;
    let (true, Some((_, normal))) = (flat.flat, flat.plane) else {
        return Ok(None);
    };
    let (from, _) = spline_derivatives(span, span.param_bounds().0)?;
    let (to, _) = spline_derivatives(span, u)?;
    let angle = det::atan2(normal.dot(from.cross(to)), from.dot(to));
    Ok(Some(rotation(normal, angle)))
}

fn spline_derivatives(c: &NurbCurve, u: f64) -> Result<(Vec3, Vec3)> {
    use crate::nurbs::knots::Side;
    let d = c.derivs(u, Side::Right, 2)?;
    match (d.get(1), d.get(2)) {
        (Some(v), Some(a)) if finite(*v) && finite(*a) && v.length() > 0.0 => Ok((*v, *a)),
        _ => Err(invalid(
            "a degenerate spline centerline: zero or non-finite derivative",
        )),
    }
}

fn spline_integral(
    c: &NurbCurve,
    a: f64,
    b: f64,
    accuracy: f64,
    rate: Option<f64>,
    mut f: impl FnMut(&NurbCurve, f64) -> Result<f64>,
) -> Result<f64> {
    use solidcore_kernel::mass::integrator::{OdeIntegrator, OdeOptions};
    let mut sum = 0.0;
    // Integrate separately over knot spans: derivative jumps never straddle a quadrature step.
    for span in c.decompose_bez()? {
        let (lo, hi) = span.param_bounds();
        let (lo, hi) = (lo.max(a), hi.min(b));
        if lo < hi {
            // Normalise every non-empty span so a tiny knot interval cannot be
            // mistaken for a zero-length integration domain.
            let width = hi - lo;
            if rate.is_none() {
                sum += solidcore_kernel::mass::integrator::integrate(0.0, 1.0, accuracy, |s| {
                    Ok(f(&span, lo + width * s)? * width)
                })?;
                continue;
            }
            let mut value = [0.0];
            OdeIntegrator::default().integrate(
                &mut value,
                0.0,
                1.0,
                OdeOptions {
                    accuracy,
                    initial_step: 0.1,
                    minimum_step: 1.0 / 100_000_000.0,
                    scale: None,
                    quadrature: true,
                    rounding: None,
                    rate: rate.map(|r| r * width),
                },
                |s, _, dy| {
                    if let Some(out) = dy.first_mut() {
                        *out = f(&span, lo + width * s)? * width;
                    }
                    Ok(())
                },
            )?;
            let [integral] = value;
            sum += integral;
        }
    }
    Ok(sum)
}

fn spline_length(c: &NurbCurve, a: f64, b: f64) -> Result<f64> {
    spline_integral(c, a, b, SPLINE_ACCURACY, None, |span, u| {
        Ok(spline_derivatives(span, u)?.0.length())
    })
}

fn spline_plane_roots(c: &NurbCurve, origin: Point3, n: Vec3) -> Result<Vec<f64>> {
    let mut roots = Vec::new();
    for span in c.decompose_bez()? {
        let (a, b) = span.param_bounds();
        let coeff: Vec<f64> = span
            .cpts()
            .iter()
            .map(|p| {
                let w = if p.w == NOW { 1.0 } else { p.w };
                let d = (p.x - origin.x * w) * n.x
                    + (p.y - origin.y * w) * n.y
                    + (p.z - origin.z * w) * n.z;
                let size = (p.x.abs() + origin.x.abs() * w) * n.x.abs()
                    + (p.y.abs() + origin.y.abs() * w) * n.y.abs()
                    + (p.z.abs() + origin.z.abs() * w) * n.z.abs();
                if d.abs() <= gamma(5) * size * (1.0 + gamma(6)) {
                    0.0
                } else {
                    d
                }
            })
            .collect();
        if coeff.iter().all(|x| *x == 0.0) {
            return Err(invalid(
                "a spline centerline piece lying in the section plane",
            ));
        }
        let mut found = Vec::new();
        let mut work = MAX_SUBDIVISIONS;
        if !bernstein_roots(&coeff, 0.0, 1.0, MAX_DEPTH, &mut work, &mut found) {
            return Err(invalid(
                "a spline centerline plane crossing could not be isolated",
            ));
        }
        for t in found {
            roots.push(if t == 0.0 {
                a
            } else if t == 1.0 {
                b
            } else {
                a + (b - a) * t
            });
        }
    }
    roots.sort_by(f64::total_cmp);
    roots.dedup();
    Ok(roots)
}

fn check_spline(c: &NurbCurve) -> Result<()> {
    use crate::nurbs::knots::Side;
    c.counts_are_valid()?;
    if c.cpts()
        .iter()
        .any(|p| ![p.x, p.y, p.z, p.w].iter().all(|x| x.is_finite()))
    {
        return Err(invalid(
            "a spline centerline with non-finite control points",
        ));
    }
    if let Some(first) = c.cpts().first() {
        if c.cpts()
            .iter()
            .all(|p| p.x == first.x && p.y == first.y && p.z == first.z && p.w == first.w)
        {
            return Err(invalid("a degenerate spline centerline: stationary span"));
        }
    }
    c.weights_are_valid()?;
    c.knot_vector()?;
    let (a, b) = c.param_bounds();
    if !(a.is_finite() && b.is_finite() && a < b) {
        return Err(invalid("a degenerate spline centerline domain"));
    }
    let derivative = c.rat_first_deriv()?;
    // Positive-weight rational Bezier curves lie in their control hull. Certify
    // that the derivative hull excludes zero in at least one coordinate. Subdivision
    // resolves rotating tangents without mistaking a zero of one coordinate for a cusp.
    let mut pending: Vec<_> = derivative
        .decompose_bez()?
        .into_iter()
        .map(|span| (span, MAX_DEPTH))
        .collect();
    let mut work = MAX_SUBDIVISIONS;
    while let Some((span, depth)) = pending.pop() {
        let excludes_zero = (0..3).any(|axis| {
            let values = || {
                span.cpts().iter().map(move |p| match axis {
                    0 => p.x,
                    1 => p.y,
                    _ => p.z,
                })
            };
            values().all(|v| v > 0.0) || values().all(|v| v < 0.0)
        });
        if excludes_zero {
            continue;
        }
        let (lo, hi) = span.param_bounds();
        for u in [lo, hi] {
            unit(
                span.eval(u, Side::Right)?,
                "a degenerate spline centerline: stationary point or span",
            )?;
        }
        if depth == 0 || work == 0 {
            return Err(invalid(
                "spline centerline regularity could not be certified near a stationary point",
            ));
        }
        work -= 1;
        let (left, right) = span.split(lo + (hi - lo) * 0.5)?;
        pending.push((right, depth - 1));
        pending.push((left, depth - 1));
    }
    for &u in c.knots() {
        if u > a && u < b {
            let left = c.eval_tangent(u, Side::Left)?;
            let right = c.eval_tangent(u, Side::Right)?;
            if left.0.distance(right.0) > 1e-9 * (1.0 + left.0.length())
                || (unit(left.1, "a degenerate spline centerline tangent")?
                    - unit(right.1, "a degenerate spline centerline tangent")?)
                .length()
                    > G1_TANGENTS
            {
                return Err(invalid(
                    "a non-G1 spline centerline: its knot tangents do not meet",
                ));
            }
        }
    }
    spline_derivatives(c, a)?;
    spline_derivatives(c, b)?;
    Ok(())
}

fn spline_at(c: &NurbCurve, f: f64) -> Result<(Point3, Vec3, Map)> {
    use crate::nurbs::knots::Side;
    use solidcore_kernel::mass::integrator::{OdeIntegrator, OdeOptions};
    let (a, b) = c.param_bounds();
    let total = spline_length(c, a, b)?;
    let target = total * f;
    let (mut lo, mut hi) = (a, b);
    let mut u = if f == 0.0 { a } else { b };
    if f > 0.0 && f < 1.0 {
        for _ in 0..64 {
            u = lo + (hi - lo) * 0.5;
            let length = spline_length(c, a, u)?;
            if (length - target).abs() <= SPLINE_ACCURACY * total {
                break;
            }
            if length < target {
                lo = u;
            } else {
                hi = u;
            }
        }
    }
    // Bishop transport: R' = [T x T'] R. This is the differential form of the
    // rotation-minimizing transport used in closed form by the line and arc pieces.
    // Integrate R-I because the existing integrator starts its unknown at zero.
    let mut delta = [0.0; 9];
    for span in c.decompose_bez()? {
        let (from, to) = span.param_bounds();
        let to = to.min(u);
        if from >= to {
            continue;
        }
        let width = to - from;
        let initial = delta;
        let transport = |accuracy: f64| -> Result<[f64; 9]> {
            let mut step = [0.0; 9];
            OdeIntegrator::default().integrate(
                &mut step,
                0.0,
                1.0,
                OdeOptions {
                    accuracy,
                    initial_step: 1.0,
                    minimum_step: 0.0,
                    scale: Some(&[1.0; 9]),
                    quadrature: false,
                    rounding: None,
                    rate: None,
                },
                |s, y, dy| {
                    let (v, d) = spline_derivatives(&span, from + width * s)?;
                    let omega = v.cross(d) / v.length_squared() * width;
                    for (j, (values, out)) in
                        y.chunks_exact(3).zip(dy.chunks_exact_mut(3)).enumerate()
                    {
                        let offset = j * 3;
                        let get = |k| {
                            values.get(k).copied().unwrap_or(0.0)
                                + initial.get(offset + k).copied().unwrap_or(0.0)
                                + if j == k { 1.0 } else { 0.0 }
                        };
                        let rate = omega.cross(Vec3::new(get(0), get(1), get(2)));
                        for (dst, src) in out.iter_mut().zip([rate.x, rate.y, rate.z]) {
                            *dst = src;
                        }
                    }
                    Ok(())
                },
            )?;
            Ok(step)
        };
        // At a sharp bend [`SPLINE_ACCURACY`] is below what the samples' rounding leaves, and the
        // integration gives up. A flat span needs none.
        let step = match transport(SPLINE_ACCURACY) {
            Err(e) if matches!(e.mass_failure(), Some(MassFailure::StepControl)) => {
                match flat_transport(&span, to, SPLINE_ACCURACY * total)? {
                    Some(m) => {
                        let mut step = [0.0; 9];
                        for ((out, start), e) in step
                            .chunks_exact_mut(3)
                            .zip(initial.chunks_exact(3))
                            .zip(IDENTITY)
                        {
                            if let [x, y, z] = start {
                                let v = e + Vec3::new(*x, *y, *z);
                                let d = apply(&m, v) - v;
                                for (dst, src) in out.iter_mut().zip([d.x, d.y, d.z]) {
                                    *dst = src;
                                }
                            }
                        }
                        step
                    }
                    None => transport(BENT_FRAME_ACCURACY)?,
                }
            }
            step => step?,
        };
        for (value, increment) in delta.iter_mut().zip(step) {
            *value += increment;
        }
    }
    let mut map = IDENTITY;
    for (axis, d) in map.iter_mut().zip(delta.chunks_exact(3)) {
        let [x, y, z] = d else {
            return Err(invalid("spline frame dimensions"));
        };
        *axis += Vec3::new(*x, *y, *z);
    }
    Ok((
        Point3::ZERO + c.eval(u, Side::Right)?,
        unit(
            spline_derivatives(c, u)?.0,
            "a degenerate spline centerline tangent",
        )?,
        map,
    ))
}

/// Prove that analytic rails are constant translations carried unchanged by the path's
/// rotation-minimising frame. This compares every defining point, never samples a curve.
/// A translation must be square to each line and parallel to every bend axis. Consequently
/// its station-plane crossing is the translated path point and both rail fits are rigid.
/// Comparisons allow only floating-point rounding (32 operations on the defining coordinates).
#[must_use]
pub fn rigid_translated_rails(path: &[Piece], rails: &[Vec<Piece>]) -> bool {
    if path.is_empty() || path.len() > MAX_PIECES || rails.is_empty() || rails.len() > 2 {
        return false;
    }
    // A spline's rail is not compared here, so it is not proved.
    let start = |p: &Piece| match *p {
        Piece::Spline(_) => None,
        Piece::Line { a, .. } => Some(a),
        Piece::Arc { start, .. } | Piece::Helix { start, .. } => Some(start),
    };
    let Some(first) = path.first().and_then(start) else {
        return false;
    };
    let mut offsets = Vec::new();
    for rail in rails {
        let Some(r0) = rail.first().and_then(start) else {
            return false;
        };
        let d = r0 - first;
        let near = |v: Vec3, size: f64| v.length() <= 32.0 * f64::EPSILON * size;
        if !finite(d) || d.length() == 0.0 || rail.len() != path.len() {
            return false;
        }
        for (p, r) in path.iter().zip(rail) {
            let (Some(from), Some(to)) = (start(p), start(r)) else {
                return false;
            };
            let size = from.length() + to.length() + d.length();
            match (p, r) {
                (&Piece::Line { a, b }, &Piece::Line { a: ra, b: rb }) => {
                    let perpendicular =
                        d.dot(b - a).abs() <= 32.0 * f64::EPSILON * d.length() * (b - a).length();
                    if !near(ra - a - d, size)
                        || !near(rb - b - d, size + b.length() + rb.length())
                        || !perpendicular
                    {
                        return false;
                    }
                }
                (
                    &Piece::Arc {
                        centre,
                        axis,
                        start,
                        angle,
                    },
                    &Piece::Arc {
                        centre: rc,
                        axis: rx,
                        start: rs,
                        angle: ra,
                    },
                ) => {
                    if axis != rx
                        || angle != ra
                        || !near(rs - start - d, size)
                        || !near(rc - centre - d, size + centre.length() + rc.length())
                        || !near(d.cross(axis), d.length() * axis.length())
                    {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        offsets.push(d);
    }
    !matches!(offsets.as_slice(), [a, b] if (*a - *b).length() <= 32.0 * f64::EPSILON * (a.length() + b.length()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::{CPoint, NOW};

    /// The cubic (0,0) (1,1) (2,-1) (3,0) leaves at 45 degrees, turns to -atan(1/2) at its
    /// middle, where its curvature is zero, and back to 45: its turn is 2 (atan 1 + atan 1/2).
    /// The kink there in the curvature's size used to stop the sweep.
    #[test]
    fn a_spline_that_bends_the_other_way_has_its_whole_turn() {
        let net = [(0.0, 0.0), (1.0, 1.0), (2.0, -1.0), (3.0, 0.0)]
            .map(|(x, y)| CPoint::from_point(Vec3::new(x, y, 0.0)));
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let piece = Piece::Spline(NurbCurve::new(net.to_vec(), 3, knots).unwrap());
        let want = 2.0 * (det::atan(1.0) + det::atan(0.5));
        let turn = piece.tangent_turn().unwrap();
        assert!((turn - want).abs() < 2e-6, "{turn} vs {want}");
    }

    /// A flat cubic in a tilted plane, bending both ways, whose last tangent is square to its first:
    /// turning its frame in the plane gives the frame the integration gives, and carries the first
    /// tangent to the last. One that leaves its plane has no such turn.
    #[test]
    fn a_flat_spline_s_frame_is_turned_in_its_plane() {
        let (x, y) = (Vec3::new(0.6, 0.0, 0.8), Vec3::new(0.0, 1.0, 0.0));
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let flat = [(0.0, 0.0), (1.0, 1.0), (2.0, -1.0), (3.0, -2.0)];
        let curve = |lift: f64| {
            let mut net = flat.map(|(a, b)| x * a + y * b);
            net[3] += x.cross(y) * lift;
            NurbCurve::new(net.map(CPoint::from_point).to_vec(), 3, knots.clone()).unwrap()
        };
        let c = curve(0.0);
        let turned = flat_transport(&c, 1.0, 1e-12).unwrap().unwrap();
        let (_, last, integrated) = spline_at(&c, 1.0).unwrap();
        for (a, b) in turned.iter().zip(integrated) {
            assert!((*a - b).length() < 1e-10, "{turned:?} != {integrated:?}");
        }
        let first = spline_derivatives(&c, 0.0).unwrap().0.unitize().unwrap();
        assert!(first.dot(last).abs() < 1e-14);
        assert!((apply(&turned, first) - last).length() < 1e-14);
        assert!(flat_transport(&curve(0.1), 1.0, 1e-12).unwrap().is_none());
    }

    /// Two cubics in space whose frames the integration cannot take to [`SPLINE_ACCURACY`]: each
    /// arrives as a rotation that carries the first tangent to the last.
    #[test]
    fn a_spline_s_frame_passes_a_sharp_bend_in_space() {
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        for net in [
            [
                [4.86, 2.14, 1.84],
                [0.69, 8.41, 2.91],
                [1.64, 0.56, 7.99],
                [3.24, 8.52, 0.11],
            ],
            [
                [2.07, 5.49, 3.88],
                [1.46, 9.7, 3.0],
                [5.48, 1.33, 6.04],
                [3.65, 1.96, 4.33],
            ],
        ] {
            let points = net.map(|[x, y, z]| CPoint::from_point(Vec3::new(x, y, z)));
            let c = NurbCurve::new(points.to_vec(), 3, knots.clone()).unwrap();
            let (_, last, m) = spline_at(&c, 1.0).unwrap();
            let first = spline_derivatives(&c, 0.0).unwrap().0.unitize().unwrap();
            assert!((apply(&m, first) - last).length() < 1e-8, "{net:?}: {m:?}");
            let [x, y, z] = m;
            assert!((x.cross(y) - z).length() < 1e-8, "{net:?}: {m:?}");
            for (a, b) in [(x, y), (y, z), (z, x)] {
                assert!(
                    a.dot(b).abs() < 1e-8 && (a.length() - 1.0).abs() < 1e-8,
                    "{net:?}: {m:?}"
                );
            }
        }
    }

    #[test]
    fn a_tiny_last_spline_span_does_not_repeat_the_frame_rotation() {
        // The first quadratic turns from +x to (1,1,0). The last span is
        // straight along that tangent, so its exact transport is the identity,
        // even though its parameter width is below the integrator's raw-domain guard.
        let knot = 1.0 - 1e-13;
        let points = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
            CPoint::new(2.0, 1.0, 0.0, NOW),
        ];
        let before =
            NurbCurve::new(points.clone(), 2, vec![0.0, 0.0, 0.0, knot, knot, knot]).unwrap();
        let mut points = points;
        points.push(CPoint::new(3.0, 2.0, 0.0, NOW));
        points.push(CPoint::new(4.0, 3.0, 0.0, NOW));
        let full =
            NurbCurve::new(points, 2, vec![0.0, 0.0, 0.0, knot, knot, 1.0, 1.0, 1.0]).unwrap();
        let (_, _, expected) = spline_at(&before, 1.0).unwrap();
        let (_, _, actual) = spline_at(&full, 1.0).unwrap();
        for (a, b) in actual.iter().zip(expected) {
            assert!((*a - b).length() < 1e-10, "{actual:?} != {expected:?}");
        }
    }

    #[test]
    fn a_tiny_last_spline_span_keeps_its_length_and_stations() {
        let knot = 1.0 - 1e-13;
        let curve = NurbCurve::new(
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(2.0, 1.0, 0.0, NOW),
                CPoint::new(3.0, 2.0, 0.0, NOW),
                CPoint::new(4.0, 3.0, 0.0, NOW),
            ],
            2,
            vec![0.0, 0.0, 0.0, knot, knot, 1.0, 1.0, 1.0],
        )
        .unwrap();
        // First span: B(t) = (2t, t², 0), 0 <= t <= 1, so its length
        // is integral 2 sqrt(1+t²) dt = sqrt(2) + ln(1+sqrt(2)).
        // The final straight span adds |(4,3,0)-(2,1,0)| = 2 sqrt(2).
        let root2 = det::sqrt(2.0);
        let expected = 3.0 * root2 + det::ln(1.0 + root2);
        let length = Piece::Spline(curve.clone()).length().unwrap();
        assert!((length - expected).abs() < 1e-9 * expected);
        for f in [0.99, 0.999, 0.9999] {
            let (at, _, _) = spline_at(&curve, f).unwrap();
            assert!(at.x > 3.9 && at.y > 2.9, "f={f}: {at:?}");
            assert!((at.x - at.y - 1.0).abs() < 1e-12);
        }
    }
}

#[cfg(test)]
mod rigid_rail_tests {
    use super::*;

    #[test]
    fn rigid_rail_certificate_checks_definitions_between_ends() {
        let path = vec![Piece::Arc {
            centre: Vec3::ZERO,
            axis: Vec3::Z,
            start: Vec3::X * 40.0,
            angle: std::f64::consts::FRAC_PI_6,
        }];
        let rail = vec![Piece::Arc {
            centre: Vec3::Z * 10.0,
            axis: Vec3::Z,
            start: Vec3::X * 40.0 + Vec3::Z * 10.0,
            angle: std::f64::consts::FRAC_PI_6,
        }];
        assert!(rigid_translated_rails(&path, std::slice::from_ref(&rail)));
        let mut changed = rail;
        if let Some(Piece::Arc { centre, .. }) = changed.first_mut() {
            *centre += Vec3::X * 0.001;
        }
        assert!(!rigid_translated_rails(&path, &[changed]));
        // A radial translation is not invariant under the bend's rotations.
        let radial = vec![Piece::Arc {
            centre: Vec3::X * 10.0,
            axis: Vec3::Z,
            start: Vec3::X * 50.0,
            angle: std::f64::consts::FRAC_PI_6,
        }];
        assert!(!rigid_translated_rails(&path, &[radial]));
    }
}
