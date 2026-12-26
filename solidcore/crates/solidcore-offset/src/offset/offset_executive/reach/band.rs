//! Where on its new ring torus a moved face can lie, and whether that part, and what the face
//! passes over on its way there, is clear of a face that is not its neighbour.
//!
//! Not upstream. A face that is a part of a torus (the rounded top of a ring, an arc turned
//! about an axis) uses a part of its tube, and the rest of the tube often runs through the
//! body's other faces: a top of a ring wall on a tube wider than the wall is high reaches below
//! the ring's flat bottom. Asked of the whole torus, no such face is clear of them.
//!
//! In the meridian half-plane of the axis let a point of the old face be at the angle `φ` round
//! the tube, `r` from the centre circle, and a point of the new torus at `φ'`, `r'` from the new
//! centre circle, the centres `δ` apart. The new face ends where its neighbours' new surfaces
//! meet its own, each such point within the reach `s` of a point of the old edges
//! ([`super::LocalReach`]). Turning a point about the axis into the other's half-plane brings them
//! no farther apart, so with `D` the old point's distance from the new centre circle
//! (`|D − r| ≤ δ`, seen from the new centre at most `asin(δ / r)` from `φ`)
//!
//! ```text
//! s² ≥ (r' − D)² + 4 r' D sin²(Δ / 2)
//! ```
//!
//! bounds the angle `Δ` between them. The band is the old face's box in the two angles, wider
//! at each end by as much, and as deep as from the old face to the new one. Round the axis two
//! points `s` apart are at most `asin(s / ρ)` apart, `ρ` the nearest the old face comes to it.
//!
//! A neighbour's surface cuts the tube twice, and where the centres are apart (Move Face) the
//! meeting nearest an old edge can be the other one, on the far side of where the neighbour would
//! be tangent to the tube. The nearest is the edge's own where the tube's normal turns less, from
//! the old edge to the band's end, than the angle the two faces meet at; a face that moves
//! farther has no band, nor one beside a wall whose own normal turns along the section too (a
//! round, a ball, a net). About one centre circle a wall's own meeting is always the nearer.
//!
//! ARGUED, as the executive's extension is: the edges' and corners' reaches hold the new face's
//! boundary, and the face lies between its boundary as the old one did.

use super::{
    as_torus, cosines_along, exact_class, round_up, surface_gap, torus_axis_slack, Brep, Di, Dv,
    Exact, FaceId, Implicit, Ivl, Kernel, LocalReach, Point2, Result, SurfaceKind, Vec3, LOCAL_OP,
    MAX_INTERVALS,
};
use crate::blend::fillet_section::interval::{cmax, cmin, sin_cos_certified};
use crate::math::det;
use core::f64::consts::{FRAC_PI_2, TAU};

/// What an angle read from a parameter can be off by, in radians: far above the rounding of the
/// conversion, far below what a tolerance is on any part.
const ANGLE_ROUNDING: f64 = 1.0e-12;

/// The part of a ring torus's tube a moved face can lie in or pass over (module docs).
#[derive(Debug, Clone, Copy)]
pub(super) struct Band {
    /// The new torus's centre.
    centre: Vec3,
    /// The directions of the angles 0 and 90° round the axis, and the axis.
    frame: [Vec3; 3],
    major: f64,
    /// The angles round the axis, radians.
    turn: Ivl,
    /// The angles round the tube from the outer equator towards the axis's direction, radians.
    tube: Ivl,
    /// The distances from the centre circle.
    deep: Ivl,
}

/// The interval of angles, in radians, that a parameter interval runs over whose ends and middle
/// are at the angles `ends[0]`, `middle` and `ends[1]` in degrees, turning towards larger angles.
/// `None` where they are more than a turn (it runs the other way).
fn turned(ends: [f64; 2], middle: f64) -> Option<Ivl> {
    let [low, high] = ends;
    let (a, b) = (
        (middle - low).rem_euclid(360.0),
        (high - middle).rem_euclid(360.0),
    );
    let span = a + b;
    // (a NaN fails the test)
    (a > 0.0 && b > 0.0 && span <= 360.0 + ANGLE_ROUNDING.to_degrees()).then(|| {
        Ivl::new(
            low.to_radians() - ANGLE_ROUNDING,
            (low + span).to_radians() + ANGLE_ROUNDING,
        )
    })
}

/// `angles` wider by `by` at each end, or a whole turn where that is as much.
fn wider(angles: Ivl, by: f64) -> Ivl {
    let by = round_up(by) + ANGLE_ROUNDING;
    let (lo, hi) = (angles.lo - by, angles.hi + by);
    // (not a number: a whole turn)
    if hi - lo < TAU {
        Ivl::new(lo, hi)
    } else {
        Ivl::new(0.0, round_up(TAU))
    }
}

/// `asin x`, rounded up; a half turn, more than any angle asked for, where `x` is not below 1.
fn angle_of(x: f64) -> f64 {
    if x < 1.0 {
        round_up(round_up(det::asin(x.max(0.0))))
    } else {
        core::f64::consts::PI
    }
}

/// The least angle, in radians, that `own`'s surface meets a face beside it at, as they stand
/// ([`cosines_along`]): 0 where one is not found, or beside a face that is no plane, cone or
/// cylinder.
///
/// # Errors
///
/// Those of the topology's queries; a cancellation.
fn least_angle(k: &Kernel, b: &Brep, own: FaceId) -> Result<f64> {
    let mut cosine = 0.0_f64;
    for e in crate::topology::face::p4::edges(b, own, None, false, None)? {
        for beside in crate::topology::edge::faces(b, e, None)? {
            if beside == own {
                continue;
            }
            let straight = crate::topology::face::p2::surface(b, beside)?
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)));
            if !straight {
                return Ok(0.0);
            }
            match cosines_along(k, b, e, [own, beside]) {
                Ok(Some(found)) => cosine = cosine.max(found),
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(None) | Err(_) => return Ok(0.0),
            }
        }
    }
    Ok(FRAC_PI_2 - det::asin(cosine.min(1.0)))
}

impl Band {
    /// The band of `own`, a face on a ring torus of `b`, whose new surface is the ring torus
    /// `new` about an axis of the same direction, and whose new boundary is within `found`'s
    /// reach of its old one. `None` where the face's part of its torus is not known, either
    /// torus is no ring or they are as far apart as the tube is wide, it moved so far that an
    /// edge's nearest meeting may not be its own (module docs), or an edge's surfaces no longer
    /// meet (that edge bounds nothing).
    ///
    /// # Errors
    ///
    /// Those of [`exact_class`]; a cancel; [`crate::error::SolidError::NotFound`] for a dangling
    /// id.
    pub(super) fn of(
        k: &Kernel,
        b: &Brep,
        own: FaceId,
        new: &Implicit,
        found: &LocalReach,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        let Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } = *new
        else {
            return Ok(None);
        };
        let Some(surface) = crate::topology::face::p2::surface(b, own)? else {
            return Ok(None);
        };
        let Some(standing) = as_torus(k, surface)? else {
            return Ok(None);
        };
        let SurfaceKind::Torus(torus) = standing.kind() else {
            return Ok(None);
        };
        let Some(Exact::Torus(Implicit::Torus {
            centre: old_centre,
            axis: old_axis,
            major: old_major,
            minor: old_minor,
        })) = exact_class(k, &standing, tolerance)?
        else {
            return Ok(None);
        };
        let ring = old_minor > 0.0 && old_major > old_minor && minor > 0.0 && major > minor;
        if !(ring
            && old_axis == axis
            && found.apart.is_empty()
            && torus.base().have_polar_conversion())
        {
            return Ok(None);
        }

        // the face's box in the two angles
        let domain = crate::topology::face::p2::uv_domain(b, own)?;
        let (lo, hi) = (domain.min(), domain.max());
        let middle = Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
        let step = |at: Point2| torus.convert_uv_from_nurbs_to_step(k, at).ok();
        let (Some(low), Some(mid), Some(high)) = (step(lo), step(middle), step(hi)) else {
            return Ok(None);
        };
        let tube = if torus.inside_out() {
            [high.y, low.y]
        } else {
            [low.y, high.y]
        };
        let (Some(turn), Some(tube)) = (turned([low.x, high.x], mid.x), turned(tube, mid.y)) else {
            return Ok(None);
        };

        // the centres' distance, and the old face's from the new centre circle
        let i = Ivl::from;
        let still = Dv::constant(centre).sub(Dv::constant(old_centre));
        let moved = still.dot(still).v;
        let apart =
            (Ivl::new(moved.lo.max(0.0), moved.hi).sqrt() + i((i(major) - i(old_major)).mag())).hi;
        let near = i(old_minor) - i(apart);
        let past = i(old_major) - i(old_minor) - i(apart);
        // (a NaN fails the test)
        if !(near.lo > 0.0 && past.lo > 0.0) {
            return Ok(None);
        }
        let from = Ivl::new(near.lo, (i(old_minor) + i(apart)).hi);
        let between = (i(minor) - from).mig();
        let reach = i(found.reach);
        let sine2 = (reach * reach - i(between) * i(between)) / (i(4.0) * i(minor) * near);
        let round = 2.0 * angle_of(i(sine2.hi.max(0.0)).sqrt().hi);
        let round = round + angle_of((i(apart) / i(old_minor)).hi);
        if apart > tolerance && round >= least_angle(k, b, own)? {
            return Ok(None);
        }
        let tube = wider(tube, round);
        let turn = wider(
            turn,
            angle_of((reach / past).hi) + angle_of((i(apart) / past).hi),
        );
        let position = torus.base().position();
        Ok(Some(Self {
            centre,
            frame: [position.x_axis(), position.y_axis(), position.z_axis()],
            major,
            turn,
            tube,
            // (moved in, the old face is the outer end)
            deep: Ivl::new(cmin(from.lo, minor), cmax(from.hi, minor)),
        }))
    }

    /// Whether every point of the band is proved farther than `tolerance` from the surface
    /// `other`, taken whole. The band is halved in its angles or its depth until each part's
    /// box is ([`Self::gap`]), each time the way that leaves the halves farther from `other`
    /// together, or the longest where neither is proved off it. Not proved, `false`: as
    /// [`super::ring_clear_of`].
    ///
    /// # Errors
    ///
    /// A cancel.
    pub(super) fn clear_of(&self, k: &Kernel, other: &Exact, tolerance: f64) -> Result<bool> {
        let [_, _, axis] = self.frame;
        let Some(slack) = torus_axis_slack(axis, self.major, self.deep.hi) else {
            return Ok(false);
        };
        // the frame's directions are unit and square to each other within rounding
        let size = self.major + self.deep.hi + self.centre.length();
        let reach = round_up(round_up(tolerance + slack) + 16.0 * f64::EPSILON * size);
        let halves = |i: Ivl| {
            let m = i.lo + 0.5 * (i.hi - i.lo);
            (i.lo < m && m < i.hi).then(|| (Ivl::new(i.lo, m), Ivl::new(m, i.hi)))
        };
        let mut parts = vec![*self];
        let mut seen = 0_usize;
        while let Some(part) = parts.pop() {
            k.check_cancelled(LOCAL_OP)?;
            seen += 1;
            if seen > MAX_INTERVALS {
                return Ok(false);
            }
            if part.gap(other) > reach {
                continue;
            }
            let width = |i: Ivl| i.hi - i.lo;
            let ways = [
                (
                    width(part.turn) * (self.major + self.deep.hi),
                    halves(part.turn)
                        .map(|(a, b)| (Self { turn: a, ..part }, Self { turn: b, ..part })),
                ),
                (
                    width(part.tube) * self.deep.hi,
                    halves(part.tube)
                        .map(|(a, b)| (Self { tube: a, ..part }, Self { tube: b, ..part })),
                ),
                (
                    width(part.deep),
                    halves(part.deep)
                        .map(|(a, b)| (Self { deep: a, ..part }, Self { deep: b, ..part })),
                ),
            ];
            let mut best: Option<(f64, f64, Self, Self)> = None;
            for (long, way) in ways {
                let Some((a, b)) = way else {
                    continue;
                };
                let off = a.gap(other) + b.gap(other);
                if best.is_none_or(|(o, l, _, _)| off > o || (off >= o && long > l)) {
                    best = Some((off, long, a, b));
                }
            }
            let Some((_, _, a, b)) = best else {
                return Ok(false);
            };
            parts.push(a);
            parts.push(b);
        }
        Ok(true)
    }

    /// The distance from every point of the band to the surface `other`, from below
    /// ([`surface_gap`]; 0 where nothing is known). A plane's is taken in the band's own frame,
    /// where one square to the axis does not depend on the turn.
    fn gap(&self, other: &Exact) -> f64 {
        let (cos_turn, sin_turn) = cos_sin_over(self.turn);
        let (cos_tube, sin_tube) = cos_sin_over(self.tube);
        let out = Ivl::from(self.major) + self.deep * cos_tube;
        let up = self.deep * sin_tube;
        let [x, y, z] = self.frame;
        if let Exact::Plane(flat) = other {
            let along = |v: Vec3| Dv::constant(flat.raw).dot(Dv::constant(v)).v;
            let from = Dv::constant(self.centre).sub(Dv::constant(flat.point));
            let height = from.dot(Dv::constant(flat.raw)).v
                + out * (along(x) * cos_turn + along(y) * sin_turn)
                + up * along(z);
            let off = height.mig();
            let far = Ivl::from(off) / along(flat.raw).sqrt();
            return if far.is_finite() {
                far.lo.max(0.0)
            } else {
                0.0
            };
        }
        let still = |v: Ivl| Di {
            v,
            d: Ivl::from(0.0),
        };
        let coordinate = |c: f64, x: f64, y: f64, z: f64| {
            Ivl::from(c)
                + out * (Ivl::from(x) * cos_turn + Ivl::from(y) * sin_turn)
                + up * Ivl::from(z)
        };
        let c = self.centre;
        surface_gap(
            other,
            Dv {
                x: still(coordinate(c.x, x.x, y.x, z.x)),
                y: still(coordinate(c.y, x.y, y.y, z.y)),
                z: still(coordinate(c.z, x.z, y.z, z.z)),
            },
        )
    }
}

/// The cosines and the sines of the angles in `a` (radians), enclosed: those at its two ends,
/// and each greatest and least value at a quarter turn within it.
fn cos_sin_over(a: Ivl) -> (Ivl, Ivl) {
    let whole = Ivl::new(-1.0, 1.0);
    // (a NaN fails the test)
    if !(a.lo.abs() <= 8.0 * TAU && a.hi.abs() <= 8.0 * TAU && a.hi - a.lo < TAU) {
        return (whole, whole);
    }
    let (s0, c0) = sin_cos_certified(Ivl::from(a.lo));
    let (s1, c1) = sin_cos_certified(Ivl::from(a.hi));
    let mut cos = Ivl::new(cmin(c0.lo, c1.lo), cmax(c0.hi, c1.hi));
    let mut sin = Ivl::new(cmin(s0.lo, s1.lo), cmax(s0.hi, s1.hi));
    let mut quarter = (a.lo / FRAC_PI_2 - ANGLE_ROUNDING).ceil();
    while quarter <= a.hi / FRAC_PI_2 + ANGLE_ROUNDING {
        match quarter.rem_euclid(4.0) {
            q if q < 0.5 => cos = Ivl::new(cos.lo, 1.0),
            q if q < 1.5 => sin = Ivl::new(sin.lo, 1.0),
            q if q < 2.5 => cos = Ivl::new(-1.0, cos.hi),
            _ => sin = Ivl::new(-1.0, sin.hi),
        }
        quarter += 1.0;
    }
    (cos, sin)
}
