// Written for solidcorex. Apache-2.0.
//! A blend by its definition, as plain data: what a face's blend surface holds. Spelled as
//! solidcore saves it: the enums are serde's external tags (`{"procedural": ...}`, bare text for
//! a variant with no payload), the structs are objects. Numbers stay as stored; what they mean
//! (degrees, counts, knots) is checked when the definition is rebuilt (`IS2`).
//!
//! One departure from the pin's reader, which ignores an unknown field in these records: this
//! one refuses it, as it does everywhere (research 86, `IS1b` as built).

use super::error::Step;
use super::read::{
    External, Fields, R, boolean, external, fixed, float, floats, list, nest, text, u32_of,
    unknown_variant, within,
};
use crate::Value;

/// A face's blend definition.
#[derive(Debug, Clone, PartialEq)]
pub enum BlendDefinition {
    /// A procedural blend: its net within the definition's bound of S.
    Procedural(Box<BlendDefinitionRecord>),
    /// A round of an exact class: its net is S.
    ExactRound(Box<ExactRoundDefinition>),
    /// An offset of a surface: its net within the definition's bound of `S + d n` (schema 5).
    Offset(Box<OffsetDefinitionRecord>),
    /// An offset of a procedural blend by its definition, `S + d n_S` (schema 5): its net
    /// within a bound the writer's kernel computed of the blend's net moved by `d`.
    BlendOffset(Box<BlendOffsetRecord>),
}

/// A NURBS curve of a definition, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsCurveRecord {
    /// The image dimension: 2 or 3.
    pub dim: u32,
    /// Whether the control points carry a z.
    pub points_3d: bool,
    /// The degree.
    pub degree: u32,
    /// The full knot vector.
    pub knots: Vec<f64>,
    /// The control points as stored: weighted when rational.
    pub points: Vec<[f64; 3]>,
    /// The weights, one per point, when rational.
    pub weights: Option<Vec<f64>>,
}

/// A NURBS surface of a definition, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct NurbsSurfaceRecord {
    /// The degree in u.
    pub u_degree: u32,
    /// The degree in v.
    pub v_degree: u32,
    /// The control points along u.
    pub u_count: u32,
    /// The control points along v.
    pub v_count: u32,
    /// The full u knot vector.
    pub u_knots: Vec<f64>,
    /// The full v knot vector.
    pub v_knots: Vec<f64>,
    /// The control points u-major, as stored: weighted when rational.
    pub points: Vec<[f64; 3]>,
    /// The weights, one per point, when rational.
    pub weights: Option<Vec<f64>>,
}

/// A cone or cylinder the NURBS form was built from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevolutionRecord {
    /// A point of the axis.
    pub origin: [f64; 3],
    /// The placement's x axis.
    pub x_axis: [f64; 3],
    /// The placement's y axis.
    pub y_axis: [f64; 3],
    /// The radius at the origin.
    pub radius: f64,
    /// The semi-angle, degrees; 0 is a cylinder.
    pub semi_angle_deg: f64,
}

/// A plane a support's NURBS form was built from: its placement and the parameter scales along
/// its axes. A label beside the form, which stays the support's geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaneSupportRecord {
    /// The point at `(u, v) = (0, 0)`.
    pub origin: [f64; 3],
    /// The placement's x axis.
    pub x_axis: [f64; 3],
    /// The placement's y axis.
    pub y_axis: [f64; 3],
    /// The parameter scales `[su, sv]` along the axes.
    pub uv_scale: [f64; 2],
}

/// The analytic kind of a support, a label beside its NURBS form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportKindRecord {
    /// A B-spline surface.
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

/// A surface the ball rolls on.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum SupportRecord {
    /// A surface by its NURBS form and its analytic kind.
    Nurbs {
        /// The analytic kind.
        kind: SupportKindRecord,
        /// The NURBS form.
        form: NurbsSurfaceRecord,
        /// The cone or cylinder the form was built from, if it was.
        revolution: Option<RevolutionRecord>,
        /// The plane the form was built from, if it was (pin #24772).
        plane: Option<PlaneSupportRecord>,
    },
    /// A procedural blend, definition and net.
    Blend(Box<ProceduralBlendRecord>),
}

/// The ball's radius.
#[derive(Debug, Clone, PartialEq)]
pub enum RadiusRecord {
    /// Constant offsets from the two supports.
    Constant {
        /// The offsets from S1 and S2.
        offsets: [f64; 2],
    },
    /// The x of a curve over the leader's parameter.
    Law(NurbsCurveRecord),
    /// No ball: a chamfer whose setbacks hold at every station.
    Edge,
    /// The ball's offsets set by the chamfer's setbacks at each pair of feet: equal ones, or
    /// since pin #34313 two that differ.
    EqualSetback,
}

/// How a chamfer's size was asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChamferSizeRecord {
    /// The setbacks along supports 1 and 2.
    Distances([f64; 2]),
    /// The setback along support 1 and the chamfer's angle to it.
    DistanceAngle {
        /// The setback.
        distance: f64,
        /// The angle, radians.
        angle: f64,
    },
    /// The chord between the rails.
    Chord(f64),
}

/// How a chamfer's sizes hold along its edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChamferKindRecord {
    /// Converted to the offsets of a ball's centre at the wedge angle; what a record without a
    /// kind has.
    #[default]
    Offsets,
    /// Setbacks held at every station.
    Setbacks,
}

/// A chamfer's sizes and wedge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChamferRecord {
    /// The sizes as asked.
    pub size: ChamferSizeRecord,
    /// The angle between the supports the sizes were converted at.
    pub wedge: f64,
    /// How the sizes hold; [`ChamferKindRecord::Offsets`] when the file does not say (every
    /// record written before the kind).
    pub kind: ChamferKindRecord,
}

/// The affine map from the net's (u, v) to the definition's (s, t).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParameterMapRecord {
    /// The offsets.
    pub a: [f64; 2],
    /// The scales.
    pub b: [f64; 2],
    /// Whether (p, q) is (v, u).
    pub swapped: bool,
}

/// The definition of a certified offset sheet: `S + d n`, `n` the base's normal
/// `S_u x S_v / |S_u x S_v|`.
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetDefinitionRecord {
    /// The base S.
    pub base: NurbsSurfaceRecord,
    /// The signed distance d along the base's normal.
    pub distance: f64,
    /// The certified bound of the net from the definition at the same parameters.
    pub bound: f64,
    /// The map from the net's parameters to the base's.
    pub map: ParameterMapRecord,
}

/// An offset of a procedural blend by its definition: `S + d n_S` of the blend's definition
/// S, the blend kept whole (its definition and its net B), and the bound the face's net is
/// within of `B + d n_B` as its writer held it. The face's form is that net.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendOffsetRecord {
    /// The blend whose definition is offset.
    pub blend: ProceduralBlendRecord,
    /// The signed distance d along S's normal.
    pub distance: f64,
    /// The net's bound from `B + d n_B`.
    pub net_bound: f64,
}

/// The definition S of a rolling-ball blend.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendDefinitionRecord {
    /// The supports S1, S2.
    pub supports: [SupportRecord; 2],
    /// The ball's side of each support, +1 or -1.
    pub sides: [f64; 2],
    /// The radius.
    pub radius: RadiusRecord,
    /// The section's order.
    pub order: u32,
    /// The thumbweight.
    pub thumbweight: f64,
    /// The leader the stations are solved in.
    pub leader: NurbsCurveRecord,
    /// The seeds: each foot's (u, v) on its support.
    pub seeds: [NurbsCurveRecord; 2],
    /// The certified bound.
    pub bound: f64,
    /// The map from the net's parameters to the definition's.
    pub map: ParameterMapRecord,
    /// A chamfer's sizes, if the definition is one.
    pub chamfer: Option<ChamferRecord>,
}

/// A procedural blend: its definition and its net.
#[derive(Debug, Clone, PartialEq)]
pub struct ProceduralBlendRecord {
    /// The definition S.
    pub definition: BlendDefinitionRecord,
    /// The net B.
    pub net: NurbsSurfaceRecord,
}

/// The exact class of a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactClassRecord {
    /// A straight spine.
    Line,
    /// A circle about a common axis.
    Circle,
    /// One point.
    Point,
    /// A chamfer between planes.
    Chord,
    /// A conic spine.
    Conic,
    /// One of a pair of conics.
    ConicPair,
    /// A nodal quartic spine.
    NodalQuartic,
}

/// The analytic kind of an exact net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// A surface of revolution.
    Revolution,
    /// A ball patch.
    BallPatch,
    /// A B-spline surface.
    BSpline,
}

/// What an exact round's class is read with beside its supports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassInputsRecord {
    /// The (u, v) each support's quadric is read at.
    pub uv: [[f64; 2]; 2],
    /// The signed offset of the ball's centre from each support.
    pub offsets: [f64; 2],
    /// The ball's centre.
    pub centre: [f64; 3],
    /// The tolerance placements are decided within.
    pub tol: f64,
    /// Whether a collapsed offset crossed by the other is the ball's piece.
    pub ball_on_collapsed: bool,
    /// Whether the radii can change along the edge.
    pub radii_can_change: bool,
}

/// How an exact round's net runs along its leader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeaderMapRecord {
    /// The offset.
    pub a: f64,
    /// The scale.
    pub b: f64,
    /// Whether the leader runs along the net's v.
    pub along_v: bool,
}

/// A round of an exact class by its definition.
#[derive(Debug, Clone, PartialEq)]
pub struct ExactRoundDefinition {
    /// The class.
    pub class: ExactClassRecord,
    /// The supports S1, S2.
    pub supports: [SupportRecord; 2],
    /// The ball's radius.
    pub radius: f64,
    /// The section's order.
    pub order: u32,
    /// The leader, where the class makes one.
    pub leader: Option<NurbsCurveRecord>,
    /// What the class is read with.
    pub inputs: ClassInputsRecord,
    /// A chamfer's sizes.
    pub chamfer: Option<ChamferRecord>,
    /// How the net's parameter runs along the leader.
    pub leader_map: LeaderMapRecord,
    /// The net's analytic kind.
    pub net_kind: ExactNetKindRecord,
}

/// A unit enum spelled as bare text: `names` pairs each spelling with its variant.
fn unit<T: Copy>(v: &Value, names: &[(&str, T)]) -> R<T> {
    let s = text(v)?;
    names
        .iter()
        .find(|(n, _)| *n == s)
        .map_or_else(|| unknown_variant(s), |(_, t)| Ok(*t))
}

impl BlendDefinition {
    /// The definition a blend surface holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`](super::RecordError) with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        Self::read(v, 0)
    }

    pub(super) fn read(v: &Value, depth: usize) -> R<Self> {
        nest(depth)?;
        match external(v)? {
            External::Entry("procedural", x) => super::read::at(
                Step::Field("procedural"),
                BlendDefinitionRecord::read(x, depth + 1).map(|d| Self::Procedural(Box::new(d))),
            ),
            External::Entry("exact_round", x) => super::read::at(
                Step::Field("exact_round"),
                ExactRoundDefinition::read(x, depth + 1).map(|d| Self::ExactRound(Box::new(d))),
            ),
            External::Entry("offset", x) => super::read::at(
                Step::Field("offset"),
                OffsetDefinitionRecord::read(x).map(|d| Self::Offset(Box::new(d))),
            ),
            External::Entry("blend_offset", x) => super::read::at(
                Step::Field("blend_offset"),
                BlendOffsetRecord::read(x, depth + 1).map(|d| Self::BlendOffset(Box::new(d))),
            ),
            External::Entry(other, _) | External::Unit(other) => unknown_variant(other),
        }
    }
}

impl NurbsCurveRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &["degree", "dim", "knots", "points", "points_3d", "weights"],
        )?;
        Ok(Self {
            dim: f.req("dim", u32_of)?,
            points_3d: f.req("points_3d", boolean)?,
            degree: f.req("degree", u32_of)?,
            knots: f.req("knots", |v| list(v, float))?,
            points: f.req("points", |v| list(v, floats))?,
            weights: f.opt("weights", |v| list(v, float))?,
        })
    }
}

impl NurbsSurfaceRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "points", "u_count", "u_degree", "u_knots", "v_count", "v_degree", "v_knots",
                "weights",
            ],
        )?;
        Ok(Self {
            u_degree: f.req("u_degree", u32_of)?,
            v_degree: f.req("v_degree", u32_of)?,
            u_count: f.req("u_count", u32_of)?,
            v_count: f.req("v_count", u32_of)?,
            u_knots: f.req("u_knots", |v| list(v, float))?,
            v_knots: f.req("v_knots", |v| list(v, float))?,
            points: f.req("points", |v| list(v, floats))?,
            weights: f.opt("weights", |v| list(v, float))?,
        })
    }
}

impl RevolutionRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &["origin", "radius", "semi_angle_deg", "x_axis", "y_axis"],
        )?;
        Ok(Self {
            origin: f.req("origin", floats)?,
            x_axis: f.req("x_axis", floats)?,
            y_axis: f.req("y_axis", floats)?,
            radius: f.req("radius", float)?,
            semi_angle_deg: f.req("semi_angle_deg", float)?,
        })
    }
}

impl SupportKindRecord {
    fn read(v: &Value) -> R<Self> {
        unit(
            v,
            &[
                ("Free", Self::Free),
                ("Plane", Self::Plane),
                ("Cylinder", Self::Cylinder),
                ("Cone", Self::Cone),
                ("Sphere", Self::Sphere),
                ("Torus", Self::Torus),
            ],
        )
    }
}

impl SupportRecord {
    fn read(v: &Value, depth: usize) -> R<Self> {
        nest(depth)?;
        match external(v)? {
            External::Entry("Nurbs", x) => within(Step::Field("Nurbs"), || {
                let f = Fields::new(x, &["form", "kind", "plane", "revolution"])?;
                Ok(Self::Nurbs {
                    kind: f.req("kind", SupportKindRecord::read)?,
                    form: f.req("form", NurbsSurfaceRecord::read)?,
                    revolution: f.opt("revolution", RevolutionRecord::read)?,
                    plane: f.opt("plane", PlaneSupportRecord::read)?,
                })
            }),
            External::Entry("Blend", x) => super::read::at(
                Step::Field("Blend"),
                ProceduralBlendRecord::read(x, depth + 1).map(|b| Self::Blend(Box::new(b))),
            ),
            External::Entry(other, _) | External::Unit(other) => unknown_variant(other),
        }
    }
}

impl RadiusRecord {
    fn read(v: &Value) -> R<Self> {
        match external(v)? {
            External::Unit("Edge") => Ok(Self::Edge),
            External::Unit("EqualSetback") => Ok(Self::EqualSetback),
            External::Entry("Constant", x) => within(Step::Field("Constant"), || {
                let f = Fields::new(x, &["offsets"])?;
                Ok(Self::Constant {
                    offsets: f.req("offsets", floats)?,
                })
            }),
            External::Entry("Law", x) => {
                super::read::at(Step::Field("Law"), NurbsCurveRecord::read(x).map(Self::Law))
            }
            External::Entry(other, _) | External::Unit(other) => unknown_variant(other),
        }
    }
}

impl ChamferSizeRecord {
    fn read(v: &Value) -> R<Self> {
        match external(v)? {
            External::Entry("Distances", x) => {
                super::read::at(Step::Field("Distances"), floats(x).map(Self::Distances))
            }
            External::Entry("DistanceAngle", x) => within(Step::Field("DistanceAngle"), || {
                let f = Fields::new(x, &["angle", "distance"])?;
                Ok(Self::DistanceAngle {
                    distance: f.req("distance", float)?,
                    angle: f.req("angle", float)?,
                })
            }),
            External::Entry("Chord", x) => {
                super::read::at(Step::Field("Chord"), float(x).map(Self::Chord))
            }
            External::Entry(other, _) | External::Unit(other) => unknown_variant(other),
        }
    }
}

impl ChamferRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["kind", "size", "wedge"])?;
        Ok(Self {
            size: f.req("size", ChamferSizeRecord::read)?,
            wedge: f.req("wedge", float)?,
            kind: f
                .opt("kind", |v| {
                    unit(
                        v,
                        &[
                            ("Offsets", ChamferKindRecord::Offsets),
                            ("Setbacks", ChamferKindRecord::Setbacks),
                        ],
                    )
                })?
                .unwrap_or_default(),
        })
    }
}

impl ParameterMapRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["a", "b", "swapped"])?;
        Ok(Self {
            a: f.req("a", floats)?,
            b: f.req("b", floats)?,
            swapped: f.req("swapped", boolean)?,
        })
    }
}

fn supports(v: &Value, depth: usize) -> R<[SupportRecord; 2]> {
    fixed(v, |s| SupportRecord::read(s, depth))
}

impl BlendDefinitionRecord {
    fn read(v: &Value, depth: usize) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "bound",
                "chamfer",
                "leader",
                "map",
                "order",
                "radius",
                "seeds",
                "sides",
                "supports",
                "thumbweight",
            ],
        )?;
        Ok(Self {
            supports: f.req("supports", |v| supports(v, depth))?,
            sides: f.req("sides", floats)?,
            radius: f.req("radius", RadiusRecord::read)?,
            order: f.req("order", u32_of)?,
            thumbweight: f.req("thumbweight", float)?,
            leader: f.req("leader", NurbsCurveRecord::read)?,
            seeds: f.req("seeds", |v| fixed(v, NurbsCurveRecord::read))?,
            bound: f.req("bound", float)?,
            map: f.req("map", ParameterMapRecord::read)?,
            chamfer: f.opt("chamfer", ChamferRecord::read)?,
        })
    }
}

impl OffsetDefinitionRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["base", "bound", "distance", "map"])?;
        Ok(Self {
            base: f.req("base", NurbsSurfaceRecord::read)?,
            distance: f.req("distance", float)?,
            bound: f.req("bound", float)?,
            map: f.req("map", ParameterMapRecord::read)?,
        })
    }
}

impl BlendOffsetRecord {
    fn read(v: &Value, depth: usize) -> R<Self> {
        let f = Fields::new(v, &["blend", "distance", "net_bound"])?;
        Ok(Self {
            blend: f.req("blend", |v| ProceduralBlendRecord::read(v, depth))?,
            distance: f.req("distance", float)?,
            net_bound: f.req("net_bound", float)?,
        })
    }
}

impl PlaneSupportRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["origin", "uv_scale", "x_axis", "y_axis"])?;
        Ok(Self {
            origin: f.req("origin", floats)?,
            x_axis: f.req("x_axis", floats)?,
            y_axis: f.req("y_axis", floats)?,
            uv_scale: f.req("uv_scale", floats)?,
        })
    }
}

impl ProceduralBlendRecord {
    fn read(v: &Value, depth: usize) -> R<Self> {
        let f = Fields::new(v, &["definition", "net"])?;
        Ok(Self {
            definition: f.req("definition", |v| BlendDefinitionRecord::read(v, depth))?,
            net: f.req("net", NurbsSurfaceRecord::read)?,
        })
    }
}

impl ExactClassRecord {
    fn read(v: &Value) -> R<Self> {
        unit(
            v,
            &[
                ("Line", Self::Line),
                ("Circle", Self::Circle),
                ("Point", Self::Point),
                ("Chord", Self::Chord),
                ("Conic", Self::Conic),
                ("ConicPair", Self::ConicPair),
                ("NodalQuartic", Self::NodalQuartic),
            ],
        )
    }
}

impl ExactNetKindRecord {
    fn read(v: &Value) -> R<Self> {
        unit(
            v,
            &[
                ("Plane", Self::Plane),
                ("Cylinder", Self::Cylinder),
                ("Cone", Self::Cone),
                ("Sphere", Self::Sphere),
                ("Torus", Self::Torus),
                ("Revolution", Self::Revolution),
                ("BallPatch", Self::BallPatch),
                ("BSpline", Self::BSpline),
            ],
        )
    }
}

impl ClassInputsRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "ball_on_collapsed",
                "centre",
                "offsets",
                "radii_can_change",
                "tol",
                "uv",
            ],
        )?;
        Ok(Self {
            uv: f.req("uv", |v| fixed(v, floats))?,
            offsets: f.req("offsets", floats)?,
            centre: f.req("centre", floats)?,
            tol: f.req("tol", float)?,
            ball_on_collapsed: f.req("ball_on_collapsed", boolean)?,
            radii_can_change: f.req("radii_can_change", boolean)?,
        })
    }
}

impl LeaderMapRecord {
    fn read(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["a", "along_v", "b"])?;
        Ok(Self {
            a: f.req("a", float)?,
            b: f.req("b", float)?,
            along_v: f.req("along_v", boolean)?,
        })
    }
}

impl ExactRoundDefinition {
    fn read(v: &Value, depth: usize) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "chamfer",
                "class",
                "inputs",
                "leader",
                "leader_map",
                "net_kind",
                "order",
                "radius",
                "supports",
            ],
        )?;
        Ok(Self {
            class: f.req("class", ExactClassRecord::read)?,
            supports: f.req("supports", |v| supports(v, depth))?,
            radius: f.req("radius", float)?,
            order: f.req("order", u32_of)?,
            leader: f.opt("leader", NurbsCurveRecord::read)?,
            inputs: f.req("inputs", ClassInputsRecord::read)?,
            chamfer: f.opt("chamfer", ChamferRecord::read)?,
            leader_map: f.req("leader_map", LeaderMapRecord::read)?,
            net_kind: f.req("net_kind", ExactNetKindRecord::read)?,
        })
    }
}
