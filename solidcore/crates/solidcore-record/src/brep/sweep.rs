//! A screw-swept wall by its definition, as plain data: what a face's
//! [`Surface::Sweep`](super::Surface) holds (SolidCraft's docs/design/screw-surface-record.md).
//! A profile curve carried by a screw motion about an axis (a thread's flank, a coil), the
//! stations and half angles that fix the face's parameters across the turns, and the map from the
//! face's `(u, v)` to the definition's `(w, t)`, and the net's distance from it as the kernel
//! held it. The face's `nurbs` is the wall's net, stored once there.
//!
//! The kernel holds the same fields (`surface::procedural_sweep::ProceduralSweep` with a screw
//! motion) and `solidcore-convert` copies them; the kernel certifies the bound again before the
//! face is an operand, and never works to a smaller one than it proves. Nothing here evaluates, measures or compares
//! geometry: the checks are structural ([`SweepDefinition::validate`]).
//!
//! **The definition.** At `(w, t)`, on the span `[t_i, t_i+1]` of the stations, with
//! `s = 2 (t - t_i) / (t_i+1 - t_i) - 1` and `tau_i = tan(h_i / 2)` (`h_i` the span's half
//! angle), `theta = (t_i + t_i+1) / 2 + 2 atan(tau_i s)` and
//!
//! `S(w, t) = o + R_k(theta) (P(w) - o + e delta(theta)) + k pitch theta / (2 pi)`,
//!
//! `P` the profile, `R_k` the right-handed turn about the unit axis `k` through `o`, and `e`,
//! `delta` the radial law's direction and offset (none: `delta = 0`). Handedness is the sign of
//! the pitch about the right-handed axis: positive is a right-hand screw.

use serde::{Deserialize, Serialize};

use super::{
    Budget, Curve, Invalid, Result, knots, numbers, points as check_points, require, weights,
};

/// The most stations of one wall: `solidcore::sweep::screw::MAX_STATIONS` spans, and one more.
pub const MAX_STATIONS: usize = 12_001;
/// The most `(angle, offset)` pairs of a radial law (`solidcore::sweep::screw::MAX_LAW`).
pub const MAX_LAW: usize = 1024;
/// The widest half angle of a span: an eighth of a turn's span turns at most `pi / 8`
/// (`solidcore::surface::procedural_sweep::MAX_HALF_ANGLE`).
pub const MAX_HALF_ANGLE: f64 = std::f64::consts::TAU / 16.0;

/// A swept wall's definition. The face's `nurbs` is its net.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepDefinition {
    /// The profile `P(w)`: a 3D [`Curve::Spline`] or [`Curve::RationalSpline`].
    pub profile: Curve,
    /// How the profile is carried.
    pub motion: SweepMotion,
    /// The stations across the turns, radians, strictly ascending, at least two: the net's knots
    /// across the turns, and the wall's turn range.
    pub stations: Vec<f64>,
    /// Each span's half angle, one per span of `stations`, each in `(0, MAX_HALF_ANGLE]`.
    pub half_angles: Vec<f64>,
    /// From the face's `(u, v)` to the definition's `(w, t)`.
    pub map: SweepMap,
    /// The net's distance from the definition as the kernel held it, mm: its certified bound,
    /// with the rounding of any motion of the net since. A reader never takes it as proof: the
    /// kernel certifies the net again and keeps the larger of the two.
    pub bound: f64,
}

/// How a sweep carries its profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SweepMotion {
    /// About the axis through `origin` along the unit `axis`, rising `pitch` per turn (signed:
    /// positive is right-handed about `axis`), first moved by the radial `law`, if any.
    Screw {
        origin: [f64; 3],
        axis: [f64; 3],
        pitch: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        law: Option<RadialLaw>,
    },
}

/// The offset `delta(theta)` along the unit `direction`, square to the axis, piecewise linear
/// through (`angles`, `offsets`) (radians of turn, strictly ascending) and held at its first and
/// last offsets beyond them: a taper, or a run-out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RadialLaw {
    pub direction: [f64; 3],
    pub angles: Vec<f64>,
    pub offsets: Vec<f64>,
}

/// `(w, t) = (a[0] + b[0] p, a[1] + b[1] q)`, `(p, q)` the face's `(u, v)`, or `(v, u)` when
/// `swapped`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SweepMap {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub swapped: bool,
}

impl Default for SweepMap {
    fn default() -> Self {
        Self {
            a: [0.0, 0.0],
            b: [1.0, 1.0],
            swapped: false,
        }
    }
}

/// Of length 1 within 10⁻⁹ (its squared length within `2·10⁻⁹` of 1: the record takes no roots).
fn unit(v: [f64; 3]) -> bool {
    (dot(v, v) - 1.0).abs() <= 2e-9
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(&b).map(|(x, y)| x * y).sum()
}

impl SweepDefinition {
    /// The definition's structure, counted against `budget`: a 3D spline or rational spline
    /// profile; a unit axis, and a law's unit direction square to it, within 10⁻⁹; a finite,
    /// non-zero pitch; at least two and at most [`MAX_STATIONS`] stations, strictly ascending;
    /// one half angle per span in `(0, MAX_HALF_ANGLE]`; a bound in `[0, 10³]`; a law of one to [`MAX_LAW`] strictly
    /// ascending angles with an offset each; a map of finite terms and non-zero scales; every
    /// number finite and within 10¹².
    ///
    /// # Errors
    ///
    /// [`Invalid`] naming the first check that fails.
    pub fn validate(&self, budget: &mut Budget) -> Result<()> {
        budget.add(1)?;
        match &self.profile {
            Curve::Spline { knots: k, points } => {
                knots(k, points.len(), budget)?;
                check_points(points, budget)?;
            }
            Curve::RationalSpline {
                knots: k,
                homogeneous,
            } => {
                knots(k, homogeneous.len(), budget)?;
                check_points(homogeneous, budget)?;
                weights(homogeneous)?;
            }
            _ => return Err(Invalid("a sweep's profile is a spline")),
        }
        match &self.motion {
            SweepMotion::Screw {
                origin,
                axis,
                pitch,
                law,
            } => {
                check_points(&[*origin, *axis], budget)?;
                numbers([*pitch])?;
                require(unit(*axis), "a sweep's axis is a unit vector")?;
                require(*pitch != 0.0, "a screw's pitch is not zero")?;
                if let Some(l) = law {
                    require(
                        !l.angles.is_empty()
                            && l.angles.len() <= MAX_LAW
                            && l.angles.len() == l.offsets.len(),
                        "a radial law has an offset at each of its angles",
                    )?;
                    budget.add(l.angles.len() + l.offsets.len())?;
                    check_points(&[l.direction], budget)?;
                    numbers(l.angles.iter().chain(&l.offsets).copied())?;
                    require(
                        l.angles.windows(2).all(|w| w.first() < w.get(1)),
                        "a radial law's angles ascend strictly",
                    )?;
                    require(
                        unit(l.direction) && dot(l.direction, *axis).abs() <= 1e-9,
                        "a radial law's direction is a unit vector square to the axis",
                    )?;
                }
            }
        }
        let n = self.stations.len();
        require(
            (2..=MAX_STATIONS).contains(&n),
            "a sweep has two to MAX_STATIONS stations",
        )?;
        require(
            self.half_angles.len() + 1 == n,
            "a sweep has one half angle per span",
        )?;
        budget.add(n + self.half_angles.len())?;
        numbers(self.stations.iter().copied())?;
        require(
            self.stations.windows(2).all(|w| w.first() < w.get(1)),
            "a sweep's stations ascend strictly",
        )?;
        require(
            self.half_angles
                .iter()
                .all(|&h| h > 0.0 && h <= MAX_HALF_ANGLE),
            "a sweep's spans turn more than nothing and at most an eighth of a turn",
        )?;
        require(
            self.bound.is_finite() && (0.0..=1e3).contains(&self.bound),
            "a sweep's bound",
        )?;
        let SweepMap { a, b, .. } = self.map;
        numbers(a.into_iter().chain(b))?;
        require(
            b.iter().all(|&x| x != 0.0),
            "a sweep's map has non-zero scales",
        )
    }
}

/// A definition curve, with its original polynomial or rational coefficients.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NurbsCurveRecord {
    /// Image dimension.
    pub dim: u32,
    /// Whether the stored coefficients include z.
    pub points_3d: bool,
    /// Polynomial degree.
    pub degree: u32,
    /// Full knot vector.
    pub knots: Vec<f64>,
    /// Weighted coordinates when rational, unweighted coordinates otherwise.
    pub points: Vec<[f64; 3]>,
    /// Rational weights, absent for a polynomial curve.
    pub weights: Option<Vec<f64>>,
}

/// The fitted surface net, with its original coefficients.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NurbsSurfaceRecord {
    /// Degree along u.
    pub u_degree: u32,
    /// Degree along v.
    pub v_degree: u32,
    /// Control-point count along u.
    pub u_count: u32,
    /// Control-point count along v.
    pub v_count: u32,
    /// Full u knot vector.
    pub u_knots: Vec<f64>,
    /// Full v knot vector.
    pub v_knots: Vec<f64>,
    /// Coefficients in u-major order, weighted when rational.
    pub points: Vec<[f64; 3]>,
    /// Rational weights, absent for a polynomial surface.
    pub weights: Option<Vec<f64>>,
}

/// A piecewise linear radial displacement, held constant beyond its endpoints.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RadialLawRecord {
    /// Unit displacement direction.
    pub direction: [f64; 3],
    /// Strictly ascending angles in radians.
    pub angles: Vec<f64>,
    /// Displacement at each angle.
    pub offsets: Vec<f64>,
}

/// A screw motion about an oriented axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrewMotionRecord {
    /// A point on the axis.
    pub origin: [f64; 3],
    /// Unit axis direction.
    pub axis: [f64; 3],
    /// Signed rise per full turn.
    pub pitch: f64,
    /// Optional radial displacement law.
    pub law: Option<RadialLawRecord>,
}

/// The exact source of an approximated normal-offset section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrewOffsetRecord {
    /// Original affine profile, before the normal offset.
    pub source: NurbsCurveRecord,
    /// Signed normal-offset distance.
    pub signed_distance: f64,
    /// Certified section approximation error.
    pub approximation_bound: f64,
}

/// The construction defining a sweep; each motion has its own data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SweepDefinitionRecord {
    /// A profile carried by a screw motion.
    Screw {
        /// Profile used to construct the fitted net.
        profile: NurbsCurveRecord,
        /// Screw motion.
        motion: ScrewMotionRecord,
        /// Exact offset source, when the profile approximates an offset section.
        offset: Option<ScrewOffsetRecord>,
    },
}

/// A sweep's definition, fitted net and certified relationship, in the face's parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProceduralSweepRecord {
    /// Exact defining construction.
    pub definition: SweepDefinitionRecord,
    /// Fitted display and intersection net.
    pub net: NurbsSurfaceRecord,
    /// Net stations along the turn, in radians.
    pub stations: Vec<f64>,
    /// Half angle of each net span.
    pub half: SpanHalfAngles,
    /// Certified net-to-definition distance; the kernel verifies it on reconstruction.
    pub bound: f64,
    /// Affine parameter-map origins.
    pub map_a: [f64; 2],
    /// Affine parameter-map scales.
    pub map_b: [f64; 2],
    /// Whether the face's u and v exchange roles in the map.
    pub swapped: bool,
}

/// The half angles of a retained sweep's spans. Older offset records used one number when
/// every span had the same half angle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SpanHalfAngles {
    /// The same half angle on every span.
    Uniform(f64),
    /// A half angle per span, in station order.
    PerSpan(Vec<f64>),
}

impl SpanHalfAngles {
    /// The half angles as stored. A uniform value is a one-element slice.
    #[must_use]
    pub fn stored(&self) -> &[f64] {
        match self {
            Self::Uniform(h) => std::slice::from_ref(h),
            Self::PerSpan(halves) => halves,
        }
    }
}

/// Dynamic definition data copied by a reconstructed curve referencing this owner.
pub(super) fn reference_cost(s: &ProceduralSweepRecord) -> Result<usize> {
    fn add(total: &mut usize, n: usize) -> Result<()> {
        *total = total.checked_add(n).ok_or(Invalid("item budget"))?;
        Ok(())
    }
    fn curve(total: &mut usize, c: &NurbsCurveRecord) -> Result<()> {
        add(total, c.knots.len())?;
        add(total, c.points.len())?;
        if let Some(weights) = &c.weights {
            add(total, weights.len())?;
        }
        Ok(())
    }
    let mut total = s.stations.len();
    add(&mut total, s.stations.len().saturating_sub(1))?;
    let SweepDefinitionRecord::Screw {
        profile,
        motion,
        offset,
    } = &s.definition;
    curve(&mut total, profile)?;
    if let Some(law) = &motion.law {
        add(&mut total, law.angles.len())?;
        add(&mut total, law.offsets.len())?;
    }
    if let Some(offset) = offset {
        curve(&mut total, &offset.source)?;
    }
    Ok(total)
}

/// Dynamic owner data copied while building the cached exact evaluator.
pub(super) fn evaluator_cost(s: &ProceduralSweepRecord) -> Result<usize> {
    let mut n = reference_cost(s)?;
    for count in [
        s.net.u_knots.len(),
        s.net.v_knots.len(),
        s.net.points.len(),
        s.net.weights.as_ref().map_or(0, Vec::len),
    ] {
        n = n.checked_add(count).ok_or(Invalid("item budget"))?;
    }
    Ok(n)
}

/// Checks counts, finite numbers and resource budgets, without certifying geometry.
pub(super) fn check(s: &ProceduralSweepRecord, budget: &mut Budget) -> Result<()> {
    net(&s.net, budget)?;
    match &s.definition {
        SweepDefinitionRecord::Screw {
            profile,
            motion,
            offset,
        } => {
            curve(profile, budget)?;
            check_points(&[motion.origin, motion.axis], budget)?;
            numbers([motion.pitch])?;
            require(motion.pitch != 0.0, "zero screw pitch")?;
            if let Some(law) = &motion.law {
                check_points(&[law.direction], budget)?;
                budget.add(law.angles.len())?;
                budget.add(law.offsets.len())?;
                numbers(law.angles.iter().chain(&law.offsets).copied())?;
                require(
                    !law.angles.is_empty() && law.angles.len() == law.offsets.len(),
                    "screw radial-law counts",
                )?;
                require(
                    law.angles.windows(2).all(|w| matches!(w, [a, b] if a < b)),
                    "screw radial-law angles",
                )?;
            }
            if let Some(offset) = offset {
                curve(&offset.source, budget)?;
                numbers([offset.signed_distance, offset.approximation_bound])?;
                require(
                    offset.approximation_bound >= 0.0,
                    "negative screw section bound",
                )?;
            }
        }
    }
    budget.add(s.stations.len())?;
    numbers(s.stations.iter().copied())?;
    numbers([s.bound])?;
    numbers(s.map_a.into_iter().chain(s.map_b))?;
    require(s.bound >= 0.0, "negative sweep bound")?;
    require(s.map_b.iter().all(|b| *b != 0.0), "singular sweep map")?;
    require(
        (2..=MAX_STATIONS).contains(&s.stations.len())
            && s.stations.windows(2).all(|w| matches!(w, [a, b] if a < b)),
        "sweep stations",
    )?;
    if let SpanHalfAngles::PerSpan(halves) = &s.half {
        require(halves.len() == s.stations.len() - 1, "sweep span count")?;
        budget.add(halves.len())?;
    }
    require(
        s.half
            .stored()
            .iter()
            .all(|&h| h > 0.0 && h <= MAX_HALF_ANGLE),
        "sweep half angles",
    )
}

fn curve(c: &NurbsCurveRecord, budget: &mut Budget) -> Result<()> {
    require(c.dim == 3 && c.points_3d, "sweep profile dimension")?;
    degree(c.degree, &c.knots, c.points.len())?;
    knots(&c.knots, c.points.len(), budget)?;
    check_points(&c.points, budget)?;
    check_weights(c.weights.as_deref(), c.points.len(), budget)
}

fn net(n: &NurbsSurfaceRecord, budget: &mut Budget) -> Result<()> {
    let u = usize::try_from(n.u_count).map_err(|_| Invalid("sweep net u count"))?;
    let v = usize::try_from(n.v_count).map_err(|_| Invalid("sweep net v count"))?;
    degree(n.u_degree, &n.u_knots, u)?;
    degree(n.v_degree, &n.v_knots, v)?;
    require(u.checked_mul(v) == Some(n.points.len()), "sweep net counts")?;
    knots(&n.u_knots, u, budget)?;
    knots(&n.v_knots, v, budget)?;
    check_points(&n.points, budget)?;
    check_weights(n.weights.as_deref(), n.points.len(), budget)
}

fn degree(degree: u32, knots: &[f64], count: usize) -> Result<()> {
    let degree = usize::try_from(degree).map_err(|_| Invalid("sweep degree"))?;
    let expected = count.checked_add(degree).and_then(|n| n.checked_add(1));
    require(
        expected == Some(knots.len()),
        "sweep knot and degree counts",
    )
}

fn check_weights(weights: Option<&[f64]>, count: usize, budget: &mut Budget) -> Result<()> {
    if let Some(weights) = weights {
        budget.add(weights.len())?;
        require(weights.len() == count, "sweep weight count")?;
        numbers(weights.iter().copied())?;
        require(weights.iter().all(|w| *w >= 1e-12), "sweep rational weight")?;
    }
    Ok(())
}
