//! A wall between two faces of any surface kind, and the surface halfway through it: the ball
//! that touches both faces, and whether one face is the other's offset. The geometry under a
//! mid-surface of a wall whose faces are not two planes or two coaxial cylinders
//! ([`face_pair`](crate::surface::face_pair) and
//! [`face_pair_cylinder`](crate::surface::face_pair_cylinder) give those in closed form).
//!
//! **The mid-surface.** A wall is the material between two faces `A` and `B` whose outward
//! normals point apart. Its mid-surface is the set of points as far from `A` as from `B`: the
//! centres of the largest balls in the wall that touch both. Read over `A`, the ball that touches
//! `A` at `p = A(u, v)` from the material side has its centre at `c(r) = p - r n`, `n` the
//! outward unit normal there, and its radius `r` is the root of
//! `g(r) = d(c(r), B) - r` ([`medial_ball`]). `g(0) = d(p, B) > 0`, and `g` falls as `r` grows:
//! its derivative is `-(e . n) - 1 <= 0`, `e` the unit vector from the foot on `B` to `c` (the
//! distance to `B` grows by at most the step), so the root is unique and a bracketed search finds
//! it from no guess. The wall is `2 r` thick there, and the mid-surface is
//! `M(u, v) = A(u, v) - r(u, v) n(u, v)`: in `A`'s own parameters, so `A`'s trims, holes and seams
//! are `M`'s.
//!
//! **The offset wall.** Where `B` is `A`'s offset by `-t` into the material, `r = t / 2`
//! everywhere and `M` is `A`'s offset by `-t / 2`: exactly, while `t / 2` stays inside the
//! offset's reach (below the least radius of curvature on the material side,
//! `docs/offset-and-shell.md` §4). Parallel planes, coaxial cylinders, concentric spheres, coaxial
//! cones of one half-angle and tori of one centre, axis and major radius are such walls, and so is
//! every sheet a thicken or a shell makes. [`offset_relation`] decides whether a wall is one:
//! - in closed form for two analytic faces ([`analytic_thickness`]): exact, with a bound from how
//!   far the two lie from exactly aligned over the wall (0 when they are);
//! - by definition, when one face carries an [`OffsetDefinition`] whose base is the other face's
//!   surface, or both carry one on one base (a thicken's or a shell's sheet): exact, within the
//!   definitions' own certified bounds. On one base, the two bases' normals' sense comes from the
//!   proof that they are one surface, never from a reading;
//! - otherwise by a proof (`A` the face without a definition, where one has one): `G`, the
//!   certified offset of `A` by the wall's thickness `t`
//!   ([`certified_offset`]: within `e_G` of `A - t n`), lies within `e_P` of `B`
//!   ([`certify_nurbs_within_tolerance`]: a Bernstein convex-hull bound in both directions, no
//!   sampling). `B` then lies within `e = e_G + e_P` (with each face's own certified bound) of
//!   `A`'s offset by `-t`.
//!
//! **The bound.** With `B` within `e` of `O = A - t n`, a centre `c = p - r n` inside `O`'s reach
//! has `d(c, O) = t - r`, so `g(r)` lies in `[t - 2 r - e, t - 2 r + e]` and its root in
//! `[(t - e) / 2, (t + e) / 2]`: the wall is `t ± e` thick everywhere, and `A`'s offset by `-t / 2`
//! is within `e / 2` of the mid-surface. That is the bound a mid-sheet built that way carries.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::blend::fillet_section::station::as_b_spline;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::geom::Rectangle;
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::nurbs::srf_tool::p1::{extract_patch, insert_knots};
use crate::offset::construction::sheets::certified_offset;
use crate::surface::bspline_coincide::{
    certify_nurbs_full_coincidence_map, certify_nurbs_within_tolerance,
};
use crate::surface::face_evaluation as fe;
use crate::surface::face_surface::FaceSurface;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::offset_definition::OffsetDefinition;
use crate::surface::procedural_blend::BlendRef;
use crate::surface::surface::{Surface, SurfaceKind};

const OP_BALL: &str = "surface::offset_wall::medial_ball";
const OP_RELATION: &str = "surface::offset_wall::offset_relation";

/// The most steps [`medial_ball`] takes: each either a Newton step inside the bracket or a
/// bisection of it, so 60 bisections alone shrink any bracket below the rounding of its ends.
pub const MAX_BALL_STEPS: u32 = 60;

/// One side of a wall: a face's surface over its parameter box, and which way its outward normal
/// runs.
#[derive(Debug, Clone, Copy)]
pub struct Side<'a> {
    /// The face's surface and parameter box.
    pub face: &'a FaceSurface,
    /// `1.0` where the face's outward normal is its surface's normal ([`fe::normal`]), `-1.0`
    /// where the face uses its surface the other way round.
    pub outward: f64,
}

impl Side<'_> {
    /// The outward unit normal at `uv`.
    fn normal(&self, k: &Kernel, uv: [f64; 2]) -> Result<Vec3> {
        Ok(fe::normal(k, self.face, uv)? * self.outward)
    }
}

/// The ball inside a wall that touches its first face at a given point and its second face
/// ([`medial_ball`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ball {
    /// Its radius: half the wall's thickness there.
    pub radius: f64,
    /// Its centre: a point of the mid-surface.
    pub centre: Point3,
    /// Where it touches the first face.
    pub on_first: Point3,
    /// Where it touches the second face's surface: the centre's nearest point on it, over the
    /// face's parameter box.
    pub contact: Point3,
    /// The contact's parameters on the second face.
    pub contact_uv: [f64; 2],
    /// The dot product of the two faces' outward unit normals at the two points: `-1` where they
    /// point straight apart (a wall of even thickness), larger as they lean toward each other.
    pub opposed: f64,
    /// Whether the ball touches the second face's surface square: the line from the contact to
    /// the centre runs along the surface's normal there (within [`SQUARE_SINE`]). A contact held on
    /// a side of the face's parameter box, where the ball reaches past the surface's end, is not.
    pub square: bool,
}

/// The sine of the largest angle between a ball's radius at its contact and the surface's normal
/// there for the ball to touch the surface square ([`Ball::square`]): far above the nearest-point
/// search's own convergence, far below any angle a surface's end makes.
pub const SQUARE_SINE: f64 = 1e-6;

/// Whether the ball of centre `c` touches the surface at `contact`, whose unit normal is `n`,
/// square ([`Ball::square`]).
fn touches_square(c: Point3, contact: Point3, n: Vec3) -> bool {
    let e = c - contact;
    let len = e.length();
    len <= f64::EPSILON || e.cross(n).length() <= SQUARE_SINE * len
}

/// The ball inside the wall that touches `a` at its parameters `uv` from the material side and
/// touches `b` (module docs): the root of `g(r) = d(p - r n, b) - r` in `(0, reach]`, found by
/// Newton steps kept inside a bracket that every step narrows (a bisection where Newton would
/// leave it), from `guess` on `b`. The distance to `b` is the nearest point of `b`'s surface over
/// its parameter box ([`fe::nearest`]), each search seeded from the last foot: a local search,
/// which [`crate::query::offset_wall::ball_clear_of`] proves where it matters.
///
/// `Ok(None)` is an answer: `p` already lies on `b` (no wall), or no ball of radius up to `reach`
/// touches `b` (no face across within `2 reach`).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` or `slack` that is not finite and positive, or a
/// side whose `outward` is not `1` or `-1`; `NotConverged` past [`MAX_BALL_STEPS`]; those of the
/// evaluations and of the nearest-point searches.
pub fn medial_ball(
    k: &Kernel,
    a: &Side<'_>,
    uv: [f64; 2],
    b: &Side<'_>,
    guess: [f64; 2],
    reach: f64,
    slack: f64,
) -> Result<Option<Ball>> {
    let bad = |reason| SolidError::invalid_input(OP_BALL, reason);
    if !(reach.is_finite() && reach > 0.0 && slack.is_finite() && slack > 0.0) {
        return Err(bad("a reach and a slack that are finite and positive"));
    }
    for s in [a, b] {
        if s.outward != 1.0 && s.outward != -1.0 {
            return Err(bad("a side's outward sense must be 1 or -1"));
        }
    }
    let p = fe::point(k, a.face, uv)?;
    let n = a.normal(k, uv)?;
    let inward = n * -1.0;
    let mut foot = fe::nearest(k, b.face, p, guess)?;
    if foot.distance <= slack {
        return Ok(None);
    }
    // g at the far end of the bracket: still positive, no ball within reach touches b
    let far = fe::nearest(k, b.face, p + inward * reach, foot.uv)?;
    if far.distance - reach > 0.0 {
        return Ok(None);
    }
    let (mut lo, mut hi) = (0.0_f64, reach);
    // two walls straight apart: g(r) = d0 - 2 r, root d0 / 2
    let mut r = (0.5 * foot.distance).min(reach);
    let stop = 4.0 * f64::EPSILON * (1.0 + reach);
    for _ in 0..MAX_BALL_STEPS {
        k.check_cancelled(OP_BALL)?;
        let c = p + inward * r;
        foot = fe::nearest(k, b.face, c, foot.uv)?;
        let g = foot.distance - r;
        if g > 0.0 {
            lo = r;
        } else {
            hi = r;
        }
        if g.abs() <= stop || hi - lo <= stop {
            let contact_n = b.normal(k, foot.uv)?;
            return Ok(Some(Ball {
                radius: r,
                centre: c,
                on_first: p,
                contact: foot.point,
                contact_uv: foot.uv,
                opposed: n.dot(contact_n),
                square: touches_square(c, foot.point, contact_n),
            }));
        }
        // g' = e . inward - 1, e the unit vector from the foot to the centre (the centre moves
        // along `inward`, and the distance grows at the rate it moves away from the foot)
        let slope = if foot.distance > 0.0 {
            ((c - foot.point) * (1.0 / foot.distance)).dot(inward) - 1.0
        } else {
            -1.0
        };
        let newton = if slope < -f64::EPSILON {
            r - g / slope
        } else {
            f64::NAN
        };
        r = if newton > lo && newton < hi {
            newton
        } else {
            0.5 * (lo + hi)
        };
    }
    Err(SolidError::NotConverged {
        operation: OP_BALL,
        iterations: MAX_BALL_STEPS,
    })
}

/// How a wall's two faces relate ([`offset_relation`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Relation {
    /// The second face is the first's offset by `thickness` into the material, by closed form or
    /// by definition: the wall is `thickness ± bound` thick everywhere, `bound` the faces'
    /// certified bounds against their definitions, or for analytic faces how far from exactly
    /// aligned they lie over the wall (0 for faces aligned exactly).
    Exact {
        /// The wall's thickness.
        thickness: f64,
        /// The certified bound on how far the wall's thickness departs from `thickness`.
        bound: f64,
    },
    /// The second face is proved within `bound` of the first's offset by `thickness`: the wall is
    /// `thickness ± bound` thick everywhere.
    Certified {
        /// The wall's thickness the proof is about.
        thickness: f64,
        /// The proved bound on how far the wall's thickness departs from `thickness`.
        bound: f64,
    },
    /// Neither: not shown to be an offset wall within the budget (its thickness varies by more,
    /// its faces' parameters are not related as the proof needs, or a step was refused).
    Unproved,
}

impl Relation {
    /// The wall's thickness and the bound on how far it departs from it, for an offset wall.
    #[must_use]
    pub const fn thickness(&self) -> Option<(f64, f64)> {
        match *self {
            Self::Exact { thickness, bound } | Self::Certified { thickness, bound } => {
                Some((thickness, bound))
            }
            Self::Unproved => None,
        }
    }
}

/// The distance between two analytic surfaces that are offsets of one another, in closed form:
/// parallel planes (the distance between them), coaxial cones of one half-angle, cylinders among
/// them (the distance between their lines, `|r_b - r_a| / sqrt(1 + tan^2)` at one point of the
/// axis), concentric spheres (`|R_a - R_b|`), and tori of one centre, axis and major radius
/// (`|r_a - r_b|`). Parallel and on one line or point within the kernel's angular and zone
/// tolerances, as [`crate::surface::face_pair_cylinder::facing_cylinders`] reads coaxial
/// cylinders. `None` for two surfaces that are not, or not both analytic, or one on the other.
#[must_use]
pub fn analytic_thickness(k: &Kernel, a: &Surface, b: &Surface) -> Option<f64> {
    analytic_wall(k, a, b).map(|(t, _)| t)
}

/// [`analytic_thickness`], with how far the two surfaces are from exactly aligned, as the terms
/// of a bound on how far the wall's thickness departs from it over a span `s` (mm):
/// `offset + slope s`. `offset` is how far the centres or lines lie apart (and the tori's ring
/// radii differ), `slope` the sine of the angle between the normals or axes (and the cones'
/// tangents' difference). Both are 0 for surfaces aligned exactly.
fn analytic_wall(k: &Kernel, a: &Surface, b: &Surface) -> Option<(f64, [f64; 2])> {
    let (ia, ib) = (
        AnalyticSupport::of(a)?.implicit(),
        AnalyticSupport::of(b)?.implicit(),
    );
    let tol = k.tolerances;
    let sin_tol = det::sin(tol.ang_tol_rad());
    let zone = tol.zone_tol_3d;
    let parallel = |x: Vec3, y: Vec3| x.cross(y).length() <= sin_tol;
    let thickness: (f64, [f64; 2]) = match (ia, ib) {
        (
            Implicit::Plane {
                origin: oa,
                normal: na,
            },
            Implicit::Plane {
                normal: nb,
                origin: ob,
            },
        ) if parallel(na, nb) => ((ob - oa).dot(na).abs(), [0.0, na.cross(nb).length()]),
        (
            Implicit::Cone {
                origin: oa,
                axis: aa,
                radius: ra,
                tan_angle: ta,
            },
            Implicit::Cone {
                origin: ob,
                axis: ab,
                radius: rb,
                tan_angle: tb,
            },
        ) if parallel(aa, ab) && (ob - oa).cross(aa).length() <= zone => {
            // b's radius along a's axis, measured from a's origin: rb + tb ((oa - ob) . ab) + s tb h
            let s = if aa.dot(ab) < 0.0 { -1.0 } else { 1.0 };
            if (s * tb - ta).abs() > sin_tol {
                return None;
            }
            let rb_at_oa = rb + tb * (oa - ob).dot(ab);
            (
                (rb_at_oa - ra).abs() / (1.0 + ta * ta).sqrt(),
                [
                    (ob - oa).cross(aa).length(),
                    aa.cross(ab).length() + (s * tb - ta).abs(),
                ],
            )
        }
        (
            Implicit::Sphere {
                centre: ca,
                radius: ra,
            },
            Implicit::Sphere {
                centre: cb,
                radius: rb,
            },
        ) if (ca - cb).length() <= zone => ((ra - rb).abs(), [(ca - cb).length(), 0.0]),
        (
            Implicit::Torus {
                centre: ca,
                axis: aa,
                major: ma,
                minor: na,
            },
            Implicit::Torus {
                centre: cb,
                axis: ab,
                major: mb,
                minor: nb,
            },
        ) if (ca - cb).length() <= zone && parallel(aa, ab) && (ma - mb).abs() <= zone => (
            (na - nb).abs(),
            [(ca - cb).length() + (ma - mb).abs(), aa.cross(ab).length()],
        ),
        _ => return None,
    };
    let (t, terms) = thickness;
    (t.is_finite() && t > zone).then_some((t, terms))
}

/// A curve in a half-plane of an axis: turned once about the axis, it makes a surface of
/// revolution ([`Revolution`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Profile {
    /// The segment from `start` to `end`.
    Line {
        /// Its start.
        start: Point3,
        /// Its end.
        end: Point3,
    },
    /// The arc about `centre` of `radius`, counter-clockwise about the unit `normal` from the
    /// angle `start` to `end` (radians), angle 0 along the unit `reference` (square to `normal`).
    Arc {
        /// Its centre.
        centre: Point3,
        /// The unit normal of its plane.
        normal: Vec3,
        /// The direction of angle 0.
        reference: Vec3,
        /// Its radius.
        radius: f64,
        /// The start angle.
        start: f64,
        /// The end angle.
        end: f64,
    },
}

/// A surface of revolution: `profile` turned once about the unit `axis` through `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Revolution {
    /// A point of the axis.
    pub origin: Point3,
    /// The unit axis.
    pub axis: Vec3,
    /// The curve turned about it.
    pub profile: Profile,
}

/// The whole surface halfway through a wall one of whose faces lies on the analytic `surface`,
/// through `mid`, a point halfway across the wall, as the profile that turned about its axis
/// makes it. The wall is one of concentric spheres, coaxial cones of one half-angle or tori of
/// one ring ([`analytic_thickness`]), so its mid-surface is one of the same family:
/// - about a sphere's centre `c`: the sphere of radius `|mid - c|`, the half circle from pole to
///   pole about the axis through `c` along z (any axis through the centre makes it; z, as the
///   kernel's sphere is made);
/// - about a cone's axis (through `o` along `a`, radius `r(x) = r0 + x tan` at `o + x a`): the
///   cone of the same half-angle through `mid`, its radius at `o` the distance `rho` of `mid`
///   from the axis less `tan s`, `s = (mid - o) . a`: the apex moves along the axis. Its
///   generator runs over `along` (distances from `o` along `a`), held on the open side of the
///   apex;
/// - about a torus's ring (centre `c`, axis `a`, major radius `R`): the torus of the same ring
///   through `mid`, its minor radius the distance of `mid` from the ring,
///   `sqrt((rho - R)^2 + h^2)`, `h = (mid - c) . a`: its whole tube circle.
///
/// `None` for a plane, a point `mid` on the axis or the centre (no direction from it), or a cone
/// whose span is empty on the open side of its apex.
#[must_use]
pub fn mid_revolution(surface: &Implicit, mid: Point3, along: [f64; 2]) -> Option<Revolution> {
    use std::f64::consts::{PI, TAU};
    match *surface {
        Implicit::Sphere { centre, .. } => {
            let radius = (mid - centre).length();
            (radius > 0.0 && radius.is_finite()).then_some(Revolution {
                origin: centre,
                axis: Vec3::Z,
                profile: Profile::Arc {
                    centre,
                    normal: Vec3::X,
                    reference: Vec3::Z,
                    radius,
                    start: 0.0,
                    end: PI,
                },
            })
        }
        Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        } => {
            let d = mid - origin;
            let s = d.dot(axis);
            let (rho, out) = (d - axis * s).length_and_unit()?;
            let r0 = rho - tan_angle * s;
            let [mut x0, mut x1] = along;
            // the apex, where the radius is 0: the generator stays on the side it opens to
            if tan_angle > 0.0 {
                x0 = x0.max(-r0 / tan_angle);
            } else if tan_angle < 0.0 {
                x1 = x1.min(-r0 / tan_angle);
            }
            if !(x0.is_finite() && x1.is_finite() && x1 > x0) {
                return None;
            }
            let at = |x: f64| origin + axis * x + out * (r0 + tan_angle * x).max(0.0);
            Some(Revolution {
                origin,
                axis,
                profile: Profile::Line {
                    start: at(x0),
                    end: at(x1),
                },
            })
        }
        Implicit::Torus {
            centre,
            axis,
            major,
            ..
        } => {
            let d = mid - centre;
            let h = d.dot(axis);
            let (rho, out) = (d - axis * h).length_and_unit()?;
            let minor = det::hypot(rho - major, h);
            (minor > 0.0 && minor < major).then_some(Revolution {
                origin: centre,
                axis,
                profile: Profile::Arc {
                    centre: centre + out * major,
                    normal: out.cross(axis),
                    reference: out,
                    radius: minor,
                    start: 0.0,
                    end: TAU,
                },
            })
        }
        Implicit::Plane { .. } => None,
    }
}

/// The diagonal of the box that holds both sides' surfaces over their parameter boxes (certified
/// boxes): a span no two points of the wall lie farther apart than. `None` where a box is refused.
fn span(k: &Kernel, a: &Side<'_>, b: &Side<'_>) -> Option<f64> {
    let boxed = |s: &Side<'_>| {
        s.face
            .surface
            .certified_bounding_box(k, &s.face.uv_domain)
            .ok()
            .flatten()
    };
    let both = boxed(a)?.union(&boxed(b)?);
    let d = (both.max - both.min).length();
    d.is_finite().then_some(d)
}

/// `s`'s NURBS form over `box_`, its own patch cut out by knot insertion ([`extract_patch`]);
/// `None` for a surface with no NURBS form (an implicit offset, a surface bounded by curves), a
/// box the form does not span, or a form not in the surface's own parameters. The form is the
/// surface ([`as_b_spline`]); its parameters are taken for the surface's only where the two give
/// one point (within the zone tolerance) at the box's corners, the middles of its sides and its
/// centre: a check that the box names the same part of both, not part of the proof (which is of
/// the patch).
fn patch(k: &Kernel, s: &Surface, box_: &Extent2d) -> Option<Nurb> {
    let form = as_b_spline(k, s).ok()??;
    let zone = k.tolerances.zone_tol_3d;
    let mid = box_.mid();
    for u in [box_.u_min(), mid.x, box_.u_max()] {
        for v in [box_.v_min(), mid.y, box_.v_max()] {
            let uv = Point2::new(u, v);
            match (s.evaluate_point(k, uv), form.evaluate_point(uv)) {
                (Ok(x), Ok(y)) if x.distance(y) <= zone => {}
                _ => return None,
            }
        }
    }
    let nurb = form.gw_nurb()?;
    extract_patch(
        nurb,
        Rectangle {
            ul: box_.u_min(),
            ur: box_.u_max(),
            vb: box_.v_min(),
            vt: box_.v_max(),
        },
    )
    .ok()
}

/// The distinct knots strictly inside `knots` (a clamped knot vector), carried by the affine map
/// of its ends onto `to`, that `to` (another clamped vector) does not already have: what refines
/// `to`'s surface to break wherever `knots`' does.
fn knots_to_add(knots: &[f64], to: &[f64]) -> Vec<f64> {
    let (Some(&a0), Some(&a1), Some(&b0), Some(&b1)) =
        (knots.first(), knots.last(), to.first(), to.last())
    else {
        return Vec::new();
    };
    if !(a1 > a0 && b1 > b0) {
        return Vec::new();
    }
    let near = 1e-12 * (b1 - b0);
    let mut out: Vec<f64> = Vec::new();
    for &t in knots {
        let x = b0 + (t - a0) / (a1 - a0) * (b1 - b0);
        let inside = x > b0 + near && x < b1 - near;
        let new = !to.iter().chain(&out).any(|y| (x - y).abs() <= near);
        if inside && new {
            out.push(x);
        }
    }
    out.sort_by(f64::total_cmp);
    out
}

/// `b`, or `b` with its parameters swapped, each as it is or reversed in u, in v or both: the one
/// whose corners lie nearest `g`'s. Which correspondence the proximity proof is asked to prove,
/// not part of the proof: any it proves bounds the two surfaces' distance. `None` where no
/// corner evaluates.
fn aligned(g: &Nurb, b: &Nurb) -> Option<Nurb> {
    use crate::nurbs::knots::Side as End;
    let corners = |s: &Nurb| -> Option<[Vec3; 4]> {
        let (u0, u1) = (*s.u_knots().first()?, *s.u_knots().last()?);
        let (v0, v1) = (*s.v_knots().first()?, *s.v_knots().last()?);
        Some([
            s.eval(u0, v0, End::Left, End::Left).ok()?,
            s.eval(u1, v0, End::Right, End::Left).ok()?,
            s.eval(u0, v1, End::Left, End::Right).ok()?,
            s.eval(u1, v1, End::Right, End::Right).ok()?,
        ])
    };
    let target = corners(g)?;
    let mut best: Option<(f64, Nurb)> = None;
    for swap in [false, true] {
        for (ru, rv) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut c = b.clone();
            if swap {
                c.swap_uv();
            }
            if ru {
                let Ok(r) = c.reversed(Direction::U) else {
                    continue;
                };
                c = r;
            }
            if rv {
                let Ok(r) = c.reversed(Direction::V) else {
                    continue;
                };
                c = r;
            }
            let Some(at) = corners(&c) else {
                continue;
            };
            let gap: f64 = target
                .iter()
                .zip(&at)
                .map(|(x, y)| (*x - *y).length())
                .sum();
            if best.as_ref().is_none_or(|(least, _)| gap < *least) {
                best = Some((gap, c));
            }
        }
    }
    best.map(|(_, c)| c)
}

/// The most control points a net refined for the proximity proof may hold ([`with_knots_of`]):
/// a 512 × 512 net, 8 MiB of points. A pair whose refinement would pass it is proved on its nets
/// as they are.
const MAX_REFINED_POINTS: usize = 1 << 18;

/// `s` refined, by knot insertion (the same surface, exactly), to break wherever `other` does in
/// its parameters carried onto `s`'s: two nets with a piece for each other's piece, which the
/// proximity proof ([`certify_nurbs_within_tolerance`]) needs where one is far finer than the
/// other (it splits a piece at each of the other's knots, to a set depth). `None` where the
/// refined net would hold more than `cap` control points (checked before anything is made), or an
/// insertion is refused.
fn with_knots_of(s: &Nurb, other: &Nurb, cap: usize) -> Option<Nurb> {
    let (u, v) = (
        knots_to_add(other.u_knots(), s.u_knots()),
        knots_to_add(other.v_knots(), s.v_knots()),
    );
    let points = (s.n() + 1 + u.len()).checked_mul(s.m() + 1 + v.len())?;
    if points > cap {
        return None;
    }
    let mut out = s.clone();
    for (dir, x) in [(Direction::U, u), (Direction::V, v)] {
        if !x.is_empty() {
            out = insert_knots(&out, &x, dir).ok()?;
        }
    }
    Some(out)
}

/// Whether `x` and `y` are one surface, and if so which way their normals run: their NURBS forms
/// over their whole natural domains are proved identical, exactly, through an affine parameter
/// map ([`certify_nurbs_full_coincidence_map`]: a rational identity of their Bernstein
/// coefficients, no tolerance), and that map's orientation gives the sense. `Some(1.0)` where
/// their NURBS normals run the same way, `Some(-1.0)` where they run opposite ways, `None` where
/// the identity is not proved.
fn one_surface_sense(k: &Kernel, x: &Surface, y: &Surface) -> Option<f64> {
    let fx = as_b_spline(k, x).ok().flatten()?;
    let fy = as_b_spline(k, y).ok().flatten()?;
    let map = certify_nurbs_full_coincidence_map(fx.gw_nurb()?, fy.gw_nurb()?, false)?;
    Some(if map.keeps_orientation() { 1.0 } else { -1.0 })
}

/// Whether `s`'s net lies within a proved bound of the definition it keeps (its
/// [`Surface::certified_bound`]): true where it keeps none. A blend or offset sheet built with
/// "Certify geometry" off states a sampled bound, and a weld bead's shaped end states one that is
/// never proved: neither may enter a wall's bound as proved.
#[must_use]
pub fn kept_bound_proved(s: &Surface) -> bool {
    !s.offset_definition()
        .is_some_and(OffsetDefinition::is_uncertified)
        && !matches!(s.procedural_blend(), Some(BlendRef::Procedural(pb)) if pb.is_uncertified())
        && !s
            .procedural_blend()
            .and_then(|b| b.foot_blend())
            .is_some_and(crate::blend::foot_blend::FootBlendDefinition::is_uncertified)
}

/// Proves `s`'s kept bound where it was built with "Certify geometry" off (an offset sheet's or a
/// blend's own proof, [`Surface::prove_offset_in_place`], [`ProceduralBlend::prove_in_place`]),
/// on this surface, and gives whether it is proved now ([`kept_bound_proved`]). A refused proof
/// leaves it unproved.
///
/// [`ProceduralBlend::prove_in_place`]: crate::surface::procedural_blend::ProceduralBlend::prove_in_place
///
/// # Errors
/// The kernel's cancellation.
pub fn prove_kept_bound(k: &Kernel, s: &mut Surface) -> Result<bool> {
    if kept_bound_proved(s) {
        return Ok(true);
    }
    let proved = match s.prove_offset_in_place(k) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => match s.kind_mut() {
            SurfaceKind::ProceduralBlend(pb) if pb.is_uncertified() => {
                pb.prove_in_place(k).map(|_| ())
            }
            _ => Ok(()),
        },
        Err(e) => Err(e),
    };
    match proved {
        Err(e) if e.is_cancelled() => Err(e),
        _ => Ok(kept_bound_proved(s)),
    }
}

/// A certified sheet's definition, when the sheet's net was proved against it (not sampled).
fn definition(s: &Surface) -> Option<&OffsetDefinition> {
    s.offset_definition().filter(|d| !d.is_uncertified())
}

/// The thickness `x` and `y`'s definitions give, when one is the other's offset by definition,
/// with the two faces' certified bounds. Each definition is a sheet `S + d n` of its base `S`
/// along the base's NURBS normal `n`:
/// - a sheet defined on the other face's surface is `|d|` from it;
/// - two sheets defined on one base, `S + d_x n` and `S' + d_y n'` with `S'` proved `S` and `n'`
///   proved `s n` (`s` = ±1, [`one_surface_sense`]), are `|d_x - s d_y|` apart.
///
/// Every value is taken from the definitions and the proved identities alone; no reading
/// chooses between them. Two found for one pair must agree within the bounds, and the value must
/// lie within `budget` and the bounds of `estimate` (the balls' reading), so a relation never
/// names a wall other than the one the balls found. `None` otherwise, and where no definition
/// relates the faces: the pair then goes to the proof.
fn defined_thickness(
    k: &Kernel,
    x: &Surface,
    y: &Surface,
    estimate: f64,
    budget: f64,
) -> Option<(f64, f64)> {
    let bounds = x.certified_bound() + y.certified_bound();
    let mut values: Vec<f64> = Vec::new();
    if let Some(d) = definition(y) {
        if one_surface_sense(k, d.base(), x).is_some() {
            values.push(d.distance().abs());
        }
    }
    if let Some(d) = definition(x) {
        if one_surface_sense(k, d.base(), y).is_some() {
            values.push(d.distance().abs());
        }
    }
    if let (Some(dx), Some(dy)) = (definition(x), definition(y)) {
        if let Some(sense) = one_surface_sense(k, dx.base(), dy.base()) {
            values.push((dx.distance() - sense * dy.distance()).abs());
        }
    }
    agreed(&values, estimate, budget, bounds).map(|t| (t, bounds))
}

/// The thickness `values` (each derived exactly) give: the first, where every one is finite and
/// positive, all agree with it within `bounds`, and it lies within `budget + bounds` of
/// `estimate`. `None` with no values or any other.
fn agreed(values: &[f64], estimate: f64, budget: f64, bounds: f64) -> Option<f64> {
    let first = *values.first()?;
    let sound = values
        .iter()
        .all(|t| t.is_finite() && *t > 0.0 && (t - first).abs() <= bounds);
    (sound && (first - estimate).abs() <= budget + bounds).then_some(first)
}

/// Whether the wall between `a` and `b` is an offset wall, and how that is known (module docs):
/// in closed form, by definition, or by a proof within `budget` (the largest `e` it may give, mm).
/// `thickness` is the wall's thickness as its balls read it ([`medial_ball`]); an exact thickness
/// replaces it, and is taken only when it lies within `budget` (and the definitions' bounds) of
/// it, so a relation never names a wall other than the one the balls found.
///
/// The proof offsets `a`'s patch over its parameter box by `thickness` into the material, within
/// a quarter of `budget` ([`certified_offset`]), and proves `b`'s patch over its box within what
/// is left of `budget` of it, both ways ([`certify_nurbs_within_tolerance`]). A refused offset
/// (one that folds, or does not converge) is [`Relation::Unproved`], as is a face with no NURBS
/// form in its own parameters.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `thickness` or `budget` that is not finite and positive;
/// the kernel's cancellation.
pub fn offset_relation(
    k: &Kernel,
    a: &Side<'_>,
    b: &Side<'_>,
    thickness: f64,
    budget: f64,
) -> Result<Relation> {
    if !(thickness.is_finite() && thickness > 0.0 && budget.is_finite() && budget > 0.0) {
        return Err(SolidError::invalid_input(
            OP_RELATION,
            "a thickness and a budget that are finite and positive",
        ));
    }
    k.check_cancelled(OP_RELATION)?;
    let (sa, sb) = (&a.face.surface, &b.face.surface);
    if let Some((t, [offset, slope])) = analytic_wall(k, sa, sb) {
        // exactly aligned: bound 0; aligned within the tolerances: their effect over the wall
        let bound = if slope == 0.0 {
            Some(offset)
        } else {
            span(k, a, b).map(|d| offset + slope * d)
        };
        return Ok(match bound {
            Some(bound) if (t - thickness).abs() <= budget && bound <= budget => Relation::Exact {
                thickness: t,
                bound,
            },
            _ => Relation::Unproved,
        });
    }
    // a kept bound only stated (not proved) cannot enter a proved one
    if !(kept_bound_proved(sa) && kept_bound_proved(sb)) {
        return Ok(Relation::Unproved);
    }
    if let Some((t, bound)) = defined_thickness(k, sa, sb, thickness, budget) {
        // the definitions' bounds are the relation's: within the budget, or nothing is proved
        return Ok(if bound <= budget {
            Relation::Exact {
                thickness: t,
                bound,
            }
        } else {
            Relation::Unproved
        });
    }
    // The proof offsets one face: the one without a kept definition where only one has one (its
    // net is its geometry). Either is sound: the proof bounds distances, and a face's distance
    // from a point moves by at most its own bound when its net stands for its definition.
    let (a, b) = if sa.procedural_definition().is_some() && sb.procedural_definition().is_none() {
        (b, a)
    } else {
        (a, b)
    };
    Ok(match offset_bound(k, a, b.face, thickness, budget)? {
        Some(bound) => Relation::Certified { thickness, bound },
        None => Relation::Unproved,
    })
}

/// How far `b` lies from `a`'s offset by `depth` into the material (against `a`'s outward
/// normal), proved within `budget`: `G`, the certified offset of `a`'s patch over its parameter
/// box ([`certified_offset`], within a quarter of `budget`), is proved within what is left of `b`'s
/// patch over its box, both ways ([`certify_nurbs_within_tolerance`]), the two refined to each
/// other's pieces within [`MAX_REFINED_POINTS`] (as they are past it). The bound is `G`'s, the
/// proof's and the faces' own kept bounds ([`Surface::certified_bound`]), which must be proved
/// ([`kept_bound_proved`]). `None` where any step is refused or the bound passes `budget`; the
/// wall's relation ([`offset_relation`]) and a built sheet's distance from the offset it stands
/// for both read it.
///
/// The two boxes must name the same part of the wall, or the patches' ends lie farther apart than
/// any budget. A trimmed face keeps its whole surface and that surface's box (a loft cut by a
/// plane), and a sheet made from that face ends at its trims. So where the boxes prove nothing
/// and `b` keeps an offset definition, `a`'s patch is taken over the box of the definition's base
/// instead ([`base_box`]): the part of `a`'s surface the sheet was made from. The bound is then of
/// that part, proved in the same way.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `depth` or `budget` that is not finite and positive; the
/// kernel's cancellation.
pub fn offset_bound(
    k: &Kernel,
    a: &Side<'_>,
    b: &FaceSurface,
    depth: f64,
    budget: f64,
) -> Result<Option<f64>> {
    if !(depth.is_finite() && depth > 0.0 && budget.is_finite() && budget > 0.0) {
        return Err(SolidError::invalid_input(
            OP_RELATION,
            "a depth and a budget that are finite and positive",
        ));
    }
    k.check_cancelled(OP_RELATION)?;
    let (sa, sb) = (&a.face.surface, &b.surface);
    if !(kept_bound_proved(sa) && kept_bound_proved(sb)) {
        return Ok(None);
    }
    if let Some(bound) = patch_offset_bound(k, a, &a.face.uv_domain, b, depth, budget)? {
        return Ok(Some(bound));
    }
    match base_box(k, sa, sb) {
        Some(box_) => patch_offset_bound(k, a, &box_, b, depth, budget),
        None => Ok(None),
    }
}

/// The natural box of the base of the offset definition `sheet` keeps, where the base is a part of
/// `s` in `s`'s own parameters: the two give one point (within the zone tolerance) at the box's
/// corners, the middles of its sides and its centre, the check [`patch`] makes. It only names the
/// part of `s` the proof is asked of. `None` where `sheet` keeps no definition, or its base is
/// another surface or runs its parameters another way.
fn base_box(k: &Kernel, s: &Surface, sheet: &Surface) -> Option<Extent2d> {
    let base = definition(sheet)?.base();
    let form = as_b_spline(k, base).ok()??;
    let net = form.gw_nurb()?;
    let box_ = Extent2d::from_bounds(
        *net.u_knots().first()?,
        *net.v_knots().first()?,
        *net.u_knots().last()?,
        *net.v_knots().last()?,
    );
    let zone = k.tolerances.zone_tol_3d;
    let mid = box_.mid();
    for u in [box_.u_min(), mid.x, box_.u_max()] {
        for v in [box_.v_min(), mid.y, box_.v_max()] {
            let uv = Point2::new(u, v);
            match (s.evaluate_point(k, uv), form.evaluate_point(uv)) {
                (Ok(x), Ok(y)) if x.distance(y) <= zone => {}
                _ => return None,
            }
        }
    }
    Some(box_)
}

/// [`offset_bound`] with `a`'s patch taken over `box_`.
fn patch_offset_bound(
    k: &Kernel,
    a: &Side<'_>,
    box_: &Extent2d,
    b: &FaceSurface,
    depth: f64,
    budget: f64,
) -> Result<Option<f64>> {
    let (sa, sb) = (&a.face.surface, &b.surface);
    let (Some(pa), Some(pb)) = (patch(k, sa, box_), patch(k, sb, &b.uv_domain)) else {
        return Ok(None);
    };
    // into the material: against the outward normal, which is the form's own where outward is 1
    let d = -a.outward * depth;
    let g = match certified_offset(k, &pa, d, 0.25 * budget) {
        Ok(g) => g,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let own = sa.certified_bound() + sb.certified_bound();
    let left = budget - g.bound - own;
    if left.is_nan() || left <= 0.0 {
        return Ok(None);
    }
    // `b`'s net run as `G`'s does (a sheet made by another construction may run its parameters
    // the other way, or swap them)
    let Some(pb) = aligned(&g.surface, &pb) else {
        return Ok(None);
    };
    // refined to each other's pieces where that stays within the cap; as they are otherwise
    let refined = with_knots_of(&g.surface, &pb, MAX_REFINED_POINTS).zip(with_knots_of(
        &pb,
        &g.surface,
        MAX_REFINED_POINTS,
    ));
    let (rg, rb) = refined
        .as_ref()
        .map_or((&g.surface, &pb), |(rg, rb)| (rg, rb));
    k.check_cancelled(OP_RELATION)?;
    Ok(certify_nurbs_within_tolerance(rg, rb, left, true).map(|e| g.bound + e + own))
}

#[cfg(test)]
#[path = "offset_wall_tests.rs"]
mod tests;
