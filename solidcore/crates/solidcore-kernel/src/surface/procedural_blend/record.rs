//! A procedural blend as plain data (#2388): everything its definition S needs, and its
//! certified net B, as serde records. Data only: nothing here evaluates, measures or
//! compares geometry, and nothing depends on the kernel's types, so the module moves into
//! `solidcore-record` unchanged (`docs/layers.md`). The kernel's side, the exact rebuild and
//! the net's re-certification, is [`super::convert`] and
//! [`crate::surface::procedural_blend::ProceduralBlend::recertify`].
//!
//! Not upstream. Its numbers are the kernel's stored values, bit for bit: a NURBS keeps
//! its control points as stored (weighted when rational) and its full knot vectors, so a
//! record written, read back and rebuilt evaluates as the blend it was written from.
//!
//! Deviations: none (no upstream counterpart). Recursion: [`ProceduralBlendRecord::validate`]
//! walks nested supports at most [`RECORD_MAX_DEPTH`] deep and refuses deeper records
//! before descending.

use serde::{Deserialize, Serialize};

/// The most definitions a record nests, the kernel's `SM_BLEND_MAX_DEPTH` (a round on a
/// round on a round).
pub const RECORD_MAX_DEPTH: u32 = 3;

/// A NURBS curve of a definition (the leader, a seed, a radius law), as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NurbsCurveRecord {
    /// The curve's image dimension (`m_lDim`): 2 or 3.
    pub dim: u32,
    /// Whether the control points carry a z (the NURB's own dimension).
    pub points_3d: bool,
    /// The degree p.
    pub degree: u32,
    /// The full knot vector, `points.len() + degree + 1` knots.
    pub knots: Vec<f64>,
    /// The control points as stored: `(w x, w y, w z)` when rational, else `(x, y, z)`;
    /// z is 0 when `points_3d` is false.
    pub points: Vec<[f64; 3]>,
    /// The weights, one per control point, when the curve is rational.
    pub weights: Option<Vec<f64>>,
}

/// A NURBS surface (a support, or the net B), as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NurbsSurfaceRecord {
    /// The degree in u.
    pub u_degree: u32,
    /// The degree in v.
    pub v_degree: u32,
    /// The number of control points along u.
    pub u_count: u32,
    /// The number of control points along v.
    pub v_count: u32,
    /// The full u knot vector, `u_count + u_degree + 1` knots.
    pub u_knots: Vec<f64>,
    /// The full v knot vector, `v_count + v_degree + 1` knots.
    pub v_knots: Vec<f64>,
    /// The control points u-major (`points[i * v_count + j]`), as stored: weighted when
    /// rational.
    pub points: Vec<[f64; 3]>,
    /// The weights, one per control point, when the surface is rational.
    pub weights: Option<Vec<f64>>,
}

/// A cone or cylinder the NURBS form was built from: the placement's origin and axes,
/// the radius at the origin, and the semi-angle in degrees (0 for a cylinder). The axis
/// is `x_axis × y_axis`. A reader uses it only where the form lies on that cone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RevolutionRecord {
    /// A point of the axis, where [`Self::radius`] is measured.
    pub origin: [f64; 3],
    /// The placement's unit X axis, the sweep's 0° direction.
    pub x_axis: [f64; 3],
    /// The placement's unit Y axis, square to [`Self::x_axis`].
    pub y_axis: [f64; 3],
    /// The radius at [`Self::origin`].
    pub radius: f64,
    /// The semi-angle, degrees. 0 is a cylinder.
    pub semi_angle_deg: f64,
}

/// A plane the NURBS form was built from: its placement's origin and orthonormal axes,
/// and the parameter scales along those axes. A reader uses it only where the form lies
/// on that plane and reproduces its parametrisation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlaneSupportRecord {
    /// The placement's origin, the point at `(u, v) = (0, 0)`.
    pub origin: [f64; 3],
    /// The placement's unit X axis.
    pub x_axis: [f64; 3],
    /// The placement's unit Y axis, square to [`Self::x_axis`].
    pub y_axis: [f64; 3],
    /// The parameter scales `[su, sv]` along `x_axis` and `y_axis`.
    pub uv_scale: [f64; 2],
}

/// The analytic kind of a support, a label beside its NURBS form, which is the support's
/// one geometric truth: the kernel derives the analytic surface from the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SupportKindRecord {
    /// No analytic kind: a B-spline surface (or a kind the record keeps as its form only).
    #[default]
    Free,
    /// A plane.
    Plane,
    /// A cylinder.
    Cylinder,
    /// A cone.
    Cone,
    /// A sphere.
    Sphere,
    /// A torus.
    Torus,
}

impl SupportKindRecord {
    /// Whether it is [`Self::Free`], the kind a foot blend's record without a net kind has.
    #[must_use]
    pub fn is_free(&self) -> bool {
        *self == Self::Free
    }
}

/// A surface the ball rolls on: a NURBS form (what the stations are solved on) with its
/// analytic kind, or itself a blend by its definition.
#[allow(clippy::large_enum_variant)] // boxing the NURBS form would allocate every support
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SupportRecord {
    /// A surface by its NURBS form, and its analytic kind.
    Nurbs {
        /// The analytic kind ([`SupportKindRecord::Free`]: none).
        kind: SupportKindRecord,
        /// The NURBS form.
        form: NurbsSurfaceRecord,
        /// The cone or cylinder the form was built from. None for any other surface.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revolution: Option<RevolutionRecord>,
        /// The plane the form was built from. None for any other surface.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plane: Option<PlaneSupportRecord>,
    },
    /// A procedural blend (nested, at most [`RECORD_MAX_DEPTH`] deep in all).
    Blend(Box<ProceduralBlendRecord>),
}

/// The ball's radius.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RadiusRecord {
    /// A ball of constant offsets from the two supports.
    Constant {
        /// The offsets from S1 and S2. A chamfer signs them towards the inside of its reference wedge.
        offsets: [f64; 2],
    },
    /// A ball whose radius is the x of a curve over the leader's parameter.
    Law(NurbsCurveRecord),
    /// No ball: a chamfer whose setbacks hold at every station
    /// ([`ChamferKindRecord::Setbacks`]). The leader is the edge itself, extended past its
    /// ends and stored as written; the seeds are the feet's (u, v) on each support.
    Edge,
    /// The ball's offsets are set by the chamfer's setbacks at each pair of feet: equal ones
    /// (one rolling radius) or, since T-7073, two that differ (each support's own offset; a
    /// reader from before refuses those).
    EqualSetback,
}

/// How a chamfer's size was asked for (#2486).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ChamferSizeRecord {
    /// The setbacks from the edge along supports 1 and 2.
    Distances([f64; 2]),
    /// The setback along support 1 and the chamfer's angle (radians) to it.
    DistanceAngle {
        /// The setback along support 1.
        distance: f64,
        /// The chamfer's angle to support 1.
        angle: f64,
    },
    /// The chord between the rails.
    Chord(f64),
}

/// How a chamfer's sizes hold along its edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChamferKindRecord {
    /// Converted to the constant offsets of a ball's centre at the wedge angle `wedge`: the
    /// sizes hold where that wedge was measured (every record written before the kind).
    #[default]
    Offsets,
    /// Setbacks held at every station: each foot a straight line of its size from the edge, in
    /// the plane square to the edge (`blend::fillet_section::setback_station`). Its radius is
    /// [`RadiusRecord::Edge`] and its `wedge` is 0, which no chamfer of offsets has: a reader
    /// that does not know the kind refuses the wedge rather than read offsets. Its sizes are
    /// two distances or a chord; a distance and an angle under it is reserved, not defined
    /// yet (the angle's reference is undecided), and refused. Nothing builds one yet: the
    /// kernel refuses it when read.
    Setbacks,
}

impl ChamferKindRecord {
    /// Whether it is [`Self::Offsets`], the kind a record without one has.
    #[must_use]
    pub fn is_offsets(&self) -> bool {
        *self == Self::Offsets
    }
}

/// A chamfer's sizes and the wedge angle they were converted to offsets at (#2486), or
/// setbacks held at every station.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChamferRecord {
    /// The sizes as asked.
    pub size: ChamferSizeRecord,
    /// The angle between the supports the sizes were converted at; 0 for
    /// [`ChamferKindRecord::Setbacks`].
    pub wedge: f64,
    /// How the sizes hold; absent (and not written) for [`ChamferKindRecord::Offsets`], so a
    /// record of offsets reads and writes as it did before the kind.
    #[serde(default, skip_serializing_if = "ChamferKindRecord::is_offsets")]
    pub kind: ChamferKindRecord,
}

impl ChamferRecord {
    /// The structural check of a chamfer's numbers: finite; a chamfer of setbacks of two
    /// distances or a chord, positive, its wedge 0.
    ///
    /// # Errors
    ///
    /// The [`RecordError`] for `field`.
    pub fn validate(&self, field: &'static str) -> Result<(), RecordError> {
        let sizes = match self.size {
            ChamferSizeRecord::Distances([a, b]) => [a, b, self.wedge],
            ChamferSizeRecord::DistanceAngle { distance, angle } => [distance, angle, self.wedge],
            ChamferSizeRecord::Chord(l) => [l, l, self.wedge],
        };
        if !all_finite(&sizes) {
            return Err(refuse(field, "a definition's numbers are finite"));
        }
        if self.kind == ChamferKindRecord::Setbacks {
            let [a, b, _] = sizes;
            if !(a > 0.0 && b > 0.0) {
                return Err(refuse(field, "a chamfer of setbacks has positive sizes"));
            }
            if self.wedge != 0.0 {
                return Err(refuse(field, "a chamfer of setbacks has no wedge: it is 0"));
            }
            if matches!(self.size, ChamferSizeRecord::DistanceAngle { .. }) {
                return Err(refuse(
                    field,
                    "a chamfer of setbacks by a distance and an angle is not defined yet",
                ));
            }
        }
        Ok(())
    }

    /// Whether its sizes are setbacks held at every station.
    #[must_use]
    pub fn is_setbacks(&self) -> bool {
        self.kind == ChamferKindRecord::Setbacks
    }
}

/// The affine map from the net's (u, v) to the definition's (s, t):
/// `(s, t) = (a[0] + b[0] p, a[1] + b[1] q)`, `(p, q)` = `(u, v)`, or `(v, u)` when swapped.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ParameterMapRecord {
    /// The offsets a.
    pub a: [f64; 2],
    /// The scales b.
    pub b: [f64; 2],
    /// Whether `(p, q)` is `(v, u)`.
    pub swapped: bool,
}

/// The definition S of a rolling-ball blend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlendDefinitionRecord {
    /// The supports S1, S2, by value.
    pub supports: [SupportRecord; 2],
    /// The ball's side of each support, +1 or -1 along its normal.
    pub sides: [f64; 2],
    /// The radius: constant offsets, or a law.
    pub radius: RadiusRecord,
    /// The section's order n: 0 the chord (a chamfer), 1 the ball's circle, 2 to 4 a G^n
    /// section.
    pub order: u32,
    /// The thumbweight w for n >= 2 (the equal area rule's marker, or a value below 1);
    /// 0 for n = 1.
    pub thumbweight: f64,
    /// The leader (centre line) the stations are solved in; it fixes s.
    pub leader: NurbsCurveRecord,
    /// The seeds: each foot's (u, v) on its support over s, the stations' Newton starts.
    pub seeds: [NurbsCurveRecord; 2],
    /// The certified bound ε: the net is within ε of S.
    pub bound: f64,
    /// The map from the net's parameters to the definition's.
    pub map: ParameterMapRecord,
    /// A chamfer's sizes (order 0): what its offsets were asked as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfer: Option<ChamferRecord>,
    /// With a law: the section is the circle about the ball's centre in the plane square to
    /// the leader (a round square to its edge), not the circle the balls' envelope touches the
    /// ball along. Absent: the rolling ball's (a reader from before reads it so).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub square_to_edge: bool,
}

/// A procedural blend: its definition S and its certified net B.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProceduralBlendRecord {
    /// The definition S.
    pub definition: BlendDefinitionRecord,
    /// The net B, within the definition's bound of S.
    pub net: NurbsSurfaceRecord,
}

/// What a record's structural check refused: the field and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordError {
    /// The field, as a path (`definition.leader.knots`).
    pub field: &'static str,
    /// What is wrong with it.
    pub reason: &'static str,
}

impl core::fmt::Display for RecordError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.field, self.reason)
    }
}

impl std::error::Error for RecordError {}

const fn refuse(field: &'static str, reason: &'static str) -> RecordError {
    RecordError { field, reason }
}

fn all_finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn points_finite(points: &[[f64; 3]]) -> bool {
    points.iter().all(|p| all_finite(p))
}

fn revolution_finite(r: &RevolutionRecord) -> bool {
    points_finite(&[r.origin, r.x_axis, r.y_axis])
        && r.radius.is_finite()
        && r.semi_angle_deg.is_finite()
}

fn plane_finite(p: &PlaneSupportRecord) -> bool {
    points_finite(&[p.origin, p.x_axis, p.y_axis])
        && p.uv_scale[0].is_finite()
        && p.uv_scale[1].is_finite()
        && p.uv_scale[0] != 0.0
        && p.uv_scale[1] != 0.0
}

fn validate_support_form(
    form: &NurbsSurfaceRecord,
    revolution: Option<&RevolutionRecord>,
    plane: Option<&PlaneSupportRecord>,
    field: &'static str,
) -> Result<(), RecordError> {
    form.validate(field)?;
    if revolution.is_some_and(|r| !revolution_finite(r)) {
        return Err(refuse(field, "a cone or cylinder's numbers are finite"));
    }
    if plane.is_some_and(|p| !plane_finite(p)) {
        return Err(refuse(
            field,
            "a plane's numbers are finite with non-zero scales",
        ));
    }
    Ok(())
}

/// `count + degree + 1`, or `None` past `usize`.
fn knot_count(count: usize, degree: u32) -> Option<usize> {
    let degree = usize::try_from(degree).ok()?;
    count.checked_add(degree)?.checked_add(1)
}

impl NurbsCurveRecord {
    /// The structural check: a degree of at least 1, `points + degree + 1` knots, a weight
    /// per point when rational, a dimension of 2 or 3 (a 3D curve has 3D points), and
    /// every number finite.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met, naming `field`.
    pub fn validate(&self, field: &'static str) -> Result<(), RecordError> {
        if !(self.dim == 2 || self.dim == 3) || (self.dim == 3 && !self.points_3d) {
            return Err(refuse(field, "a curve's dimension is 2 or 3"));
        }
        if self.degree < 1 || self.points.len() <= self.degree as usize {
            return Err(refuse(
                field,
                "a curve has degree 1 or more and degree + 1 points",
            ));
        }
        if knot_count(self.points.len(), self.degree) != Some(self.knots.len()) {
            return Err(refuse(field, "a curve has points + degree + 1 knots"));
        }
        if let Some(w) = &self.weights {
            if w.len() != self.points.len() || !all_finite(w) {
                return Err(refuse(
                    field,
                    "a rational curve has a finite weight per point",
                ));
            }
        }
        if !all_finite(&self.knots) || !points_finite(&self.points) {
            return Err(refuse(field, "a curve's numbers are finite"));
        }
        Ok(())
    }
}

impl NurbsSurfaceRecord {
    /// The structural check: degrees of at least 1, `u_count * v_count` points, each
    /// direction's `count + degree + 1` knots, a weight per point when rational, and every
    /// number finite.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met, naming `field`.
    pub fn validate(&self, field: &'static str) -> Result<(), RecordError> {
        let (nu, nv) = (self.u_count as usize, self.v_count as usize);
        if self.u_degree < 1
            || self.v_degree < 1
            || nu <= self.u_degree as usize
            || nv <= self.v_degree as usize
        {
            return Err(refuse(
                field,
                "a surface has degree 1 or more and degree + 1 points each way",
            ));
        }
        if nu.checked_mul(nv) != Some(self.points.len()) {
            return Err(refuse(field, "a surface has u_count * v_count points"));
        }
        if knot_count(nu, self.u_degree) != Some(self.u_knots.len())
            || knot_count(nv, self.v_degree) != Some(self.v_knots.len())
        {
            return Err(refuse(
                field,
                "a surface has count + degree + 1 knots each way",
            ));
        }
        if let Some(w) = &self.weights {
            if w.len() != self.points.len() || !all_finite(w) {
                return Err(refuse(
                    field,
                    "a rational surface has a finite weight per point",
                ));
            }
        }
        if !all_finite(&self.u_knots) || !all_finite(&self.v_knots) || !points_finite(&self.points)
        {
            return Err(refuse(field, "a surface's numbers are finite"));
        }
        Ok(())
    }
}

impl ProceduralBlendRecord {
    /// The structural check of the whole record, nested supports included: every curve
    /// and surface as their own checks, the definition's numbers finite, and supports
    /// nested at most [`RECORD_MAX_DEPTH`] deep. The kernel's rebuild checks what the
    /// numbers mean (orders, sides, radii, the net against S).
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        self.validate_at(1)
    }

    /// [`Self::validate`] of a record `depth` definitions deep (1 at the top).
    fn validate_at(&self, depth: u32) -> Result<(), RecordError> {
        if depth > RECORD_MAX_DEPTH {
            return Err(refuse(
                "definition.supports",
                "blends nest at most 3 definitions deep",
            ));
        }
        let d = &self.definition;
        for support in &d.supports {
            match support {
                SupportRecord::Nurbs {
                    form,
                    revolution,
                    plane,
                    ..
                } => validate_support_form(
                    form,
                    revolution.as_ref(),
                    plane.as_ref(),
                    "definition.supports",
                )?,
                SupportRecord::Blend(b) => b.validate_at(depth + 1)?,
            }
        }
        let numbers = [
            d.sides[0],
            d.sides[1],
            d.thumbweight,
            d.bound,
            d.map.a[0],
            d.map.a[1],
            d.map.b[0],
            d.map.b[1],
        ];
        if !all_finite(&numbers) {
            return Err(refuse("definition", "a definition's numbers are finite"));
        }
        if let Some(c) = &d.chamfer {
            c.validate("definition.chamfer")?;
        }
        // a chamfer of setbacks has no ball, and only it has none
        let setbacks = d.chamfer.is_some_and(|c| c.is_setbacks());
        if setbacks != matches!(d.radius, RadiusRecord::Edge) || (setbacks && d.order != 0) {
            return Err(refuse(
                "definition.radius",
                "a chamfer of setbacks, of order 0, has the edge for its radius, and only it has",
            ));
        }
        match &d.radius {
            RadiusRecord::Constant { offsets } => {
                if !all_finite(offsets) {
                    return Err(refuse(
                        "definition.radius",
                        "a definition's numbers are finite",
                    ));
                }
            }
            RadiusRecord::Law(law) => law.validate("definition.radius")?,
            RadiusRecord::Edge => {}
            RadiusRecord::EqualSetback => {
                if d.order != 0
                    || !matches!(d.chamfer.as_ref().map(|c| (c.size, c.kind)),
                    Some((ChamferSizeRecord::Distances([a, b]), ChamferKindRecord::Offsets))
                        if a > 0.0 && b > 0.0)
                {
                    return Err(refuse(
                        "definition.radius",
                        "a local wedge needs a chamfer of two positive setbacks",
                    ));
                }
            }
        }
        d.leader.validate("definition.leader")?;
        for seed in &d.seeds {
            seed.validate("definition.seeds")?;
        }
        self.net.validate("net")
    }

    /// How deep definitions nest in this record: 1, or one more than its deepest blend
    /// support (bounded by [`RECORD_MAX_DEPTH`] + 1: it stops descending past that).
    #[must_use]
    pub fn depth(&self) -> u32 {
        self.depth_at(1)
    }

    fn depth_at(&self, depth: u32) -> u32 {
        if depth > RECORD_MAX_DEPTH {
            return depth;
        }
        let mut deepest = depth;
        for support in &self.definition.supports {
            if let SupportRecord::Blend(b) = support {
                deepest = deepest.max(b.depth_at(depth + 1));
            }
        }
        deepest
    }
}

/// The exact class of a round whose net is its definition (#2485).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExactClassRecord {
    /// A straight spine: the cylinder about it.
    Line,
    /// A circle about a common axis: the section turned about it.
    Circle,
    /// One point: a piece of the ball.
    Point,
    /// A chamfer between planes (#2486): the plane through the feet of its line spine.
    Chord,
    /// A conic spine.
    Conic,
    /// One of a pair of conics.
    ConicPair,
    /// A nodal quartic spine.
    NodalQuartic,
}

/// The analytic kind of an exact net, a label beside its NURBS form as a support's is
/// ([`SupportKindRecord`]): the kernel derives the analytic surface from the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExactNetKindRecord {
    /// A plane.
    Plane,
    /// A cylinder.
    Cylinder,
    /// A cone.
    Cone,
    /// A sphere.
    Sphere,
    /// A torus.
    Torus,
    /// A surface of revolution: its first section turned about the axis of its circles.
    Revolution,
    /// A ball patch: a rational patch on its sphere.
    BallPatch,
    /// A B-spline surface, the form itself (the rational classes' exact surfaces).
    BSpline,
}

/// An exact net: its analytic kind and its NURBS form, as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExactNetRecord {
    /// The analytic kind.
    pub kind: ExactNetKindRecord,
    /// The NURBS form.
    pub form: NurbsSurfaceRecord,
}

/// What an exact round's class is read with beside its supports.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClassInputsRecord {
    /// The `(u, v)` each support's quadric is read at.
    pub uv: [[f64; 2]; 2],
    /// The signed offset of the ball's centre from each support along its normal.
    pub offsets: [f64; 2],
    /// The ball's centre the spine is classified at.
    pub centre: [f64; 3],
    /// The tolerance placements are decided within.
    pub tol: f64,
    /// Whether a collapsed offset crossed by the other is the ball's piece.
    pub ball_on_collapsed: bool,
    /// Whether the radii can change along the edge.
    pub radii_can_change: bool,
}

/// A round of an exact class (#2485): its definition (supports, ball, section, leader and
/// what its class is read with) and its net, the exact surface, at a bound of 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExactRoundRecord {
    /// The class.
    pub class: ExactClassRecord,
    /// The supports S1, S2, by value.
    pub supports: [SupportRecord; 2],
    /// The ball's radius (0 for the chord).
    pub radius: f64,
    /// The section's order: 1, the ball's circle; 0, the chord.
    pub order: u32,
    /// The leader (the centre line), where the class's construction makes one.
    pub leader: Option<NurbsCurveRecord>,
    /// What the class is read with beside the supports.
    pub inputs: ClassInputsRecord,
    /// A chamfer's sizes (the chord, #2486).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfer: Option<ChamferRecord>,
    /// How the net's parameter runs along the leader: `a + b w`, `w` its u (or v).
    pub leader_map: LeaderMapRecord,
    /// The net, the exact surface.
    pub net: ExactNetRecord,
}

/// How an exact round's net runs along its leader: the leader's parameter is `a + b w`,
/// `w` the net's u, or its v when `along_v`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeaderMapRecord {
    /// The offset a.
    pub a: f64,
    /// The scale b.
    pub b: f64,
    /// Whether the leader runs along the net's v.
    pub along_v: bool,
}

impl ExactRoundRecord {
    /// The structural check: every curve and surface as their own checks, the supports
    /// NURBS forms (an exact round's faces are never blends), its numbers finite, an
    /// order of 1 and a positive radius.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        for support in &self.supports {
            match support {
                SupportRecord::Nurbs {
                    form,
                    revolution,
                    plane,
                    ..
                } => validate_support_form(form, revolution.as_ref(), plane.as_ref(), "supports")?,
                SupportRecord::Blend(_) => {
                    return Err(refuse("supports", "an exact round's supports are faces"))
                }
            }
        }
        let i = &self.inputs;
        let numbers = [
            self.radius,
            i.uv[0][0],
            i.uv[0][1],
            i.uv[1][0],
            i.uv[1][1],
            i.offsets[0],
            i.offsets[1],
            i.centre[0],
            i.centre[1],
            i.centre[2],
            i.tol,
            self.leader_map.a,
            self.leader_map.b,
        ];
        if !all_finite(&numbers) {
            return Err(refuse("inputs", "an exact round's numbers are finite"));
        }
        if self.leader_map.b == 0.0 {
            return Err(refuse("leader_map", "the leader's map is singular"));
        }
        // the chord (#2486): order 0, no ball, its sizes; a round: the ball's circle
        if self.class == ExactClassRecord::Chord {
            let Some(c) = &self.chamfer else {
                return Err(refuse("chamfer", "a chord keeps its chamfer's sizes"));
            };
            if self.order != 0 || self.radius != 0.0 {
                return Err(refuse(
                    "order",
                    "a chord's section is of order 0, with no ball",
                ));
            }
            let sizes = match c.size {
                ChamferSizeRecord::Distances([a, b]) => [a, b, c.wedge],
                ChamferSizeRecord::DistanceAngle { distance, angle } => [distance, angle, c.wedge],
                ChamferSizeRecord::Chord(l) => [l, l, c.wedge],
            };
            if !all_finite(&sizes) {
                return Err(refuse("chamfer", "an exact round's numbers are finite"));
            }
            if c.is_setbacks() {
                return Err(refuse(
                    "chamfer",
                    "an exact round's chamfer is of offsets: one of setbacks has no exact class yet",
                ));
            }
        } else {
            if self.radius <= 0.0 {
                return Err(refuse("radius", "the ball's radius is positive"));
            }
            if self.order != 1 || self.chamfer.is_some() {
                return Err(refuse(
                    "order",
                    "an exact round's section is the ball's circle",
                ));
            }
        }
        if let Some(leader) = &self.leader {
            leader.validate("leader")?;
        }
        self.net.form.validate("net.form")
    }
}

/// A face's blend definition without its net, which is the face's surface: what a body's
/// record keeps of a procedural blend's face or of a round of an exact class's
/// (`solidcore-record`'s `brep::blend::BlendDefinition` holds the same fields, and
/// `solidcore-convert` copies them). [`super::convert::face_definition`] reads one off a face,
/// [`super::convert::adopt_definitions`] gives it back, rebuilt and re-certified.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FaceDefinition {
    /// A procedural blend's definition S.
    Procedural(Box<BlendDefinitionRecord>),
    /// A round of an exact class's definition.
    ExactRound(Box<ExactRoundDefinition>),
    /// A certified offset sheet's definition `S + d n` (record version 5).
    Offset(Box<OffsetDefinitionRecord>),
    /// An offset of a procedural blend by its definition (record version 5).
    BlendOffset(Box<BlendOffsetRecord>),
}

/// The definition a certified offset sheet keeps: its base `S`, the signed distance `d` along
/// the base's normal, the bound its net is certified within of `S + d n`, and the map from the
/// net's parameters to the base's. Its record is `solidcore-record`'s
/// `brep::blend::OffsetDefinitionRecord`, field for field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OffsetDefinitionRecord {
    /// The base S, as stored.
    pub base: NurbsSurfaceRecord,
    /// The signed distance d along the base's normal.
    pub distance: f64,
    /// The certified bound of the net from `S + d n` at the same parameters.
    pub bound: f64,
    /// The map from the net's (u, v) to the base's.
    pub map: ParameterMapRecord,
}

impl OffsetDefinitionRecord {
    /// The structural check: the base as its own check, and the distance, bound and map finite.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        self.base.validate("offset.base")?;
        let numbers = [
            self.distance,
            self.bound,
            self.map.a[0],
            self.map.a[1],
            self.map.b[0],
            self.map.b[1],
        ];
        if !all_finite(&numbers) {
            return Err(refuse("offset", "a definition's numbers are finite"));
        }
        Ok(())
    }
}

/// An offset of a procedural blend by its definition: the blend kept whole, the signed distance
/// along its definition's normal, and the bound its net is certified within. Its record is
/// `solidcore-record`'s `brep::blend::BlendOffsetRecord`, field for field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlendOffsetRecord {
    /// The blend whose definition is offset: its definition S and its net B.
    pub blend: ProceduralBlendRecord,
    /// The signed distance d along S's normal.
    pub distance: f64,
    /// The bound G is certified within of `B + d n_B`, proved again on read.
    pub net_bound: f64,
}

impl BlendOffsetRecord {
    /// The structural check: the blend, the distance finite and not zero, the bound finite and
    /// not negative.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        self.blend.validate()?;
        if !(self.distance.is_finite() && self.distance != 0.0) {
            return Err(refuse(
                "blend_offset.distance",
                "an offset's distance is finite and not zero",
            ));
        }
        if !(self.net_bound.is_finite() && self.net_bound >= 0.0) {
            return Err(refuse(
                "blend_offset.net_bound",
                "a bound is finite and not negative",
            ));
        }
        Ok(())
    }
}

/// An [`ExactRoundRecord`] without its net's form, which is the face's surface: the definition
/// and the net's analytic kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExactRoundDefinition {
    /// The class.
    pub class: ExactClassRecord,
    /// The supports S1, S2, by value.
    pub supports: [SupportRecord; 2],
    /// The ball's radius (0 for the chord).
    pub radius: f64,
    /// The section's order: 1, the ball's circle; 0, the chord.
    pub order: u32,
    /// The leader (the centre line), where the class's construction makes one.
    pub leader: Option<NurbsCurveRecord>,
    /// What the class is read with beside the supports.
    pub inputs: ClassInputsRecord,
    /// A chamfer's sizes (the chord, #2486).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfer: Option<ChamferRecord>,
    /// How the net's parameter runs along the leader.
    pub leader_map: LeaderMapRecord,
    /// The net's analytic kind.
    pub net_kind: ExactNetKindRecord,
}

/// A face of a blend corner's (#2488): its corner kind's definition and its net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CornerRecord {
    /// A Swept turn's torus.
    Swept(SweptCornerRecord),
    /// An End's patch on its support face.
    End(EndCornerRecord),
    /// A Setback's fill patch.
    Setback(SetbackCornerRecord),
    /// A Mixed corner's face.
    Mixed(Box<MixedCornerRecord>),
    /// A tight-corner bridge patch (#17346 / solidcore#2546).
    TightCorner(Box<TightCornerRecord>),
}

/// A tight-corner bridge patch (#17346 / solidcore#2546): a round of radius `round_radius` (`R >= r`)
/// crossing a same-convexity vertical cylinder of radius `corner_radius` (`r`) between two
/// planar walls square to the base plane, its net the exact `3 x 3` rational biquadratic patch
/// derived from the four actual support faces (`base`, `cylinder`, `walls`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TightCornerRecord {
    /// The base plane face (floor / top plane `F`).
    pub base: SupportRecord,
    /// The vertical corner cylinder face `Cr` of radius `r`.
    pub cylinder: SupportRecord,
    /// The two flanking planar wall faces `[W1, W2]` in `u = 0, u = 1` order.
    pub walls: [SupportRecord; 2],
    /// Point `O_r` on the cylinder's axis, lying in the base plane.
    pub axis_origin: [f64; 3],
    /// Unit ball-side normal of the base plane.
    pub base_normal: [f64; 3],
    /// Unit ball-side normals `[n_1, n_2]` of the two flanking walls.
    pub wall_normals: [[f64; 3]; 2],
    /// Radius `r > 0` of the vertical corner cylinder.
    pub corner_radius: f64,
    /// Radius `R >= r` of the crossing round.
    pub round_radius: f64,
    /// The construction tolerance.
    pub tol: f64,
    /// The net, the exact `3 x 3` rational biquadratic patch.
    pub net: NurbsSurfaceRecord,
}

/// A Swept turn (#2488): the end section of its two rounds revolved about the side edge,
/// its net the exact torus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SweptCornerRecord {
    /// The face both rounds meet, a plane.
    pub common: SupportRecord,
    /// A point of the side edge's line.
    pub axis_point: [f64; 3],
    /// The side edge's unit direction.
    pub axis: [f64; 3],
    /// The two rounds' balls' centres at the side vertex.
    pub centres: [[f64; 3]; 2],
    /// The balls' radius.
    pub radius: f64,
    /// The tolerance the construction decided the turn within.
    pub tol: f64,
    /// The net, the torus: its label and NURBS form.
    pub net: SupportRecord,
}

/// An End's patch (#2488): its support face's surface and the patch's boundary, its net
/// the support's surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndCornerRecord {
    /// The support face's surface.
    pub support: SupportRecord,
    /// The patch's loop's curves.
    pub boundary: Vec<NurbsCurveRecord>,
    /// The net: its label and NURBS form.
    pub net: SupportRecord,
}

/// A face at a Setback: its plane, its normal out of the material; or, beside a curved face
/// (#2343), the natural quadric it is (`quadric`), `point` then its axis point (a cone's
/// apex) or centre and `normal` its unit normal out of the material at the corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlaneRecord {
    /// A point of the plane; a quadric's axis point or centre.
    pub point: [f64; 3],
    /// Its unit normal (a quadric's at the corner).
    pub normal: [f64; 3],
    /// The quadric, where the face is no plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quadric: Option<QuadricRecord>,
}

/// What a curved face at a Setback is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuadricKindRecord {
    /// A circular cylinder.
    Cylinder,
    /// A circular cone.
    Cone,
    /// A sphere.
    Sphere,
}

/// A curved face at a Setback as its fill reads it (#2343): a cylinder or cone about the axis
/// through its record's point, of `radius` there and `radius + slope h` at `h` along the
/// axis, or a sphere about the point of `radius`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct QuadricRecord {
    /// What it is.
    pub kind: QuadricKindRecord,
    /// A cylinder's or cone's unit axis.
    pub axis: [f64; 3],
    /// Its radius at the point (a cone's at its apex, 0).
    pub radius: f64,
    /// A cone's change of radius along its axis (a cylinder's and sphere's 0).
    pub slope: f64,
    /// `+1` where the material is inside it, `-1` outside.
    pub side: f64,
}

/// A round at a Setback as its fill reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetbackRoundRecord {
    /// Its surface: a NURBS form with its label, or a procedural blend.
    pub surface: SupportRecord,
    /// Whether its rails run along u (else along v).
    pub along_u: bool,
    /// The rail parameter of its end section.
    pub end: f64,
    /// Whether the corner lies at rail parameters above `end`.
    pub corner_above: bool,
}

/// A Setback's fill patch (#2488): the fill's definition (the faces' planes, the rounds at
/// their end sections, the rule's order and tolerance, the corner's convexity and its
/// certified containment), the patch's index in the fill, and its net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SetbackCornerRecord {
    /// The faces' planes.
    pub faces: Vec<PlaneRecord>,
    /// The rounds, one per face.
    pub rounds: Vec<SetbackRoundRecord>,
    /// The fill's order: 1 (G1) or 2 (G2).
    pub order: u32,
    /// The length the faces and the rounds' ends are matched to.
    pub tol: f64,
    /// Whether the corner's edges are convex.
    pub convex: bool,
    /// The most the fill stands past a face, certified (at most `tol`).
    pub containment: f64,
    /// Whether the fill was built with the convexity certificate (#13775). Defaults in
    /// records saved before the field: their fills were not certified.
    #[serde(default)]
    pub certified: bool,
    /// The axial changes to the cylinder springs, one per face. Older records have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) spring_lifts: Vec<f64>,
    /// The patch's index: setback patches first, then the interior parts.
    pub patch: u32,
    /// The net, the patch.
    pub net: NurbsSurfaceRecord,
}

/// A piecewise Bezier curve in R^4 (homogeneous), segment s on `[brk[s], brk[s + 1]]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BezierCurveRecord {
    /// The breaks.
    pub brk: Vec<f64>,
    /// The segments' control points, all of one degree.
    pub seg: Vec<Vec<[f64; 4]>>,
}

/// A side of a Mixed face and its ribbon, as the Coons rule reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixedSideRecord {
    /// The side.
    pub c: BezierCurveRecord,
    /// Its transversal direction field.
    pub dir: BezierCurveRecord,
    /// Whether the field is the one shared along X-V.
    pub shared: bool,
    /// alpha, beta, gamma at its ends.
    pub val: [[f64; 3]; 2],
    /// Their derivatives.
    pub der: [[f64; 3]; 2],
    /// The field at its ends.
    pub dir_val: [[f64; 4]; 2],
    /// The field's derivative at its ends.
    pub dir_der: [[f64; 4]; 2],
    /// The derivative's part per unit of the inflection's rate at its ends.
    pub dir_k: [[f64; 4]; 2],
    /// The cross field in the side's tangent's place.
    pub t: BezierCurveRecord,
    /// Whether it has one.
    pub has_t: bool,
}

/// A Mixed corner's face (#2488): its rule (the Coons patch of its four sides, the chamfer's
/// for chamfers, turned or not), its supports (the two trimmed blends and T), its trimline's
/// blend, side and uv, its conic's side, the construction's tolerance and its net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MixedCornerRecord {
    /// The two blends B1, B2.
    pub blends: [SupportRecord; 2],
    /// T.
    pub common: SupportRecord,
    /// The four sides c0, c1, d0, d1.
    pub sides: Vec<MixedSideRecord>,
    /// Whether the rule is the chamfer's Coons patch (bilinear unless two sides lie in a
    /// plane wall).
    pub bilinear: bool,
    /// Whether the patch is turned.
    pub transposed: bool,
    /// The trimline's blend (0 or 1).
    pub blend: u32,
    /// The trimline's side.
    pub trim_side: u32,
    /// The trimline's uv on its blend.
    pub trim_uv: BezierCurveRecord,
    /// The conic's side.
    pub conic_side: u32,
    /// The construction's tolerance.
    pub tol: f64,
    /// The net.
    pub net: NurbsSurfaceRecord,
}

impl BezierCurveRecord {
    fn validate(&self, field: &'static str) -> Result<(), RecordError> {
        // (an empty curve is a field the rule does not read)
        if !(self.brk.is_empty() && self.seg.is_empty()) && self.brk.len() != self.seg.len() + 1 {
            return Err(refuse(field, "a curve has one break more than segments"));
        }
        let degree = self.seg.first().map_or(0, Vec::len);
        if self.seg.first().is_some_and(Vec::is_empty) {
            return Err(refuse(field, "a curve's segments have control points"));
        }
        if self.seg.iter().any(|s| s.len() != degree)
            || !all_finite(&self.brk)
            || self.seg.iter().flatten().any(|q| !all_finite(q))
        {
            return Err(refuse(
                field,
                "a curve's segments are of one degree and finite",
            ));
        }
        Ok(())
    }

    /// [`BezierCurveRecord::validate`], and a curve the rule reads: one segment or more
    /// (an empty curve is refused where the rule reads the field), its breaks strictly
    /// increasing from 0 to 1, no two closer than the rounding the algebra's union of breaks
    /// merges (`algebra::breaks_merge`). The kernel makes every Mixed side and trim curve on
    /// `[0, 1]` (the rule reads the sides' ends at 0 and 1), and its algebra refines two curves
    /// to the union of their breaks, so a curve over another range, or with breaks out of
    /// order, would leave the two with different segment counts.
    fn validate_read(&self, field: &'static str) -> Result<(), RecordError> {
        self.validate(field)?;
        if self.seg.is_empty() {
            return Err(refuse(field, "a curve the rule reads has a segment"));
        }
        if !self.brk.windows(2).all(|w| matches!(w, [a, b] if a < b)) {
            return Err(refuse(field, "a curve's breaks strictly increase"));
        }
        if self
            .brk
            .windows(2)
            .any(|w| matches!(w, [a, b] if crate::blend::blend_corner::mixed::algebra::breaks_merge(*a, *b)))
        {
            return Err(refuse(
                field,
                "a curve's breaks lie farther apart than the rounding its algebra merges",
            ));
        }
        if self.brk.first() != Some(&0.0) || self.brk.last() != Some(&1.0) {
            return Err(refuse(field, "a curve the rule reads runs from 0 to 1"));
        }
        Ok(())
    }
}

/// Whether two of the sorted `breaks` lie within the rounding the Mixed algebra's union
/// merges (`algebra::breaks_merge`) but are not one break to its refinement
/// (`algebra::breaks_coincide`).
///
/// The check is conservative: it may refuse a record the algebra would combine soundly, in
/// two cases. It pools the trim curve's breaks, though the rule only evaluates that curve and
/// never combines it with another; and it tests every pair within merging distance, though
/// `union` compares a break only with the last break it kept (with `x`, `y` coinciding,
/// `y`, `z` merging and `x`, `z` not merging, `union` drops `y`, keeps `z`, and never
/// compares `y` with `z`). Both need two breaks that merge but do not coincide: on `[0, 1]`
/// their gap `y - x` exceeds `1e-14·(1 + |y|) >= 1e-14` and is at most
/// `1e-13·(1 + |y|) <= 2e-13`. So only a record holding two breaks `1e-14` to `2e-13` apart
/// can be over-refused; the records the kernel writes for its own Mixed faces pass (the
/// round-trip tests rebuild each of them).
fn mixed_breaks_split(breaks: &[f64]) -> bool {
    use crate::blend::blend_corner::mixed::algebra::{breaks_coincide, breaks_merge};
    breaks.iter().enumerate().any(|(i, &x)| {
        breaks
            .iter()
            .skip(i + 1)
            .take_while(|&&y| breaks_merge(x, y))
            .any(|&y| y != x && !breaks_coincide(x, y))
    })
}

/// A support or net of a corner's: a NURBS form (corners' faces are not blends here).
fn corner_surface(s: &SupportRecord, field: &'static str) -> Result<(), RecordError> {
    match s {
        SupportRecord::Nurbs {
            form,
            revolution,
            plane,
            ..
        } => validate_support_form(form, revolution.as_ref(), plane.as_ref(), field),
        SupportRecord::Blend(_) => Err(refuse(field, "a corner's face is a NURBS form")),
    }
}

impl CornerRecord {
    /// The structural check: every curve and surface as their own checks, its numbers
    /// finite, a positive radius and tolerance, a torus label on a Swept turn's net, a
    /// bounded End.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        match self {
            Self::Swept(r) => {
                corner_surface(&r.common, "common")?;
                corner_surface(&r.net, "net")?;
                if !matches!(
                    r.net,
                    SupportRecord::Nurbs {
                        kind: SupportKindRecord::Torus,
                        ..
                    }
                ) {
                    return Err(refuse("net", "a swept turn's net is a torus"));
                }
                let [c0, c1] = r.centres;
                if !points_finite(&[r.axis_point, r.axis, c0, c1])
                    || !all_finite(&[r.radius, r.tol])
                {
                    return Err(refuse("swept", "a swept turn's numbers are finite"));
                }
                if !(r.radius > 0.0 && r.tol > 0.0) {
                    return Err(refuse(
                        "radius",
                        "a swept turn's radius and tolerance are positive",
                    ));
                }
                Ok(())
            }
            Self::End(r) => {
                corner_surface(&r.support, "support")?;
                corner_surface(&r.net, "net")?;
                if r.boundary.is_empty() {
                    return Err(refuse("boundary", "an end's patch is bounded"));
                }
                for c in &r.boundary {
                    c.validate("boundary")?;
                }
                Ok(())
            }
            Self::Setback(r) => {
                let n = r.rounds.len();
                if n < 3 || r.faces.len() != n {
                    return Err(refuse(
                        "rounds",
                        "a setback's fill has a round per face, three or more",
                    ));
                }
                if !r.spring_lifts.is_empty()
                    && (r.spring_lifts.len() != n
                        || r.spring_lifts.iter().zip(&r.faces).any(|(&lift, face)| {
                            !lift.is_finite()
                                || (lift != 0.0
                                    && face
                                        .quadric
                                        .is_none_or(|q| q.kind != QuadricKindRecord::Cylinder))
                        }))
                {
                    return Err(refuse(
                        "spring_lifts",
                        "a setback needs one finite spring lift per face, zero off cylinders",
                    ));
                }
                for round in &r.rounds {
                    match &round.surface {
                        SupportRecord::Nurbs {
                            form,
                            revolution,
                            plane,
                            ..
                        } => validate_support_form(
                            form,
                            revolution.as_ref(),
                            plane.as_ref(),
                            "rounds",
                        )?,
                        SupportRecord::Blend(b) => b.validate()?,
                    }
                    if !round.end.is_finite() {
                        return Err(refuse("rounds", "a round's end is finite"));
                    }
                }
                for f in &r.faces {
                    if !points_finite(&[f.point, f.normal]) {
                        return Err(refuse("faces", "a face's plane is finite"));
                    }
                    if let Some(q) = &f.quadric {
                        let radius_ok = match q.kind {
                            QuadricKindRecord::Cone => q.radius >= 0.0 && q.slope > 0.0,
                            QuadricKindRecord::Cylinder | QuadricKindRecord::Sphere => {
                                q.radius > 0.0 && q.slope == 0.0
                            }
                        };
                        let valid = points_finite(&[q.axis])
                            && q.radius.is_finite()
                            && q.slope.is_finite()
                            && radius_ok
                            && (q.side == 1.0 || q.side == -1.0);
                        if !valid {
                            return Err(refuse(
                                "faces",
                                "a curved face is a cylinder or sphere of positive radius or a cone opening along its axis, with a side of +1 or -1",
                            ));
                        }
                    }
                }
                if !(r.order == 1 || r.order == 2) {
                    return Err(refuse("order", "a setback's fill is G1 or G2"));
                }
                if !(r.tol.is_finite() && r.tol > 0.0 && r.containment.is_finite()) {
                    return Err(refuse(
                        "tol",
                        "a setback's tolerance is finite and positive",
                    ));
                }
                if (r.patch as usize) >= 2 * n {
                    return Err(refuse(
                        "patch",
                        "a setback's fill has two patches per round",
                    ));
                }
                r.net.validate("net")
            }
            Self::Mixed(r) => {
                for b in &r.blends {
                    match b {
                        SupportRecord::Nurbs {
                            form,
                            revolution,
                            plane,
                            ..
                        } => validate_support_form(
                            form,
                            revolution.as_ref(),
                            plane.as_ref(),
                            "blends",
                        )?,
                        SupportRecord::Blend(b) => b.validate()?,
                    }
                }
                corner_surface(&r.common, "common")?;
                if r.sides.len() != 4 || r.blend > 1 || r.trim_side > 3 || r.conic_side > 3 {
                    return Err(refuse("sides", "a mixed face has four sides on two blends"));
                }
                // the rule reads every side, and the Coons rule (not the chamfer's) its
                // field and, where it has one, its cross field too
                for side in &r.sides {
                    side.c.validate_read("sides")?;
                    if r.bilinear {
                        side.dir.validate("sides")?;
                    } else {
                        side.dir.validate_read("sides")?;
                    }
                    if side.has_t && !r.bilinear {
                        side.t.validate_read("sides")?;
                    } else {
                        side.t.validate("sides")?;
                    }
                    let numbers = side.val.iter().chain(&side.der).flatten();
                    let fields = side
                        .dir_val
                        .iter()
                        .chain(&side.dir_der)
                        .chain(&side.dir_k)
                        .flatten();
                    if !numbers.chain(fields).all(|x| x.is_finite()) {
                        return Err(refuse("sides", "a side's numbers are finite"));
                    }
                }
                r.trim_uv.validate_read("trim_uv")?;
                // the algebra refines the curves it combines to the union of their breaks:
                // two breaks of different curves the union merges must be one break to the
                // refinement too, or the two curves keep different segment counts
                let mut breaks: Vec<f64> = r.trim_uv.brk.clone();
                for side in &r.sides {
                    breaks.extend_from_slice(&side.c.brk);
                    if !r.bilinear {
                        breaks.extend_from_slice(&side.dir.brk);
                        if side.has_t {
                            breaks.extend_from_slice(&side.t.brk);
                        }
                    }
                }
                breaks.sort_by(f64::total_cmp);
                if mixed_breaks_split(&breaks) {
                    return Err(refuse(
                        "sides",
                        "breaks of two curves the algebra merges are one break to its refinement",
                    ));
                }
                if !(r.tol.is_finite() && r.tol > 0.0) {
                    return Err(refuse(
                        "tol",
                        "a mixed face's tolerance is finite and positive",
                    ));
                }
                r.net.validate("net")
            }
            Self::TightCorner(r) => {
                corner_surface(&r.base, "base")?;
                corner_surface(&r.cylinder, "cylinder")?;
                corner_surface(&r.walls[0], "walls")?;
                corner_surface(&r.walls[1], "walls")?;
                let [n0, n1] = r.wall_normals;
                if !points_finite(&[r.axis_origin, r.base_normal, n0, n1])
                    || !all_finite(&[r.corner_radius, r.round_radius, r.tol])
                {
                    return Err(refuse(
                        "tight_corner",
                        "a tight corner's numbers are finite",
                    ));
                }
                if !(r.corner_radius > 0.0 && r.round_radius >= r.corner_radius && r.tol > 0.0) {
                    return Err(refuse(
                        "radius",
                        "a tight corner requires 0 < corner_radius <= round_radius and positive tol",
                    ));
                }
                r.net.validate("net")
            }
        }
    }
}

/// A drafted face's surface (`offset::draft`): the face's surface before the draft, the
/// sense of its outer faceuse and the draft, its net the drafted plane or cone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftRecord {
    /// The face's surface before the draft: its label and NURBS form.
    pub source: SupportRecord,
    /// Whether the face's outer faceuse runs with the surface's normal.
    pub outward: bool,
    /// The neutral plane's origin.
    pub neutral_origin: [f64; 3],
    /// The neutral plane's unit normal.
    pub neutral_normal: [f64; 3],
    /// The unit pull.
    pub pull: [f64; 3],
    /// The draft angle, radians.
    pub angle: f64,
    /// The net, the drafted plane or cone: its label and NURBS form.
    pub net: SupportRecord,
}

impl DraftRecord {
    /// The structural check: the two surfaces NURBS forms with a plane, cylinder or cone
    /// label (the net a plane or a cone), every number finite.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        corner_surface(&self.source, "source")?;
        corner_surface(&self.net, "net")?;
        let kind = |s: &SupportRecord| match s {
            SupportRecord::Nurbs { kind, .. } => Some(*kind),
            SupportRecord::Blend(_) => None,
        };
        let (Some(source), Some(net)) = (kind(&self.source), kind(&self.net)) else {
            return Err(refuse("source", "a draft's surfaces are NURBS forms"));
        };
        let drafted = matches!(
            (source, net),
            (SupportKindRecord::Plane, SupportKindRecord::Plane)
                | (
                    SupportKindRecord::Cylinder | SupportKindRecord::Cone,
                    SupportKindRecord::Cone
                )
        );
        if !drafted {
            return Err(refuse(
                "net",
                "a drafted plane is a plane, a drafted cone a cone",
            ));
        }
        if !points_finite(&[self.neutral_origin, self.neutral_normal, self.pull])
            || !self.angle.is_finite()
        {
            return Err(refuse("draft", "a draft's numbers are finite"));
        }
        Ok(())
    }
}

/// One station of a multi-section blend's cross-section (`sweep::section_blend`): its point
/// and how the blend leaves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionFrameRecord {
    /// The point.
    pub p: [f64; 3],
    /// The direction the blend leaves in.
    pub leave: [f64; 3],
    /// The curvature vector along `leave`.
    pub bend: [f64; 3],
    /// The arc-length derivative of `bend` along `leave`.
    pub bend_change: [f64; 3],
}

/// The continuity a multi-section blend holds at an end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndOrderRecord {
    /// Position.
    G0,
    /// And tangent direction.
    G1,
    /// And curvature.
    G2,
    /// And change of curvature.
    G3,
}

/// A motion a net took (`Transform`'s arguments): the placement's origin and axes as
/// stored, and the scale applied first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionRecord {
    /// The placement's origin.
    pub origin: [f64; 3],
    /// The placement's x axis.
    pub x_axis: [f64; 3],
    /// The placement's y axis.
    pub y_axis: [f64; 3],
    /// The scale, when given.
    pub scale: Option<[f64; 3]>,
}

/// A multi-section blend's surface (`sweep::section_blend`, #3140): its cross-sections, end
/// orders and crowns, the motions its net took since it was made, and the net.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionBlendRecord {
    /// The cross-sections in order, each its stations.
    pub sections: Vec<Vec<SectionFrameRecord>>,
    /// The continuity at the first and the last section.
    pub orders: [EndOrderRecord; 2],
    /// The crowns at the first and the last section.
    pub crown: [f64; 2],
    /// The motions, in order.
    pub motions: Vec<MotionRecord>,
    /// Whether the cross-sections close smoothly on themselves, the net running over that seam
    /// (`closed_section_blend`). Left out when they do not, as records made before it read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// The net.
    pub net: NurbsSurfaceRecord,
}

impl SectionBlendRecord {
    /// The structural check: the net a NURBS form, every number finite. What the blend
    /// itself refuses (counts, crowns, coincident sections) its rebuild refuses.
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        self.net.validate("net")?;
        let frames_finite = self
            .sections
            .iter()
            .flatten()
            .all(|f| points_finite(&[f.p, f.leave, f.bend, f.bend_change]));
        if !frames_finite {
            return Err(refuse("sections", "a section's numbers are finite"));
        }
        if !all_finite(&self.crown) {
            return Err(refuse("crown", "a crown is finite"));
        }
        let motions_finite = self.motions.iter().all(|m| {
            points_finite(&[m.origin, m.x_axis, m.y_axis]) && m.scale.is_none_or(|s| all_finite(&s))
        });
        if !motions_finite {
            return Err(refuse("motions", "a motion's numbers are finite"));
        }
        Ok(())
    }
}

/// How a weld bead's span ends (`blend::weld_bead::BeadEnd`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BeadEndRecord {
    /// Cut off square to the joint, in the station's plane.
    Square,
    /// A 45-degree ramp down to the end's point on the joint.
    Taper,
    /// Rounded within one bead reach.
    Round,
}

/// A shaped end's leg law (`blend::foot_blend::FootRamp`): the face's piece is the end's zone,
/// from `full` (the whole section) to `tip` (the root alone), the legs and the sagitta the
/// weld's times the shape's share between.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FootRampRecord {
    /// Where the whole section stands, the leader's parameter.
    pub full: f64,
    /// Where the bead ends in a point on the root, the leader's parameter.
    pub tip: f64,
    /// The shape: `Taper` or `Round`.
    pub end: BeadEndRecord,
}

/// A foot blend's section face (`blend::foot_blend`, a weld bead's, #15129): its definition
/// (the supports and the face's side on each, the leader and the face's piece of it, the legs,
/// the sagitta (and the second half's, for a face of two halves), the weld's spans and end
/// shapes, the face's leg law at a shaped end, the fit
/// tolerance and the motions its net took) and its net. A kind of its own, so no reader that
/// predates it can read a bead as another kind. A face of two halves is fields added to it
/// (`second_half`, `half`): a reader older than the halves ignores them and reads a half's face
/// as one arc over the whole chord at that half's sagitta. Recertifying a curved half's net
/// against that arc refuses it; a flat half between two planes is not refused, since the whole
/// chord lies in the same plane and the plane's check does not compare the half's extent with
/// the chord's. Such a reader keeps that face with a whole-chord definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FootBlendRecord {
    /// The supports S1, S2, by value (faces: NURBS forms with their kinds).
    pub supports: [SupportRecord; 2],
    /// Each face's side, `+1` or `-1`: the face leaves the root along `side (n x e')`, `n` the
    /// support's own normal there and `e'` the leader's tangent.
    pub sides: [f64; 2],
    /// The leader: the joint edge's curve as its B-spline form.
    pub leader: NurbsCurveRecord,
    /// The face's piece of the leader's parameter, `a < b`.
    pub interval: [f64; 2],
    /// The legs on S1 and S2, straight from the root to the toe.
    pub legs: [f64; 2],
    /// The arc's height over the chord: `> 0` convex, `< 0` concave, 0 the chord. For a face of
    /// two halves (`second_half` present), the first half's over its half-chord.
    pub sagitta: f64,
    /// The second half's height over its half-chord, where the face is two halves meeting on
    /// the chord's middle ([`crate::surface::procedural_blend::bead::BeadFace::Halves`]`([sagitta,
    /// second_half])`); absent (and not written) for one arc, so such a record reads and writes
    /// as it did before the halves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_half: Option<f64>,
    /// Which half of a face of two halves this face is (each half is a face of its own, the
    /// ridge between them an edge): 0 from foot 1 (S1's toe) to the chord's middle, 1 from the
    /// middle to foot 2. Present exactly where `second_half` is; absent for one arc's face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub half: Option<u8>,
    /// The weld's spans along the leader, as its parameters, ascending and not overlapping
    /// ([`crate::surface::procedural_blend::bead::BeadSpan::along`] joins two that touch); the face's
    /// piece lies in one of them.
    pub spans: Vec<[f64; 2]>,
    /// The end shape at each span's start and end.
    pub ends: [BeadEndRecord; 2],
    /// The face's leg law, where its piece is a shaped end's zone; absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<FootRampRecord>,
    /// The fit tolerance the net was made to (checked at samples, not proved).
    pub tol: f64,
    /// The motions, in order.
    pub motions: Vec<MotionRecord>,
    /// The net: a B-spline surface, or the NURBS form of the plane that carries the face
    /// (`net_kind`).
    pub net: NurbsSurfaceRecord,
    /// The net's kind, a label beside its form: [`SupportKindRecord::Free`], a B-spline
    /// surface, or [`SupportKindRecord::Plane`], the plane a copy of a flat bead's face is
    /// (the definition's net is proved to lie in it). Absent (and not written) for a
    /// B-spline net, so such a record reads and writes as it did before the kind.
    #[serde(default, skip_serializing_if = "SupportKindRecord::is_free")]
    pub net_kind: SupportKindRecord,
}

impl FootBlendRecord {
    /// The structural check: the supports NURBS forms (a foot blend runs on faces), the leader
    /// and the net as their own checks, the net's kind free or a plane, the sides `+1` or `-1`, the legs and the tolerance
    /// finite and positive, the sagitta (and a second half's) finite, a half named (0 or 1)
    /// exactly where there is a second half, the piece and the spans finite, each `a < b`,
    /// the spans ascending and not overlapping (they may touch) and the piece inside one of
    /// them, a leg law's ends the piece's (its tip one of them) and its shape tapered or
    /// rounded, and the motions' numbers finite. The rebuild checks what the numbers mean (the piece on the leader, the feet, the
    /// net against its rebuild).
    ///
    /// # Errors
    ///
    /// The first [`RecordError`] met.
    pub fn validate(&self) -> Result<(), RecordError> {
        for support in &self.supports {
            match support {
                SupportRecord::Nurbs {
                    form,
                    revolution,
                    plane,
                    ..
                } => validate_support_form(form, revolution.as_ref(), plane.as_ref(), "supports")?,
                SupportRecord::Blend(_) => {
                    return Err(refuse("supports", "a foot blend's supports are faces"))
                }
            }
        }
        self.leader.validate("leader")?;
        self.net.validate("net")?;
        if !matches!(
            self.net_kind,
            SupportKindRecord::Free | SupportKindRecord::Plane
        ) {
            return Err(refuse(
                "net_kind",
                "a foot blend's net is a B-spline surface or a plane",
            ));
        }
        if !self.sides.iter().all(|s| *s == 1.0 || *s == -1.0) {
            return Err(refuse("sides", "a side is +1 or -1"));
        }
        if !self.legs.iter().all(|z| z.is_finite() && *z > 0.0) {
            return Err(refuse("legs", "a leg is finite and positive"));
        }
        if !(self.tol.is_finite() && self.tol > 0.0) {
            return Err(refuse("tol", "the tolerance is finite and positive"));
        }
        if !self.sagitta.is_finite() {
            return Err(refuse("sagitta", "the sagitta is finite"));
        }
        if self.second_half.is_some_and(|s| !s.is_finite()) {
            return Err(refuse("second_half", "the second half's sagitta is finite"));
        }
        if self.half.is_some() != self.second_half.is_some() {
            return Err(refuse(
                "half",
                "a face of two halves names its half, and only such a face does",
            ));
        }
        if self.half.is_some_and(|h| h > 1) {
            return Err(refuse("half", "a half is 0 or 1"));
        }
        let piece = |[a, b]: [f64; 2]| a.is_finite() && b.is_finite() && a < b;
        if !piece(self.interval) {
            return Err(refuse("interval", "a piece is finite with a < b"));
        }
        if !self.spans.iter().all(|s| piece(*s))
            || !self
                .spans
                .windows(2)
                .all(|w| matches!(w, [[_, end], [start, _]] if end <= start))
        {
            return Err(refuse(
                "spans",
                "spans are finite, a < b, ascending and not overlapping (they may touch)",
            ));
        }
        let [a, b] = self.interval;
        if !self.spans.iter().any(|[s, t]| *s <= a && b <= *t) {
            return Err(refuse("interval", "the piece lies in one of the spans"));
        }
        if let Some(r) = self.ramp {
            let ends = [r.full.min(r.tip), r.full.max(r.tip)];
            if ends != [a, b] || r.end == BeadEndRecord::Square {
                return Err(refuse(
                    "ramp",
                    "a leg law runs over its face's piece, tapered or rounded",
                ));
            }
        }
        let motions_finite = self.motions.iter().all(|m| {
            points_finite(&[m.origin, m.x_axis, m.y_axis]) && m.scale.is_none_or(|s| all_finite(&s))
        });
        if !motions_finite {
            return Err(refuse("motions", "a motion's numbers are finite"));
        }
        Ok(())
    }
}
