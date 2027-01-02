//! The draft's definition: the pull, the drafted surface it certifies and how it is rebuilt
//! (`offset::draft`'s module docs). The surface layer names it, so the kernel keeps it; the
//! draft operation is the offset layer's.

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::as_b_spline;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{above, distance, unit, unit_error};
use crate::geom::tol::are_same;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::ControlPointForm;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{gamma, CPoint, NOW};
use crate::nurbs::srf_basic::Surface as Nurb;
use crate::offset::construction::sheets::offset_bound;
use crate::surface::cone::Cone;
use crate::surface::implicit::{lies_on, AnalyticSupport, Implicit};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::{Result, SolidError};

/// The operation a draft's failures name.
pub const OP: &str = "offset::draft";

const OP_RECERTIFY: &str = "offset::draft::DraftDefinition::recertify";

/// The largest departure of |axis · pull| from 1 at which a cone's axis counts as along the
/// pull (the capi's).
const AXIS_ALONG_PULL: f64 = 1e-9;

/// The largest |n · pull| at which a plane counts as parallel to the pull (the capi's input
/// threshold, compared as computed): its own lean is taken as 0, so it turns about its hinge
/// by the draft angle's turn alone.
const PLANE_ALONG_PULL: f64 = 1e-6;

/// The largest |n × pull| at which a plane counts as square to the pull, a top or a floor
/// with no side to lean ([`DraftRefusal::PlaneAcrossPull`]): the same threshold as
/// [`PLANE_ALONG_PULL`], on the sine of the angle between the normal and the pull.
const PLANE_SQUARE_TO_PULL: f64 = 1e-6;

/// How far inside a plane's angular bound, radians, the largest draft angle a refusal names
/// is kept ([`DraftRefusal::AngleBeyondHinge`], [`DraftRefusal::LeanPastSquare`]): a few
/// roundings of the turn's sines, cosines and arctangents near pi/2, so that the face turns
/// by the named angle. It bounds the face's turn only: the body may still be refused for
/// other reasons at that angle (a wall turned near flat meets its neighbours far away).
pub const LIMIT_MARGIN: f64 = 16.0 * f64::EPSILON;

/// The smallest |pull · neutral normal| (or |axis · neutral normal|) at which the neutral
/// plane crosses the pull (the capi's input threshold, compared as computed).
const PULL_ACROSS_PLANE: f64 = 1e-12;

/// How well `1 - (n . N)^2`, the divisor that places a plane's hinge, must be known: its
/// enclosure's width at most this fraction of its lower end. Below it the hinge's point and
/// direction are not known to the rounding the re-certification checks, and the face is
/// refused ([`DraftRefusal::PlaneParallelToNeutral`]): an angle below about 3e-5 radians
/// between the face and the neutral plane.
const HINGE_CONDITION: f64 = 1.0 / 1_048_576.0;

/// A vector of rounded intervals ([`Ivl`]): each component holds the exact value of the
/// expression it was computed by, on the given doubles it started from.
type Ivl3 = [Ivl; 3];

/// A given vector as point intervals.
fn ivl3(v: Vec3) -> Ivl3 {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

fn ivl3_sub(a: Ivl3, b: Ivl3) -> Ivl3 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a0 - b0, a1 - b1, a2 - b2]
}

fn ivl3_scaled(a: Ivl3, s: Ivl) -> Ivl3 {
    let [a0, a1, a2] = a;
    [a0 * s, a1 * s, a2 * s]
}

fn ivl3_dot(a: Ivl3, b: Ivl3) -> Ivl {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    a0 * b0 + a1 * b1 + a2 * b2
}

fn ivl3_cross(a: Ivl3, b: Ivl3) -> Ivl3 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

/// The sign of the exact value an interval holds: `Some(1.0)` or `Some(-1.0)` when the
/// interval proves it, `None` when it holds 0 (or is not a number).
pub fn proved_sign(x: Ivl) -> Option<f64> {
    if above(x.lo, 0.0) {
        Some(1.0)
    } else if above(0.0, x.hi) {
        Some(-1.0)
    } else {
        None
    }
}

/// A draft: the neutral plane through `neutral_origin` with the unit normal `neutral_normal`,
/// the unit `pull`, and the draft angle in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draft {
    neutral_origin: Point3,
    neutral_normal: Vec3,
    pull: Vec3,
    /// The draft angle, in radians.
    pub angle: f64,
}

/// Why a face cannot be drafted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DraftRefusal {
    /// The face's surface is neither a plane nor a cone or cylinder, nor straight in one
    /// direction (a sweep, whose drafted wall is [`DraftRefusal::NotExtrusionAlongPull`]'s).
    NotPlaneOrCone,
    /// The face is a plane square to the pull (a top or a floor): it has no side to lean.
    PlaneAcrossPull,
    /// The face is a plane and the pull lies in the neutral plane.
    PullInNeutralPlane,
    /// The face is a plane parallel to the neutral plane, or so near it that its hinge is
    /// not proved to [`HINGE_CONDITION`]: it has no hinge to turn about.
    PlaneParallelToNeutral,
    /// The face is a plane whose hinge makes too small an angle with the pull for the draft:
    /// no turn about it leaves the face at its own lean λ plus the draft angle θ to the pull
    /// (cos(λ + θ) < |d · p|, d the hinge; for a side along the pull, λ = 0 and
    /// |sin θ| > sin α, α the hinge's angle to the pull).
    AngleBeyondHinge {
        /// The largest draft angle, radians, signed as the one asked, that the face can turn
        /// by about this hinge ([`LIMIT_MARGIN`] inside the bound); 0 where none can. An upper
        /// limit for the face, not shown to build the body.
        largest: f64,
    },
    /// The face's lean λ plus the draft angle θ is not below a right angle (|λ + θ| ≥ π/2)
    /// about a hinge square to the pull: the drafted face would tip past square to the pull.
    LeanPastSquare {
        /// The largest draft angle, radians, signed as the one asked, that keeps the face
        /// below square to the pull ([`LIMIT_MARGIN`] inside the bound). An upper limit for
        /// the face, not shown to build the body.
        largest: f64,
    },
    /// The face is a plane whose hinge runs along the pull: no sense leans it in.
    HingeAlongPull,
    /// The face is a cone or cylinder whose axis does not run along the pull.
    AxisNotAlongPull,
    /// The face is a cone or cylinder whose axis lies in the neutral plane.
    AxisInNeutralPlane,
    /// The face is a cone or cylinder whose sense (towards or away from its axis) is not
    /// proved: its normal is square to the direction away from the axis within rounding, or
    /// its net is not clamped in both directions (the sense is read at the net's corners;
    /// a periodic or unclamped net is refused, not guessed).
    SenseNotProved,
    /// The face is a cone whose radius where its axis crosses the neutral plane is not
    /// positive: the neutral plane is at or past its apex, so there is no hinge circle.
    NeutralPlanePastApex,
    /// The drafted cone would close within the face's span (its radius at a control point
    /// not positive, its slope infinite), or its net could not be edited.
    ConeCloses,
    /// The face's surface is straight in one direction but not swept along the pull from a
    /// section across it: only such a side is drafted as a ruled wall so far (#22809).
    NotExtrusionAlongPull,
    /// The face is swept along the pull and the neutral plane does not run across the pull.
    NeutralNotAcrossPull,
    /// The face is swept along the pull and its drafted wall folds: the draft moves a section
    /// past a centre of its curvature within the wall's span.
    WallFolds,
    /// The face is swept along the pull and its drafted wall is not certified within its
    /// bound (its offset sections not proved regular, or not reached).
    WallNotCertified,
}

impl Draft {
    /// A draft about the plane through `neutral_origin` with normal `neutral_normal`,
    /// pulled along `pull`, by `angle` radians; the directions are made unit.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a direction not finite or not longer than 1e-12, or
    /// an origin or angle not finite.
    pub fn new(
        neutral_origin: Point3,
        neutral_normal: Vec3,
        pull: Vec3,
        angle: f64,
    ) -> Result<Self> {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let unit = |v: Vec3| {
            unit(v).ok_or_else(|| {
                SolidError::invalid_input(OP, "a direction not finite or not longer than 1e-12")
            })
        };
        let neutral_normal = unit(neutral_normal)?;
        let pull = unit(pull)?;
        if !finite(neutral_origin) || !angle.is_finite() {
            return Err(SolidError::invalid_input(
                OP,
                "neutral origin or angle not finite",
            ));
        }
        Ok(Self {
            neutral_origin,
            neutral_normal,
            pull,
            angle,
        })
    }

    /// The neutral plane's origin.
    #[must_use]
    pub const fn neutral_origin(&self) -> Point3 {
        self.neutral_origin
    }

    /// The neutral plane's unit normal.
    #[must_use]
    pub const fn neutral_normal(&self) -> Vec3 {
        self.neutral_normal
    }

    /// The unit pull.
    #[must_use]
    pub const fn pull(&self) -> Vec3 {
        self.pull
    }

    /// The angle, radians.
    #[must_use]
    pub const fn angle(&self) -> f64 {
        self.angle
    }

    /// A draft from its stored numbers, bit for bit (a record's): the directions must be
    /// unit to the rounding of making them so. [`unit`] leaves each component within
    /// [`unit_error`] of the exact unit vector's, so the vector within `2 unit_error`
    /// (`sqrt 3 < 2`) of length 1; its computed length is within [`distance`]'s bound of
    /// that; `len - 1` is exact (Sterbenz) and the check's own two roundings are covered by
    /// `1 + gamma_2`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a number not finite or a direction not unit.
    pub(crate) fn from_parts(
        neutral_origin: Point3,
        neutral_normal: Vec3,
        pull: Vec3,
        angle: f64,
    ) -> Result<Self> {
        let unit = |v: Vec3| {
            let len = distance(v, Point3::ZERO);
            v.x.is_finite()
                && v.y.is_finite()
                && v.z.is_finite()
                && (len.value - 1.0).abs() <= (2.0 * unit_error() + len.bound) * (1.0 + gamma(2))
        };
        let finite = neutral_origin.x.is_finite()
            && neutral_origin.y.is_finite()
            && neutral_origin.z.is_finite();
        if !(unit(neutral_normal) && unit(pull) && finite && angle.is_finite()) {
            return Err(SolidError::invalid_input(
                OP,
                "a draft's directions are unit and its numbers finite",
            ));
        }
        Ok(Self {
            neutral_origin,
            neutral_normal,
            pull,
            angle,
        })
    }

    /// This draft moved by `rotate_n_move` after the uniform scale `factor`, its directions
    /// made unit as [`Draft::new`] makes them.
    fn moved(&self, rotate_n_move: &Axis2Placement, factor: f64) -> Result<Self> {
        let unit = |v: Vec3| {
            unit(v).ok_or_else(|| {
                SolidError::invalid_input(OP, "a moved direction not finite or too short")
            })
        };
        Ok(Self {
            neutral_origin: rotate_n_move.transform_point(self.neutral_origin * factor),
            neutral_normal: unit(rotate_n_move.transform_vector(self.neutral_normal))?,
            pull: unit(rotate_n_move.transform_vector(self.pull))?,
            angle: self.angle,
        })
    }
}

/// A plane's drafted plane: the hinge's point and unit direction, the turn about it that
/// leaves the face at the draft angle to the pull, and the drafted unit normal.
#[derive(Debug, Clone, Copy)]
pub struct PlaneDraft {
    /// A point of the hinge.
    pub hinge: Point3,
    /// The hinge's unit direction.
    pub axis: Vec3,
    /// The turn about the hinge, in radians.
    pub turn: f64,
    /// The drafted plane's outward unit normal.
    pub normal: Vec3,
}

/// The plane through `origin` with outward unit normal `n` drafted by `draft`.
pub fn plane_draft(
    origin: Point3,
    n: Vec3,
    draft: &Draft,
) -> std::result::Result<PlaneDraft, DraftRefusal> {
    let (p, big_n, angle) = (draft.pull, draft.neutral_normal, draft.angle);
    if !above(n.cross(p).length(), PLANE_SQUARE_TO_PULL) {
        return Err(DraftRefusal::PlaneAcrossPull);
    }
    // A = n . p, the sine of the face's own lean against the pull; a side within
    // PLANE_ALONG_PULL of parallel to the pull leans by 0
    let along = n.dot(p);
    let along = if along.abs() > PLANE_ALONG_PULL {
        along
    } else {
        0.0
    };
    if p.dot(big_n).abs() < PULL_ACROSS_PLANE {
        return Err(DraftRefusal::PullInNeutralPlane);
    }
    // the hinge's direction n x N, and m . N, the divisor that places it (m = N - n (n . N),
    // the neutral normal's part in the face's plane): enclosed in rounded intervals on the
    // given n and N, and refused unless m . N is known to HINGE_CONDITION of itself
    let (ni, big_ni) = (ivl3(n), ivl3(big_n));
    let along_i = ivl3_cross(ni, big_ni);
    let m_i = ivl3_sub(big_ni, ivl3_scaled(ni, ivl3_dot(ni, big_ni)));
    let m_n = ivl3_dot(m_i, big_ni);
    if !above(m_n.lo, 0.0) || above(m_n.hi - m_n.lo, HINGE_CONDITION * m_n.lo) {
        return Err(DraftRefusal::PlaneParallelToNeutral);
    }
    let Some(mut axis) = unit(n.cross(big_n)) else {
        return Err(DraftRefusal::PlaneParallelToNeutral);
    };
    // the side the plane leans to: d x n along the pull, d = (n x N) / |n x N|, so the
    // sign of ((n x N) x n) . p, proved on the same intervals
    let Some(lean) = proved_sign(ivl3_dot(ivl3_cross(along_i, ni), ivl3(p))) else {
        return Err(DraftRefusal::HingeAlongPull);
    };
    if lean < 0.0 {
        axis = -axis;
    }
    // the point of both planes: from the face's plane's origin along m = N - n (n . N),
    // the neutral normal's part in the face's plane
    let m = big_n - n * n.dot(big_n);
    let hinge = origin + m * ((draft.neutral_origin - origin).dot(big_n) / m.dot(big_n));
    if !(hinge.x.is_finite() && hinge.y.is_finite() && hinge.z.is_finite()) {
        return Err(DraftRefusal::PlaneParallelToNeutral);
    }
    // the turn t about the hinge that adds the draft angle to the face's own lean
    // lambda = atan2(A, |n x p|), as `cone_draft` adds it to a cone's half-angle. The turned
    // normal n cos t + (d x n) sin t meets the pull at A cos t + B sin t, B = (d x n) . p
    // positive by the lean's sign, which must be sin L, L = lambda + angle, |L| < pi/2. For a
    // side along the pull (A = 0) that is sin(t) B = sin(angle), t = asin(sin(angle) / B).
    // Otherwise, n, d x n and d being orthonormal, A^2 + B^2 = 1 - (d . p)^2, so with
    // phi = atan2(A, B) the turn is t + phi = atan2(sin L, sqrt(cos^2 L - (d . p)^2)), the
    // root nearest 0: no sine is inverted, so a lean near square keeps its resolution.
    let lean_dir = axis.cross(n);
    let sin_alpha = lean_dir.dot(p);
    let sense = if angle < 0.0 { -1.0 } else { 1.0 };
    let own = if along == 0.0 {
        0.0
    } else {
        det::atan2(along, n.cross(p).length())
    };
    let across = axis.dot(p).abs();
    // the most the face's lean may reach against the pull about this hinge, |L| <= it: the
    // angle between the hinge and the pull, read as each branch below tests it
    let reach = || {
        if along == 0.0 {
            det::asin(sin_alpha.min(1.0))
        } else {
            det::atan2(
                det::sqrt(((1.0 - across) * (1.0 + across)).max(0.0)),
                across,
            )
        }
    };
    // the largest draft angle the face can turn by this way: the reach less its own lean,
    // moved LIMIT_MARGIN inside the bound so that the face turns by it
    let fits = |reach: f64| sense * (reach - LIMIT_MARGIN) - own;
    if !above(sin_alpha, 0.0) {
        return Err(DraftRefusal::AngleBeyondHinge { largest: 0.0 });
    }
    let target = own + angle;
    if !above(core::f64::consts::FRAC_PI_2, target.abs()) {
        return Err(if across == 0.0 {
            DraftRefusal::LeanPastSquare {
                largest: fits(core::f64::consts::FRAC_PI_2),
            }
        } else {
            DraftRefusal::AngleBeyondHinge {
                largest: fits(reach()),
            }
        });
    }
    let turn = if along == 0.0 {
        let ratio = det::sin(angle) / sin_alpha;
        if ratio.is_nan() || above(ratio.abs(), 1.0) {
            return Err(DraftRefusal::AngleBeyondHinge {
                largest: fits(reach()),
            });
        }
        det::asin(ratio)
    } else {
        let (s, c) = det::sin_cos(target);
        if above(across, c) {
            return Err(DraftRefusal::AngleBeyondHinge {
                largest: fits(reach()),
            });
        }
        det::atan2(s, det::sqrt((c - across) * (c + across))) - det::atan2(along, sin_alpha)
    };
    let normal = n * det::cos(turn) + lean_dir * det::sin(turn);
    Ok(PlaneDraft {
        hinge,
        axis,
        turn,
        normal,
    })
}

/// A cone's drafted cone: the hinge circle's centre and its height on the cone, the radius
/// there, the slope along the pull before and after the draft, `sense`, the pull along the
/// cone's axis (1) or against it (−1), and `lean`, the face looking away from the axis (1)
/// or towards it (−1).
#[derive(Debug, Clone, Copy)]
pub struct ConeDraft {
    /// The cone's own unit axis, the way the pull runs (the pull is along it within the
    /// capi's 1e-9; the drafted cone is about the cone's axis, so it stays a cone).
    pub along: Vec3,
    /// The centre of the cone's circle on the neutral plane.
    pub centre: Point3,
    v0: f64,
    /// The radius on the neutral plane.
    pub r0: f64,
    /// The slope of the radius along the pull.
    pub slope: f64,
    /// The slope of the radius along the pull after the draft.
    pub turned: f64,
    sense: f64,
    /// Which way the drafted face leans: away from the axis (+1) or towards it (-1).
    pub lean: f64,
}

/// The sign of `r . (S_u x S_v)` on the net `net` of a surface about the axis through
/// `on_axis` along `x_axis x y_axis`, `r` the direction away from the axis: 1 where the
/// surface's normal looks away from its axis, -1 where it looks towards it; `None` where no
/// corner of the net proves it, or two corners disagree.
///
/// The sign is proved, not estimated. At a corner of a net clamped in both directions
/// (end knots of multiplicity degree + 1, the first and last spans not empty) the surface
/// is the corner control point `P_c`, and each first derivative is a positive multiple of
/// `±(P_n - P_c)`, `P_n` the corner's neighbour in that direction (+ at the start of the
/// knots, − at the end), the multiple `p / span · w_n / w_c` (Piegl and Tiller, *The NURBS
/// Book*, 2nd ed., eq. 4.9 and §4.4). With the stored homogeneous points `Pw` and positive
/// weights, `w_c w_n (P_n - P_c) = w_c Pw_n - w_n Pw_c` and `w_c (P_c - O) = Pw_c - w_c O`,
/// and with `z = x_axis x y_axis` unnormalised, `|z|^2 r = |z|^2 d - (d . z) z`: so the
/// sign is that of `|z|^2 (d . N) - (d . z)(z . N)`, `d = Pw_c - w_c O` and
/// `N = a_u x a_v` the two scaled derivatives, a polynomial in the stored numbers. It is
/// evaluated in rounded interval arithmetic ([`Ivl`]), which encloses the exact value, and
/// read only where the enclosure excludes 0. The four corners are tried (a cone's corner at
/// its apex has a zero derivative); the sign of a cone's normal against its radial
/// direction is the same everywhere off the apex, so proved corners agree on a valid net.
///
/// # Errors
///
/// Those of reading the net's knots and control points.
pub fn net_sense(
    net: &BSplineSurface,
    on_axis: Point3,
    x_axis: Vec3,
    y_axis: Vec3,
) -> Result<Option<f64>> {
    // the corner indices and the sign of the first derivative's difference at each end,
    // for a clamped direction with at least two control points
    let ends = |param: SurfParamType| -> Result<Option<[(usize, usize, f64); 2]>> {
        let (knots, mult) = net.knots(param, None)?;
        let clamped = |m: Option<&usize>| m == Some(&(net.degree(param) + 1));
        let spans = match (knots.first(), knots.get(1)) {
            (Some(&a), Some(&b)) => above(b, a),
            _ => false,
        } && match (
            knots.last(),
            knots.len().checked_sub(2).and_then(|i| knots.get(i)),
        ) {
            (Some(&b), Some(&a)) => above(b, a),
            _ => false,
        };
        let last = net.number_control_points(param).checked_sub(1);
        Ok(match last {
            Some(last) if last > 0 && spans && clamped(mult.first()) && clamped(mult.last()) => {
                // `last > 0`: `last - 1` does not wrap
                Some([(0, 1, 1.0), (last, last - 1, -1.0)])
            }
            _ => None,
        })
    };
    let (Some(us), Some(vs)) = (ends(SurfParamType::U)?, ends(SurfParamType::V)?) else {
        return Ok(None);
    };
    let o = ivl3(on_axis);
    let z = ivl3_cross(ivl3(x_axis), ivl3(y_axis));
    let zz = ivl3_dot(z, z);
    let mut proved: Option<f64> = None;
    for (iu, nu, su) in us {
        for (iv, nv, sv) in vs {
            let at = |i: usize, j: usize| -> Result<(Ivl3, Ivl, bool)> {
                let (pw, w) = net.control_point(ControlPointForm::HomogeneousRational, i, j)?;
                Ok((ivl3(pw), Ivl::from(w), above(w, 0.0)))
            };
            let (pc, wc, okc) = at(iu, iv)?;
            let (pu, wu, oku) = at(nu, iv)?;
            let (pv, wv, okv) = at(iu, nv)?;
            if !(okc && oku && okv) {
                return Ok(None);
            }
            let a_u = ivl3_scaled(
                ivl3_sub(ivl3_scaled(pu, wc), ivl3_scaled(pc, wu)),
                Ivl::from(su),
            );
            let a_v = ivl3_scaled(
                ivl3_sub(ivl3_scaled(pv, wc), ivl3_scaled(pc, wv)),
                Ivl::from(sv),
            );
            let n = ivl3_cross(a_u, a_v);
            let d = ivl3_sub(pc, ivl3_scaled(o, wc));
            let value = zz * ivl3_dot(d, n) - ivl3_dot(d, z) * ivl3_dot(z, n);
            match (proved, proved_sign(value)) {
                (Some(was), Some(now)) if was != now => return Ok(None),
                (None, now @ Some(_)) => proved = now,
                _ => {}
            }
        }
    }
    Ok(proved)
}

/// The cone `cone` drafted by `draft`, `outward` whether the face's outer faceuse runs with
/// the surface's normal.
pub fn cone_draft(
    cone: &Cone,
    outward: bool,
    draft: &Draft,
) -> Result<std::result::Result<ConeDraft, DraftRefusal>> {
    let (origin, normal, pull, angle) = (
        draft.neutral_origin,
        draft.neutral_normal,
        draft.pull,
        draft.angle,
    );
    let frame = cone.canonical().origin;
    let z = frame.x_axis().cross(frame.y_axis());
    let len = z.length();
    if !(len > 0.0 && len.is_finite()) {
        return Ok(Err(DraftRefusal::AxisNotAlongPull));
    }
    let z = z * (1.0 / len);
    let sense = z.dot(pull);
    if (sense.abs() - 1.0).abs() > AXIS_ALONG_PULL {
        return Ok(Err(DraftRefusal::AxisNotAlongPull));
    }
    let sense = sense.signum();
    let along = z * sense;
    let axis = frame.origin();
    let toward = z.dot(normal);
    if toward.abs() < PULL_ACROSS_PLANE {
        return Ok(Err(DraftRefusal::AxisInNeutralPlane));
    }
    // the hinge circle's centre: the axis on the neutral plane, at the cone's height v0
    let v0 = (origin - axis).dot(normal) / toward;
    let centre = axis + z * v0;
    // the sense: the surface's normal against the direction away from the axis, a sign
    // proved on the net ([`net_sense`]), turned with the outer faceuse
    let Some(s) = net_sense(cone.rev.base(), axis, frame.x_axis(), frame.y_axis())? else {
        return Ok(Err(DraftRefusal::SenseNotProved));
    };
    let s = if outward { s } else { -s };
    // a cylinder (or a cone whose semi-angle is below EFF_ZERO, which the edit treats as
    // one: Cone::lean_cylinder) has its canonical radius everywhere; a cone's slope is its
    // stored semi-angle's tangent, not a difference of radii
    let (r0, slope) = if cone.is_cylinder() {
        (cone.canonical().radius, 0.0)
    } else {
        (cone.radius(v0), cone.tan_semi_angle() * sense)
    };
    if !above(r0, 0.0) {
        return Ok(Err(DraftRefusal::NeutralPlanePastApex));
    }
    let turned = det::tan(det::atan(slope) - s * angle);
    if !turned.is_finite() {
        return Ok(Err(DraftRefusal::ConeCloses));
    }
    Ok(Ok(ConeDraft {
        along,
        centre,
        v0,
        r0,
        slope,
        turned,
        sense,
        lean: s,
    }))
}

/// Maps a net edit that fails with an operation failure (`SolidError::is_operation_failure`)
/// to the refusal [`DraftRefusal::ConeCloses`]; any other error is passed on.
fn cone_edit<T>(r: Result<T>) -> Result<std::result::Result<T, DraftRefusal>> {
    match r {
        Ok(v) => Ok(Ok(v)),
        Err(e) if e.is_operation_failure() => Ok(Err(DraftRefusal::ConeCloses)),
        Err(e) => Err(e),
    }
}

impl Cone {
    /// Not upstream (SolidCraft's `drafted_cone`, tangency-labs/smlib#27, #53): the cone a
    /// face on this cone or cylinder about the pull becomes drafted by `draft`, about its
    /// circle on the neutral plane, so that it leans in going along the pull; `outward`,
    /// whether the face's outer faceuse runs with the surface's normal, says whether the face
    /// looks away from the axis (a pin, its radius shrinking along the pull) or towards it (a
    /// hole, growing). The NURB keeps its parameters, each control point moved radially by
    /// the new radius over the old at its height, so the face's UV trims stay valid: for a
    /// cylinder [`Cone::lean_cylinder`], for a cone the same edit on [`Cone::base_mut`], then
    /// the analytic data rebuilt. The result carries no definition; [`draft_surface`] gives
    /// it one.
    ///
    /// # Errors
    ///
    /// The errors of the evaluations, the edits and the rebuild that are no operation failure
    /// (`SolidError::is_operation_failure`). A pull not along the axis, an axis in the neutral
    /// plane, a sense not proved, or a cone that would close within the face's span is an
    /// `Ok(Err(refusal))`, as is an operation failure of the edits.
    pub fn drafted_about_plane(
        &self,
        k: &Kernel,
        outward: bool,
        draft: &Draft,
    ) -> Result<std::result::Result<Cone, DraftRefusal>> {
        self.drafted_about_plane_in_span(k, outward, draft, None)
    }

    /// [`Self::drafted_about_plane`] over the face's axial parameter span `axial_span`: when
    /// the full NURBS net would close under the draft, and `axial_span` is `Some([lo, hi])`,
    /// only the part of the net covering `[lo, hi]` (with [`WALL_MARGIN`] of its span at each
    /// end, capped so neither the source nor the drafted radius drops below half of its value
    /// at that end) is kept and drafted; a cone that closes within `[lo, hi]` is still refused
    /// with [`DraftRefusal::ConeCloses`].
    ///
    /// # Errors
    ///
    /// As [`Self::drafted_about_plane`], plus those of evaluating or splitting the net when
    /// trimming to `axial_span`.
    pub fn drafted_about_plane_in_span(
        &self,
        k: &Kernel,
        outward: bool,
        draft: &Draft,
        axial_span: Option<[f64; 2]>,
    ) -> Result<std::result::Result<Cone, DraftRefusal>> {
        let d = match cone_draft(self, outward, draft)? {
            Ok(d) => d,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if !net_closes_under_draft(self, &d)? {
            return draft_cone_on_net(self, self, k, &d);
        }
        let Some(span) = axial_span else {
            return Ok(Err(DraftRefusal::ConeCloses));
        };
        let trimmed = match trim_cone_to_axial_span(self, &d, span)? {
            Ok(c) => c,
            Err(refusal) => return Ok(Err(refusal)),
        };
        draft_cone_on_net(self, &trimmed, k, &d)
    }

    /// A radial edit keeps its source axis. End-circle recognition supplies the
    /// parameter conventions, but its fitted centres must not redefine that axis.
    /// Use the positive neutral circle as origin and certify both the implicit
    /// support and its UV parametrisation on the edited form.
    fn drafted_on_source_axis(
        &self,
        k: &Kernel,
        form: BSplineSurface,
        d: ConeDraft,
    ) -> Result<Cone> {
        let mut placement = self.canonical().origin;
        placement.set_origin(d.centre);
        let support = AnalyticSupport::Cone {
            placement,
            base_radius: d.r0,
            semi_angle_deg: det::atan(d.sense * d.turned).to_degrees(),
        };
        let surface = support.build(k, form)?;
        match surface.kind() {
            SurfaceKind::Cone(cone) => Ok((**cone).clone()),
            _ => Err(SolidError::invalid_input(
                OP,
                "a drafted cone keeps its cone kind",
            )),
        }
    }
}

/// Whether any control point of `cone`'s NURBS net closes (non-positive or non-finite radius)
/// under `d`.
fn net_closes_under_draft(cone: &Cone, d: &ConeDraft) -> Result<bool> {
    let net = cone.rev.base();
    let (nu, nv) = (
        net.number_control_points(SurfParamType::U),
        net.number_control_points(SurfParamType::V),
    );
    if cone.is_cylinder() {
        let canonical = cone.canonical();
        let origin = canonical.origin.origin();
        let axis = canonical.origin.x_axis().cross(canonical.origin.y_axis());
        let len = axis.length();
        if !len.is_finite() || len <= 0.0 {
            return Ok(true);
        }
        let axis = axis * (1.0 / len);
        let slope = d.turned * d.sense;
        for i in 0..nu {
            for j in 0..nv {
                let (p, _) = net.control_point(ControlPointForm::EuclideanRational, i, j)?;
                let height = (p - origin).dot(axis);
                let radius = canonical.radius + slope * (height - d.v0);
                if !radius.is_finite()
                    || radius.partial_cmp(&EFF_ZERO) != Some(core::cmp::Ordering::Greater)
                {
                    return Ok(true);
                }
            }
        }
        return Ok(false);
    }
    for i in 0..nu {
        for j in 0..nv {
            let (p, _) = net.control_point(ControlPointForm::EuclideanRational, i, j)?;
            let h = (p - d.centre).dot(d.along);
            let was = cone.radius(d.v0 + h * d.sense);
            let now = d.r0 + h * d.turned;
            if !was.is_finite() || was <= 0.0 || !now.is_finite() || now <= 0.0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Trims `cone`'s NURBS net along its axial parameter to cover `[face_lo, face_hi]` plus
/// [`WALL_MARGIN`] of its span at each end, capped so neither the source nor the drafted
/// radius drops below half of its value at that end. Returns `Ok(Err(DraftRefusal::ConeCloses))`
/// when the cone closes within `[face_lo, face_hi]`.
fn trim_cone_to_axial_span(
    cone: &Cone,
    d: &ConeDraft,
    [face_lo, face_hi]: [f64; 2],
) -> Result<std::result::Result<Cone, DraftRefusal>> {
    if !face_lo.is_finite() || !face_hi.is_finite() || face_lo >= face_hi {
        return Ok(Err(DraftRefusal::ConeCloses));
    }
    let axial_dir = if cone.rev.swap_uv() {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    let nat = cone.rev.base().natural_uv_domain();
    let (nat_lo, nat_hi, other_mid) = if axial_dir == SurfParamType::U {
        (nat.u_min(), nat.u_max(), 0.5 * (nat.v_min() + nat.v_max()))
    } else {
        (nat.v_min(), nat.v_max(), 0.5 * (nat.u_min() + nat.u_max()))
    };
    let lo = face_lo.max(nat_lo);
    let hi = face_hi.min(nat_hi);
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Ok(Err(DraftRefusal::ConeCloses));
    }
    let uv = |t: f64| {
        if axial_dir == SurfParamType::U {
            crate::math::Point2::new(t, other_mid)
        } else {
            crate::math::Point2::new(other_mid, t)
        }
    };
    let p_lo = cone.rev.base().evaluate_point(uv(lo))?;
    let p_hi = cone.rev.base().evaluate_point(uv(hi))?;
    let h_lo = (p_lo - d.centre).dot(d.along);
    let h_hi = (p_hi - d.centre).dot(d.along);
    let r_lo = d.r0 + h_lo * d.turned;
    let r_hi = d.r0 + h_hi * d.turned;
    let (was_lo, was_hi) = if cone.is_cylinder() {
        let r = cone.canonical().radius;
        (r, r)
    } else {
        (
            cone.radius(d.v0 + h_lo * d.sense),
            cone.radius(d.v0 + h_hi * d.sense),
        )
    };
    let positive = |r: f64| r.is_finite() && r > EFF_ZERO;
    if !positive(r_lo) || !positive(r_hi) || !positive(was_lo) || !positive(was_hi) {
        return Ok(Err(DraftRefusal::ConeCloses));
    }
    let span = hi - lo;
    let margin = WALL_MARGIN * span;
    let mut ext_lo = (lo - margin).max(nat_lo);
    let mut ext_hi = (hi + margin).min(nat_hi);
    let cap_ends = |a: f64, b: f64, ext_lo: &mut f64, ext_hi: &mut f64| {
        if b > a {
            *ext_lo = ext_lo.max(lo - 0.5 * a * span / (b - a));
        } else if a > b {
            *ext_hi = ext_hi.min(hi + 0.5 * b * span / (a - b));
        }
    };
    cap_ends(r_lo, r_hi, &mut ext_lo, &mut ext_hi);
    if !cone.is_cylinder() {
        cap_ends(was_lo, was_hi, &mut ext_lo, &mut ext_hi);
    }
    if !ext_lo.is_finite() || !ext_hi.is_finite() || ext_lo >= ext_hi {
        return Ok(Err(DraftRefusal::ConeCloses));
    }
    let mut trimmed = cone.rev.base().copy();
    let tol_lo = EFF_ZERO * 100.0 * (1.0 + ext_lo.abs());
    if ext_lo > nat_lo + tol_lo {
        trimmed = trimmed.split_at(ext_lo, axial_dir)?.1;
    }
    let tol_hi = EFF_ZERO * 100.0 * (1.0 + ext_hi.abs());
    if ext_hi < nat_hi - tol_hi {
        trimmed = trimmed.split_at(ext_hi, axial_dir)?.0;
    }
    let mut out = cone.clone();
    *out.base_mut() = trimmed;
    Ok(Ok(out))
}

/// Drafts `net_cone`'s NURBS net using `source`'s axis and radius law `d`.
fn draft_cone_on_net(
    source: &Cone,
    net_cone: &Cone,
    k: &Kernel,
    d: &ConeDraft,
) -> Result<std::result::Result<Cone, DraftRefusal>> {
    let pull = d.along;
    if net_cone.is_cylinder() {
        return match cone_edit(net_cone.lean_cylinder(k, d.turned * d.sense, d.v0))? {
            Ok(cone) => Ok(Ok(source.drafted_on_source_axis(
                k,
                cone.rev.base().copy(),
                *d,
            )?)),
            Err(refusal) => Ok(Err(refusal)),
        };
    }
    let mut cone = net_cone.clone();
    let net = cone.base_mut();
    let (nu, nv) = (
        net.number_control_points(SurfParamType::U),
        net.number_control_points(SurfParamType::V),
    );
    for i in 0..nu {
        for j in 0..nv {
            let (p, w) =
                match cone_edit(net.control_point(ControlPointForm::EuclideanRational, i, j))? {
                    Ok(pw) => pw,
                    Err(refusal) => return Ok(Err(refusal)),
                };
            let h = (p - d.centre).dot(pull);
            let (was, now) = (source.radius(d.v0 + h * d.sense), d.r0 + h * d.turned);
            if !was.is_finite() || was <= 0.0 || !now.is_finite() || now <= 0.0 {
                return Ok(Err(DraftRefusal::ConeCloses));
            }
            let foot = d.centre + pull * h;
            let moved = foot + (p - foot) * (now / was);
            if let Err(refusal) = cone_edit(net.set_control_point(
                ControlPointForm::EuclideanRational,
                i,
                j,
                moved,
                w,
            ))? {
                return Ok(Err(refusal));
            }
        }
    }
    // `CopyAndAddAnalytics`: the cone's analytic data from its edited NURB.
    if let Err(refusal) = cone_edit(cone.rebuild_step_from_nurb_parameters(k))? {
        return Ok(Err(refusal));
    }
    Ok(Ok(source.drafted_on_source_axis(
        k,
        cone.rev.base().copy(),
        *d,
    )?))
}

/// How far past the face's own span along the pull a drafted extrusion's wall is built, as a
/// fraction of that span, at each end: its two rows of rulings stand off the face, so the
/// faces beside it meet the wall inside its net rather than on its edge.
const WALL_MARGIN: f64 = 0.125;

/// The bound a drafted extrusion's wall is built and certified to: a tenth of the kernel's
/// zone tolerance, as a blend's spans are (`target = 0.1 * tol`).
pub fn wall_target(k: &Kernel) -> f64 {
    0.1 * k.tolerances.zone_tol_3d
}

/// The source of a drafted extrusion's wall ([`wall_of`]): the face's surface, a surface
/// swept straight along the pull, as its net with the straight direction as v (two columns),
/// continued straight to the wall's two rows.
pub struct Wall {
    /// The source's net continued to `[v_a, v_b]`, its straight direction v.
    pub net: Nurb,
    /// Whether the source's straight direction is its u (the net above is its transpose).
    pub swapped: bool,
    /// The signed distances along the net's normal (`S_u x S_v`) of the two rows'
    /// sections: `-h tan(angle)` outward, `h` a row's height along the pull above the
    /// neutral plane.
    pub d: [f64; 2],
    /// The rounding of continuing the source's rows to the wall's.
    rounding: f64,
}

/// The Euclidean point of a control point (its weight divided out).
fn euclid(c: CPoint) -> Point3 {
    if c.w == NOW {
        Point3::new(c.x, c.y, c.z)
    } else {
        Point3::new(c.x / c.w, c.y / c.w, c.z / c.w)
    }
}

/// The wall a face on `source` drafted by `draft` stands on, when `source` is swept straight
/// along the pull from a section across it (the side of an extruded outline) and the neutral
/// plane runs across the pull. The section is the net's rows' first points: each row's two
/// points one vector along the pull apart, all to the zone tolerance, every row's first
/// point at one height along the pull. `span`, the wall's `[v_a, v_b]` in the source's straight parameter,
/// is the net's when re-certifying one; `None` builds a new one, past the source's span by
/// [`WALL_MARGIN`] of it at each end, and a further margin at an end whose row would stand
/// on the neutral plane (a row is the section moved by its height, which must not be 0).
///
/// # Errors
///
/// Those of the source's NURB form and of making the net. A source that is not such a
/// sweep, or a neutral plane not across the pull, is an `Ok(Err(refusal))`.
pub fn wall_of(
    k: &Kernel,
    source: &Surface,
    outward: bool,
    draft: &Draft,
    span: Option<[f64; 2]>,
) -> Result<std::result::Result<Wall, DraftRefusal>> {
    let (pull, normal) = (draft.pull, draft.neutral_normal);
    let Some(form) = as_b_spline(k, source)? else {
        return Ok(Err(DraftRefusal::NotPlaneOrCone));
    };
    let Some(nurb) = form.gw_nurb() else {
        return Ok(Err(DraftRefusal::NotPlaneOrCone));
    };
    let mut nurb = nurb.clone();
    let (p, q) = nurb.degrees();
    let swapped = if q == 1 && nurb.m() == 1 {
        false
    } else if p == 1 && nurb.n() == 1 {
        nurb.swap_uv();
        true
    } else {
        return Ok(Err(DraftRefusal::NotPlaneOrCone));
    };
    // the degree across the straight direction
    let p = nurb.degrees().0;
    let (Some(&v0), Some(&v1), 4) = (
        nurb.v_knots().first(),
        nurb.v_knots().last(),
        nurb.v_knots().len(),
    ) else {
        return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
    };
    if v1.partial_cmp(&v0) != Some(std::cmp::Ordering::Greater) {
        return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
    }
    let zone = k.tolerances.zone_tol_3d;
    let mut rows = Vec::new();
    for row in nurb.rows() {
        let (Some(&a), Some(&b)) = (row.first(), row.get(1)) else {
            return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
        };
        if (a.w == NOW) != (b.w == NOW) || (a.w != NOW && !(a.w > 0.0 && a.w == b.w)) {
            return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
        }
        rows.push((a, b));
    }
    let Some(&(a0, b0)) = rows.first() else {
        return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
    };
    let e0 = euclid(b0) - euclid(a0);
    let mut size: f64 = 0.0;
    for &(a, b) in &rows {
        let (pa, pb) = (euclid(a), euclid(b));
        let e = pb - pa;
        let lateral = e - pull * e.dot(pull);
        if !((e - e0).length() <= zone
            && lateral.length() <= zone
            && (pa - euclid(a0)).dot(pull).abs() <= zone)
        {
            return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
        }
        size = size.max(pa.length()).max(pb.length());
    }
    // a swept side, so the refusal of an oblique neutral plane is its own
    let across = pull.dot(normal);
    if across
        .abs()
        .partial_cmp(&(1.0 - AXIS_ALONG_PULL))
        .is_none_or(std::cmp::Ordering::is_lt)
    {
        return Ok(Err(DraftRefusal::NeutralNotAcrossPull));
    }
    let height = |x: Point3| (x - draft.neutral_origin).dot(normal) / across;
    let (h0, h1) = (height(euclid(a0)), height(euclid(b0)));
    if !(h1 - h0).is_finite() || (h1 - h0).abs() <= zone {
        return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
    }
    // the heights of the rows at v, affine in v
    let dv = v1 - v0;
    let at = |v: f64| h0 + (v - v0) / dv * (h1 - h0);
    let [va, vb] = if let Some(s) = span {
        s
    } else {
        let mut va = v0 - WALL_MARGIN * dv;
        let mut vb = v1 + WALL_MARGIN * dv;
        if at(va) == 0.0 {
            va -= WALL_MARGIN * dv;
        }
        if at(vb) == 0.0 {
            vb += WALL_MARGIN * dv;
        }
        [va, vb]
    };
    if !(va < vb && va.is_finite() && vb.is_finite()) {
        return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
    }
    let (ta, tb) = ((va - v0) / dv, (vb - v0) / dv);
    let towards = |c: CPoint, d: CPoint, t: f64| CPoint {
        x: c.x + t * (d.x - c.x),
        y: c.y + t * (d.y - c.y),
        z: c.z + t * (d.z - c.z),
        w: c.w,
    };
    let net: Vec<Vec<CPoint>> = rows
        .iter()
        .map(|&(a, b)| vec![towards(a, b, ta), towards(a, b, tb)])
        .collect();
    let continued = Nurb::new(net, p, 1, nurb.u_knots().to_vec(), vec![va, va, vb, vb])?;
    // the net normal S_u x S_v against the face's outward one, the transpose reversing it
    let sense = if outward == swapped { -1.0 } else { 1.0 };
    let tan = det::tan(draft.angle);
    let d = [-sense * at(va) * tan, -sense * at(vb) * tan];
    if d.iter().any(|x| !(x.abs() > 0.0 && x.is_finite())) {
        return Ok(Err(DraftRefusal::NotExtrusionAlongPull));
    }
    // three roundings a coordinate (a difference, a product, a sum), at the rows' size
    // times the stretch
    let rounding = gamma(4) * 3f64.sqrt() * size * (1.0 + ta.abs() + tb.abs());
    Ok(Ok(Wall {
        net: continued,
        swapped,
        d,
        rounding,
    }))
}

/// The certified distance of `net` (the wall's straight direction as v, two columns, on
/// the wall's own v knots) from the drafted surface of `wall`: the ruled surface between the
/// wall's two rows' sections each offset by its distance along the net's normal. That
/// surface is linear across, so the distance is the larger of the two rows', each a row of
/// `net` against its offset section ([`offset_bound`] of the row swept along the wall's
/// straight direction, against the wall's net offset by the row's distance), plus the
/// rounding of continuing the source to the wall. Infinite where a row is not certified. A
/// rational net (the turned offsets of a circle's arc, #28777 review) is linear across where the
/// two points of each of its rows carry one weight, which it must.
///
/// # Errors
///
/// `InvalidInput` for a net not of that shape; those of [`offset_bound`].
pub fn wall_distance(k: &Kernel, wall: &Wall, net: &Nurb) -> Result<f64> {
    let shape = |why| SolidError::invalid_input(OP, why);
    let (pg, qg) = net.degrees();
    let one_weight = |row: &[CPoint]| matches!(row, [a, b] if a.w == b.w);
    if qg != 1 || net.m() != 1 || net.v_knots() != wall.net.v_knots() || !net.rows().all(one_weight)
    {
        return Err(shape("a drafted wall's net is ruled between two rows"));
    }
    let (Some(&a0), Some(&b0)) = (wall.net.row(0)?.first(), wall.net.row(0)?.get(1)) else {
        return Err(shape("a drafted wall's source has no row"));
    };
    let along = euclid(b0) - euclid(a0);
    let mut worst: f64 = 0.0;
    for (column, &d) in wall.d.iter().enumerate() {
        let mut lifted = Vec::new();
        for row in net.rows() {
            let c = *row
                .get(column)
                .ok_or_else(|| shape("a drafted wall's net is ruled between two rows"))?;
            // the row stands at its own end of the wall: swept to the other end
            let w = if c.w == NOW { 1.0 } else { c.w };
            let s = if column == 0 { w } else { -w };
            let other = CPoint {
                x: c.x + s * along.x,
                y: c.y + s * along.y,
                z: c.z + s * along.z,
                w: c.w,
            };
            lifted.push(if column == 0 {
                vec![c, other]
            } else {
                vec![other, c]
            });
        }
        let lifted = Nurb::new(
            lifted,
            pg,
            1,
            net.u_knots().to_vec(),
            wall.net.v_knots().to_vec(),
        )?;
        let bound = offset_bound(k, &wall.net, &lifted, d)?;
        if bound
            .partial_cmp(&worst)
            .is_none_or(std::cmp::Ordering::is_gt)
        {
            worst = bound;
        }
    }
    Ok(worst + wall.rounding)
}

/// A drafted surface's definition: the face's surface before the draft, whether the face's
/// outer faceuse runs with its normal, and the draft. Its net is the drafted plane or cone,
/// which is the definition's surface (bound 0), or for a face swept along the pull the
/// certified ruled wall of [`drafted_extrusion`] (bound [`wall_target`]).
#[derive(Debug, Clone)]
pub struct DraftDefinition {
    /// The face's surface before the draft (a plane, cone or cylinder), without a
    /// definition of its own.
    pub(crate) source: Box<Surface>,
    /// Whether the face's outer faceuse runs with the surface's normal.
    pub(crate) outward: bool,
    /// The draft.
    pub(crate) draft: Draft,
    /// The net's bound from the definition: 0 for a plane or cone, [`wall_target`] for a
    /// face swept along the pull.
    pub(crate) bound: f64,
}

impl DraftDefinition {
    /// A definition on a copy of `source`.
    ///
    /// # Errors
    ///
    /// Those of copying the surface.
    pub fn create(k: &Kernel, source: &Surface, outward: bool, draft: Draft) -> Result<Self> {
        let mut s = source.copy(k)?;
        s.clear_definition();
        let bound = match s.kind_with_nurb(k)? {
            SurfaceKind::Plane(_) | SurfaceKind::Cone(_) => 0.0,
            _ => wall_target(k),
        };
        Ok(Self {
            source: Box::new(s),
            outward,
            draft,
            bound,
        })
    }

    /// The face's surface before the draft.
    #[must_use]
    pub fn source(&self) -> &Surface {
        &self.source
    }

    /// Whether the face's outer faceuse runs with the surface's normal.
    #[must_use]
    pub const fn outward(&self) -> bool {
        self.outward
    }

    /// The draft.
    #[must_use]
    pub const fn draft(&self) -> &Draft {
        &self.draft
    }

    /// The net's certified distance from the definition: 0 for a plane or cone, the net is
    /// its surface; for a face swept along the pull, the bound its wall is certified to.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        self.bound
    }

    /// The analytic surface the definition derives, as its implicit equation.
    fn derived(&self, k: &Kernel) -> Result<Implicit> {
        let refuse = |_: DraftRefusal| {
            SolidError::invalid_input(OP_RECERTIFY, "the definition no longer drafts its surface")
        };
        match self.source.kind_with_nurb(k)? {
            SurfaceKind::Plane(plane) => {
                let mut n = plane.position().z_axis();
                if !self.outward {
                    n = -n;
                }
                let d = plane_draft(plane.position().origin(), n, &self.draft).map_err(refuse)?;
                Ok(Implicit::Plane {
                    origin: d.hinge,
                    normal: d.normal,
                })
            }
            SurfaceKind::Cone(c) => {
                let d = cone_draft(c, self.outward, &self.draft)?.map_err(refuse)?;
                Ok(Implicit::Cone {
                    origin: d.centre,
                    axis: d.along,
                    radius: d.r0,
                    tan_angle: d.turned,
                })
            }
            _ => Err(SolidError::invalid_input(
                OP_RECERTIFY,
                "a draft's source is a plane or a cone",
            )),
        }
    }

    /// Re-certifies `net` against this definition: the net's analytic kind is the drafted
    /// one's (a plane for a plane, a cone for a cone or cylinder), and its NURBS form lies on
    /// both its own analytic surface and the one the definition derives ([`lies_on`]).
    /// Returns the distance proved, 0.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming what fails; those of the derivation and of making the forms.
    pub fn recertify(&self, k: &Kernel, net: &Surface) -> Result<f64> {
        let refuse = |why| SolidError::invalid_input(OP_RECERTIFY, why);
        if !matches!(
            self.source.kind_with_nurb(k)?,
            SurfaceKind::Plane(_) | SurfaceKind::Cone(_)
        ) {
            return self.recertify_wall(k, net);
        }
        let derived = self.derived(k)?;
        let label = match (AnalyticSupport::of(net), &derived) {
            (Some(a @ AnalyticSupport::Plane { .. }), Implicit::Plane { .. })
            | (Some(a @ AnalyticSupport::Cone { .. }), Implicit::Cone { .. }) => a.implicit(),
            _ => return Err(refuse("a drafted surface keeps its plane or cone kind")),
        };
        let form =
            as_b_spline(k, net)?.ok_or_else(|| refuse("a drafted surface has a NURBS form"))?;
        if !lies_on(&form, &label)? {
            return Err(refuse(
                "a drafted surface's form is off its own analytic surface",
            ));
        }
        if !lies_on(&form, &derived)? {
            return Err(refuse("a drafted surface is not its definition's"));
        }
        Ok(0.0)
    }

    /// [`DraftDefinition::recertify`] of a face swept along the pull: the net is a B-spline
    /// ruled between two rows in the source's parameters, and its certified distance from
    /// the ruled wall the definition derives over the net's own span ([`wall_distance`]) is
    /// within the definition's bound. Returns that distance.
    fn recertify_wall(&self, k: &Kernel, net: &Surface) -> Result<f64> {
        let refuse = |why| SolidError::invalid_input(OP_RECERTIFY, why);
        let SurfaceKind::BSpline(form) = net.kind() else {
            return Err(refuse("a drafted wall is a B-spline surface"));
        };
        let Some(mut nurb) = form.gw_nurb().cloned() else {
            return Err(refuse("a drafted wall has a net"));
        };
        // the wall's straight direction is the source's: v, or u when the source's is
        let swapped = match wall_of(k, &self.source, self.outward, &self.draft, None)? {
            Ok(w) => w.swapped,
            Err(_) => return Err(refuse("the definition no longer drafts its surface")),
        };
        if swapped {
            nurb.swap_uv();
        }
        let (Some(&va), Some(&vb)) = (nurb.v_knots().first(), nurb.v_knots().last()) else {
            return Err(refuse("a drafted wall has knots"));
        };
        let Ok(wall) = wall_of(k, &self.source, self.outward, &self.draft, Some([va, vb]))? else {
            return Err(refuse("the definition no longer drafts its surface"));
        };
        let distance = wall_distance(k, &wall, &nurb)?;
        if distance
            .partial_cmp(&self.bound)
            .is_none_or(std::cmp::Ordering::is_gt)
        {
            return Err(refuse(
                "a drafted wall is not within its bound of its definition",
            ));
        }
        Ok(distance)
    }

    /// Moves the definition with its net (`Transform`): the source surface, the neutral
    /// plane and the pull by the same motion, the angle kept.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a scale that is not uniform and positive (a draft is not kept
    /// under it); those of the source's transform.
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        let mut factor = 1.0;
        if let Some(sc) = scale {
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !are_same(sc.x, sc.y) || !are_same(sc.x, sc.z) || !(sc.x > EFF_ZERO) {
                return Err(SolidError::invalid_input(
                    "offset::draft::DraftDefinition::transform",
                    "a draft moves rigidly or by a uniform scale",
                ));
            }
            factor = sc.x;
        }
        let draft = self.draft.moved(rotate_n_move, factor)?;
        self.source
            .transform_at_depth(k, rotate_n_move, scale, depth + 1)?;
        self.draft = draft;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;

    /// A cylinder `z = -20..40`, `R = 2` (as a long cutting tool) drafted by `1.64°` about
    /// `z = -30` with `pull = -Z` closes at `z = -30 + 2 / tan(1.64°) ≈ 39.85`, which is
    /// inside the net `[−20, 40]` but outside the face's span `[−10, 30]`. With `axial_span =
    /// None` it is refused with `ConeCloses`; with `Some([10.0, 50.0])` (since the cylinder's
    /// local parameter starts at `0` at `z = -20`) it succeeds, keeps `[10.0, 50.0]` inside
    /// its NURBS domain, and passes `DraftDefinition::recertify`. Past `atan(2/60) ≈ 1.909°`
    /// (`1.95°`), it still closes within the face's span and is refused.
    #[test]
    fn a_long_cylinder_drafted_past_its_unused_end_uses_the_face_span() {
        let k = Kernel::default();
        let cyl = Cone::create_canonical_cylinder(
            &k,
            &Axis2Placement::new(Point3::new(0.0, 0.0, -20.0), Vec3::X, Vec3::Y),
            2.0,
        )
        .unwrap();
        let mut cyl = cyl;
        cyl.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 360.0, 60.0))
            .unwrap();
        let draft_at = |deg: f64| {
            Draft::new(
                Point3::new(0.0, 0.0, -30.0),
                Vec3::Z,
                -Vec3::Z,
                deg.to_radians(),
            )
            .unwrap()
        };
        let d164 = draft_at(1.64);
        assert_eq!(
            cyl.drafted_about_plane_in_span(&k, false, &d164, None)
                .unwrap()
                .unwrap_err(),
            DraftRefusal::ConeCloses
        );
        let drafted = cyl
            .drafted_about_plane_in_span(&k, false, &d164, Some([10.0, 50.0]))
            .unwrap()
            .unwrap();
        let dom = drafted.rev.base().natural_uv_domain();
        let v_ivl = if drafted.rev.swap_uv() {
            dom.u_interval()
        } else {
            dom.v_interval()
        };
        assert!(v_ivl.min() < 10.0 && v_ivl.max() > 50.0, "{v_ivl:?}");
        let surf = Surface::from(drafted);
        let def = DraftDefinition::create(&k, &Surface::from(cyl.clone()), false, d164).unwrap();
        def.recertify(&k, &surf).unwrap();

        let d195 = draft_at(1.95);
        assert_eq!(
            cyl.drafted_about_plane_in_span(&k, false, &d195, Some([10.0, 50.0]))
                .unwrap()
                .unwrap_err(),
            DraftRefusal::ConeCloses
        );
    }

    /// A non-cylinder cone whose unused tail closes under the draft builds when trimmed to the
    /// face's span and still refuses when it closes inside the face's span.
    #[test]
    fn a_long_cone_drafted_past_its_unused_end_uses_the_face_span() {
        let k = Kernel::default();
        let cone = Cone::create_canonical_with_semi_angle(
            &k,
            &Axis2Placement::new(Point3::new(0.0, 0.0, -20.0), Vec3::X, Vec3::Y),
            2.0,
            1.0,
            Some(60.0),
            false,
            false,
        )
        .unwrap();
        // At z = -30, r0 = 2.0 - 10 * tan(1°). Drafted inward by 2.6° (total slope tan(-1.6°)),
        // it closes past z = 30 (outside face [−10, 30] / params [10, 50]) but before z = 40.
        let draft_at = |deg: f64| {
            Draft::new(
                Point3::new(0.0, 0.0, -30.0),
                Vec3::Z,
                -Vec3::Z,
                deg.to_radians(),
            )
            .unwrap()
        };
        let dom = cone.rev.base().natural_uv_domain();
        let v = if cone.rev.swap_uv() {
            dom.u_interval()
        } else {
            dom.v_interval()
        };
        let face_span = [
            v.min() + (10.0 / 60.0) * v.length(),
            v.min() + (50.0 / 60.0) * v.length(),
        ];
        let d26 = draft_at(2.6);
        assert_eq!(
            cone.drafted_about_plane_in_span(&k, false, &d26, None)
                .unwrap()
                .unwrap_err(),
            DraftRefusal::ConeCloses
        );
        let drafted = cone
            .drafted_about_plane_in_span(&k, false, &d26, Some(face_span))
            .unwrap()
            .unwrap();
        let surf = Surface::from(drafted);
        let def = DraftDefinition::create(&k, &Surface::from(cone.clone()), false, d26).unwrap();
        def.recertify(&k, &surf).unwrap();

        let d40 = draft_at(4.0);
        assert_eq!(
            cone.drafted_about_plane_in_span(&k, false, &d40, Some(face_span))
                .unwrap()
                .unwrap_err(),
            DraftRefusal::ConeCloses
        );
    }
}
