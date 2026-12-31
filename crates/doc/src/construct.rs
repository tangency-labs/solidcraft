//! Construction geometry from the model: references to vertices, edges, faces, planes, axes,
//! points and sketch entities, resolved on each evaluation, and the axes, points and planes
//! built from them (the CONSTRUCT panel).
//!
//! Face and edge references carry the persistent name of what was picked (see `naming`), and a
//! vertex the names of the edges that meet there, so they follow the model when earlier features
//! change; the picked point is the fallback.

use cad_geom::chain::AtBranch;
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _};
use std::collections::BTreeMap;

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::datum::DatumRefusal;
use solidcraft_kernel::{self as kernel, FaceSurface};

use crate::eval::{ModelBody, ModelState};
use crate::expr::{Kind, Value};
use crate::{DocError, Document, FeatureKind, PlaneRef, Result};

/// What stands in for a picked corner that is gone, in a design from before such a corner asked to be
/// picked again (#42922). A corner picked since has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoneCorner {
    /// The corner nearest the pick, as 0.75.0 took it. `format/pending/corners-gone-stay.rs` marks
    /// every corner of an older design so, whether it is gone or not.
    Nearest,
    /// The corner at the pick, which is where [`GoneCorner::Nearest`] had it when the design was first
    /// edited ([`GoneCorners::settle`]).
    Here,
}

/// Something picked to build construction geometry from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GeoRef {
    /// A fixed point.
    Point { p: Vec3 },
    /// An origin datum of an exact placement (its O point, an axis or a plane), found again on
    /// each evaluation, so it follows the component the way a named reference does.
    Datum { datum: DatumRef },
    /// The design origin.
    Origin,
    /// A body vertex: where the edges named `edges` meet (the end they share), else the one
    /// nearest `at` when it has no names. `gone`: what stands in for it once that corner is gone, in
    /// a design saved before one that is gone asked to be picked again.
    Vertex {
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edges: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gone: Option<GoneCorner>,
    },
    /// A body edge: the one named `name`, else the one nearest `at`.
    Edge {
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// An edge on one occurrence. The body name and pick point are in the definition's frame.
    PlacedEdge {
        body: crate::BodyName,
        path: Vec<u64>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        author_path: Vec<u64>,
        at: Vec3,
        name: String,
    },
    /// A body face: the one named `name`, else the one at `at`. `body` is the body the face was
    /// picked on, saved only where several bodies have a face of the name, as the halves of a
    /// split body do (#31340, #33219).
    Face {
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<crate::BodyName>,
    },
    /// A plane (origin, construction, offset…).
    Plane { plane: PlaneRef },
    /// World X, Y or Z axis.
    World { axis: String },
    /// A construction axis feature, by id (#28953).
    Axis { feature: crate::FeatureId },
    /// A construction point feature, by id (#28953).
    ConstructPoint { feature: crate::FeatureId },
    /// A sketch point (by sketch feature id and point id), or a drawn wire node as `wire:index`.
    SketchPoint { sketch: u64, point: String },
    /// A sketch curve (by sketch feature id and curve id).
    SketchCurve { sketch: u64, curve: String },
    /// The plane a sketch lies on (by sketch feature id), found again on each evaluation, so what
    /// is square to it follows the sketch onto another plane (#17274).
    SketchPlane { sketch: u64 },
    /// A snap point of an edge, face or sketch curve (#11228): its centre, its middle or a flat
    /// face's centre, found again on `of` as it is now. Where `of` has more than one (a
    /// cylinder's two end centres), `end` says which along the axis (0 the low end, 1 the
    /// high one, set when the reference is made), else the one nearest `at`, where it was picked.
    Snap {
        of: Box<GeoRef>,
        kind: SnapAt,
        at: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<usize>,
    },
}

/// Which snap point of an edge, face or sketch curve a [`GeoRef::Snap`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapAt {
    /// The centre of a circle or arc, a sphere or torus, or one end of a cylinder or cone.
    Centre,
    /// The middle of an edge or sketch curve, along its length.
    Middle,
    /// The middle of a flat face: the centroid of its area, holes left out (#11065).
    FaceCentre,
}

/// A direction projected into the support plane. A target point follows the chosen origin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentDirection {
    Along(GeoRef),
    Toward(GeoRef),
}

/// A sketch or construction plane's local frame relative to its live support.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaneAttachment {
    pub origin: Option<GeoRef>,
    pub direction: Option<AttachmentDirection>,
    pub align_y: bool,
    pub offset: Option<[crate::Expr; 3]>,
    pub rotation: Option<[crate::Expr; 3]>,
}

impl PlaneAttachment {
    pub fn refs(&self) -> impl Iterator<Item = &GeoRef> {
        self.origin.iter().chain(self.direction.iter().map(|d| match d {
            AttachmentDirection::Along(g) | AttachmentDirection::Toward(g) => g,
        }))
    }

    pub fn refs_mut(&mut self) -> impl Iterator<Item = &mut GeoRef> {
        self.origin.iter_mut().chain(self.direction.iter_mut().map(|d| match d {
            AttachmentDirection::Along(g) | AttachmentDirection::Toward(g) => g,
        }))
    }

    /// Bodies to keep visible while editing the sketch. Each pick matters independently,
    /// even when the other end is a fixed point or an origin datum.
    pub fn supporting_bodies<'a>(&'a self, st: &'a ModelState) -> Vec<&'a str> {
        let mut bodies = Vec::new();
        for mut g in self.refs() {
            while let GeoRef::Snap { of, .. } = g {
                g = of;
            }
            match g {
                GeoRef::Face { at, name, body } => {
                    if let Ok((b, ..)) = face_of(st, *at, name, body) {
                        bodies.push(b.definition_name());
                    }
                }
                GeoRef::Edge { at, name: Some(name) } => {
                    if let Some((b, _)) = named_edge(st, *at, name) {
                        bodies.push(b.definition_name());
                    }
                }
                GeoRef::PlacedEdge { body, .. } => bodies.push(body.as_ref()),
                GeoRef::Vertex { at, edges: Some(edges), .. } => {
                    bodies.extend(edges.iter().filter_map(|name| named_edge(st, *at, name).map(|(b, _)| b.definition_name())));
                }
                GeoRef::Axis { feature } | GeoRef::ConstructPoint { feature } => {
                    if let Some(c) = st.construct.iter().find(|c| c.feature == feature.0) {
                        bodies.extend(c.bodies.iter().map(String::as_str));
                    }
                }
                _ => {}
            }
        }
        bodies
    }

    pub(crate) fn align(&self, ctx: &Ctx, plane: &mut Plane) -> Result<()> {
        // A lost named vertex must not move the origin or alignment to an unrelated corner.
        let reference = |g: &GeoRef| match g {
            GeoRef::Vertex { edges: None, .. } => Err(bad("pick a vertex identifiable by its edges")),
            GeoRef::Vertex { at, edges: Some(names), .. } => named_vertex(ctx, *at, names).ok_or_else(|| bad("the attachment vertex is missing")),
            _ => point(ctx, g),
        };
        if let Some(origin) = &self.origin {
            plane.origin = plane.to_world(plane.to_local(reference(origin)?));
        }
        let dir = match &self.direction {
            Some(AttachmentDirection::Along(g)) => line(ctx, g)?.1,
            Some(AttachmentDirection::Toward(g)) => kernel::datum::line_through_points(plane.origin, reference(g)?)?.1,
            None => return Ok(()),
        };
        // frame_axes projects the supplied direction onto Y. Exchange the axes with a
        // quarter turn for X so both choices retain the support's normal.
        let [x, y] = cad_geom::affine::frame_axes(plane.normal().into(), dir.into())
            .ok_or_else(|| bad("the attachment direction has no projection on the support plane"))?;
        let (x, y) = (Vec3::from(x), Vec3::from(y));
        (plane.x, plane.y) = if self.align_y { (x, y) } else { (y, -x) };
        Ok(())
    }

    pub(crate) fn place(&self, vals: &BTreeMap<String, Value>, mut plane: Plane) -> Result<Plane> {
        if let Some([x, y, z]) = &self.offset {
            let length = |e: &str| crate::eval::val(vals, e, Kind::Length);
            plane.origin = plane.to_world(cad_values::Vec2::new(length(x)?, length(y)?));
            plane = plane.offset(length(z)?);
        }
        if ![plane.origin.x, plane.origin.y, plane.origin.z].iter().all(|c| c.is_finite() && c.abs() < 1e9) {
            return Err(bad("the attachment origin is out of range"));
        }
        if let Some([x, y, z]) = &self.rotation {
            let angle = |e: &str| Document::eval_in(vals, e, Kind::Angle);
            plane = kernel::datum::plane_at_angle(&plane, (plane.origin, plane.x), angle(x)?)?;
            plane = kernel::datum::plane_at_angle(&plane, (plane.origin, plane.y), angle(y)?)?;
            plane = plane.turned(angle(z)?);
        }
        Ok(plane)
    }
}

/// How a construction axis is defined.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AxisDef {
    /// The axis of a cylinder, cone or torus face (or a circular edge).
    ThroughFace { face: GeoRef },
    /// Perpendicular to a face, through a point (projected onto the face).
    NormalToFace { face: GeoRef, point: GeoRef },
    /// Where two planes meet.
    TwoPlanes { a: GeoRef, b: GeoRef },
    /// Through two points.
    TwoPoints { a: GeoRef, b: GeoRef },
    /// Along a straight edge (or sketch line).
    Edge { edge: GeoRef },
}

/// How a construction point is defined.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PointDef {
    /// At a vertex, sketch point or fixed point.
    At { point: GeoRef },
    /// Where two edges (lines) meet, or come closest.
    TwoEdges { a: GeoRef, b: GeoRef },
    /// Where three planes meet.
    ThreePlanes { a: GeoRef, b: GeoRef, c: GeoRef },
    /// The centre of a circular edge, a sphere or a torus.
    Center { of: GeoRef },
    /// Where an edge or curve crosses a plane. Where it crosses at two points, as a round edge
    /// does, `other_side` takes the second (`edge_plane_points` puts them in order, #33741).
    EdgeAndPlane {
        edge: GeoRef,
        plane: GeoRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        other_side: bool,
    },
    /// At a fraction `t` (0…1) of the way along an edge or sketch curve. With `chain`, an edge
    /// brings the edges that continue it tangentially and `t` runs along all of them (#26900).
    AlongPath {
        path: GeoRef,
        t: crate::Expr,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        chain: bool,
    },
    /// At the average (the centroid) of two or more points (vertices, sketch points or points),
    /// whatever their order.
    Average { points: Vec<GeoRef> },
}

/// Resolved construction geometry, kept in the model state by feature.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ConstructGeom {
    Plane(Plane),
    Axis { origin: Vec3, dir: Vec3 },
    Point(Vec3),
}

impl ConstructGeom {
    /// The geometry moved by `m` (where its component is placed).
    pub fn placed(&self, m: &crate::Mat) -> ConstructGeom {
        let (point, vector) = (|p: Vec3| crate::apply_point(m, p), |v: Vec3| crate::apply_vector(m, v));
        match self {
            ConstructGeom::Plane(p) => Plane::new(point(p.origin), vector(p.x), vector(p.y)).map_or_else(|| self.clone(), ConstructGeom::Plane),
            ConstructGeom::Axis { origin, dir } => ConstructGeom::Axis { origin: point(*origin), dir: vector(*dir) },
            ConstructGeom::Point(p) => ConstructGeom::Point(point(*p)),
        }
    }
}

/// One of the seven named items of a placement's Origin folder: the O point, the X, Y and Z
/// axes, and the XY, XZ and YZ planes. Case-insensitive to parse; the `Plane::named` aliases
/// (TOP/FRONT/RIGHT) stay root-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatumItem {
    O,
    X,
    Y,
    Z,
    XY,
    XZ,
    YZ,
}

impl DatumItem {
    /// The item's name as a key spells it.
    pub fn name(self) -> &'static str {
        match self {
            DatumItem::O => "O",
            DatumItem::X => "X",
            DatumItem::Y => "Y",
            DatumItem::Z => "Z",
            DatumItem::XY => "XY",
            DatumItem::XZ => "XZ",
            DatumItem::YZ => "YZ",
        }
    }

    /// Case-insensitive; the Plane::named aliases (TOP/FRONT/RIGHT) stay root-only.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "O" => DatumItem::O,
            "X" => DatumItem::X,
            "Y" => DatumItem::Y,
            "Z" => DatumItem::Z,
            "XY" => DatumItem::XY,
            "XZ" => DatumItem::XZ,
            "YZ" => DatumItem::YZ,
            _ => return None,
        })
    }

    /// The item in its component's own frame: O the point, X/Y/Z the axes, XY/XZ/YZ the planes.
    pub fn geom(self) -> ConstructGeom {
        match self {
            DatumItem::O => ConstructGeom::Point(Vec3::ZERO),
            DatumItem::X => ConstructGeom::Axis { origin: Vec3::ZERO, dir: Vec3::X },
            DatumItem::Y => ConstructGeom::Axis { origin: Vec3::ZERO, dir: Vec3::Y },
            DatumItem::Z => ConstructGeom::Axis { origin: Vec3::ZERO, dir: Vec3::Z },
            DatumItem::XY => ConstructGeom::Plane(Plane::XY),
            DatumItem::XZ => ConstructGeom::Plane(Plane::XZ),
            DatumItem::YZ => ConstructGeom::Plane(Plane::YZ),
        }
    }
}

/// An origin datum of an exact placement. The empty path is never a `DatumRef`: the root keeps
/// `PlaneRef::Origin` and `GeoRef::Origin` as they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatumRef {
    /// The occurrence ids of the placement, root first.
    pub path: Vec<u64>,
    pub item: DatumItem,
}

impl DatumRef {
    /// The datum's Browser key: `o:2/3/origin/XY`.
    pub fn key(&self) -> String {
        format!("o:{}/origin/{}", self.path.iter().map(|id| id.to_string()).collect::<Vec<_>>().join("/"), self.item.name())
    }

    /// Strict: canonical non-zero decimal ids, depth at most 64, length at most 2048. Rejects
    /// `c0/origin`, `o:01/origin/X` and `o:0/origin/X`.
    pub fn parse_key(key: &str) -> Option<Self> {
        if key.len() > 2048 {
            return None;
        }
        let rest = key.strip_prefix("o:")?;
        let (ids, item) = rest.rsplit_once("/origin/")?;
        if ids.is_empty() || ids.split('/').count() > 64 {
            return None;
        }
        let path = ids.split('/').map(|id| id.parse::<u64>().ok().filter(|n| *n != 0 && n.to_string() == id)).collect::<Option<Vec<_>>>()?;
        Some(DatumRef { path, item: DatumItem::parse(item)? })
    }
}

impl Serialize for DatumRef {
    /// Saved as its Browser key: `o:2/3/origin/XY`.
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.key())
    }
}

impl<'de> Deserialize<'de> for DatumRef {
    /// Reads a saved reference back from its Browser key: anything that is not a bounded
    /// datum key is a deserialize error, so an older release never mis-reads a newer design.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let key = String::deserialize(d)?;
        DatumRef::parse_key(&key).ok_or_else(|| serde::de::Error::custom(format!("not a datum key: `{key}`")))
    }
}

/// An origin datum of an exact placement, resolved at evaluation time: the item in its own
/// component's frame, placed by the placement's world frame. It follows the component on every
/// evaluation, the way `PlaneRef::Face` re-finds its face.
pub fn resolve_datum(doc: &Document, d: &DatumRef) -> Result<ConstructGeom> {
    Ok(d.item.geom().placed(&doc.placement_frame(&d.path)?))
}

/// [`resolve_datum`] as the component `component` sees it: placed by the placements, then
/// mapped back through that component's frame, since a feature evaluated in its own frame
/// places what it reads into the world again through that frame (the world pass). The root
/// (0) reads the world as it is.
pub fn resolve_datum_in(doc: &Document, d: &DatumRef, component: u64) -> Result<ConstructGeom> {
    if component == 0 {
        return resolve_datum(doc, d);
    }
    let inverse =
        crate::mat_inverse(&doc.component_transform(component)).ok_or_else(|| DocError::Invalid("the component's placement is singular".into()))?;
    Ok(resolve_datum(doc, d)?.placed(&inverse))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Construct {
    pub feature: u64,
    pub name: String,
    pub geom: ConstructGeom,
    /// The bodies it was built from, when every pick it reads lies on a body
    /// ([`source_bodies`]): a later Move of all of them carries it along (#10127). Empty when
    /// it also reads something fixed (a point, a plane, a sketch), which keeps it in place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<String>,
}

/// Everything a reference needs to be resolved.
pub(crate) struct Ctx<'a> {
    pub doc: &'a Document,
    pub vals: &'a BTreeMap<String, Value>,
    pub st: &'a ModelState,
    /// How deep the plane resolution that led here already is. A plane built from model
    /// geometry resolves its sides through the document again, so the count has to continue
    /// across that hop; restarting it lets a plane that refers to itself recurse forever.
    pub depth: usize,
    /// The component the reading feature lives in: a datum it reads is found through the
    /// placements and mapped back into this frame ([`resolve_datum_in`]). The root (0) is
    /// the world.
    pub component: u64,
    /// The corners looked up with it so far.
    pub found: FoundCorners,
}

/// Where the corners asked for stand. Finding one compares the names of its edges with those of every
/// body, and a feature asks for the same corner several times: for its place, its warnings and its
/// source bodies.
#[derive(Default)]
pub(crate) struct FoundCorners(std::cell::RefCell<Vec<FoundCorner>>);

/// A corner of [`FoundCorners`]: the pick and the names of its edges, and what answers them.
struct FoundCorner {
    at: Vec3,
    names: Vec<String>,
    corner: Corner,
}

#[derive(Clone, Copy)]
struct Corner {
    /// [`named_vertex`].
    named: Option<Vec3>,
    /// The same as 0.75.0 took it ([`GoneCorner::Nearest`]).
    before: Option<Vec3>,
}

fn bad(m: impl Into<String>) -> DocError {
    DocError::Invalid(m.into())
}

/// The construct a datum refusal is worded for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Asked {
    AxisEdge,
    ModelLine,
    FaceAxis,
    NormalToFace,
    TwoPlanes,
    TwoPoints,
    TwoEdges,
    ThreePlanes,
    EdgeAndPlane,
    CentreEdge,
    CentreSketch,
    CentreFace,
    AlongPath { t: f64 },
    PlaneTwoEdges,
    AxisPoint,
    ThreePoints,
    Tangent,
    Perpendicular,
    LieAlong,
}

/// What `asked` says for `r`, where it has its own words; `None` reads as ops says it.
fn words(asked: Asked, r: &DatumRefusal) -> Option<String> {
    let text = match (asked, r) {
        (Asked::AxisEdge, DatumRefusal::NotStraight { .. }) => "the edge is not straight",
        (Asked::ModelLine, DatumRefusal::NotStraight { .. } | DatumRefusal::NotCircular { .. }) => "the edge is neither straight nor circular",
        (Asked::FaceAxis, DatumRefusal::NoAxis { .. }) => "the face is not a cylinder, cone or torus",
        (Asked::NormalToFace, DatumRefusal::PointOnAxis) => "the point is on the face's axis",
        (Asked::TwoPlanes, DatumRefusal::ParallelPlanes) => "the planes are parallel",
        (Asked::TwoPoints, DatumRefusal::CoincidentPoints) => "the two points coincide",
        (Asked::TwoEdges, DatumRefusal::ParallelLines) => "the edges are parallel",
        (Asked::ThreePlanes, DatumRefusal::ParallelPlanes) => "two of the planes are parallel",
        (Asked::ThreePlanes, DatumRefusal::ParallelLines) => "the planes don't meet in a point",
        (Asked::EdgeAndPlane, DatumRefusal::LineParallelToPlane) => "the edge is parallel to the plane",
        (Asked::CentreEdge, DatumRefusal::NotCircular { .. }) => "the edge is not circular",
        (Asked::CentreSketch, DatumRefusal::NotCircular { .. }) => "is not a circle or arc",
        (Asked::CentreFace, DatumRefusal::NoCentre { .. }) => "the face is not a sphere or torus",
        (Asked::AlongPath { t }, DatumRefusal::PastEnd { .. }) => {
            return Some(format!("t is {t}: a point along a path is 0 (its start) to 1 (its end) of the way along it"));
        }
        (Asked::PlaneTwoEdges, DatumRefusal::NotCoplanar) => "the edges are not in one plane",
        (Asked::PlaneTwoEdges, DatumRefusal::CollinearPoints) => "the edges are on one line",
        (Asked::AxisPoint, DatumRefusal::PointOnAxis) => {
            "the point is on the axis: pick a point off the axis to define a unique plane. For a plane square to the axis through this point, use Plane Through Point, Square To Line"
        }
        (Asked::ThreePoints, DatumRefusal::CollinearPoints | DatumRefusal::CoincidentPoints) => "the three points are on one line",
        (Asked::Tangent, DatumRefusal::ReferenceAlongAxis) => {
            "the reference is square to the face's axis: every plane tangent to the face meets it at a right angle"
        }
        (Asked::Tangent, DatumRefusal::NoAxis { .. }) => "a sphere has no axis to turn the plane about: leave the angle out",
        (Asked::Tangent, DatumRefusal::PointOnAxis) => "the point is on the face's axis",
        (Asked::LieAlong, DatumRefusal::NoDirection) => {
            "a straight path spans no plane for the plane to lie in: pick a curved edge or sketch curve, or a chain of edges"
        }
        (Asked::LieAlong, DatumRefusal::LineSquareToPlane) => {
            "the path runs square to its own plane here, so no plane lies along it here: pick another position, or Across"
        }
        (Asked::Perpendicular, DatumRefusal::LineSquareToPlane) => {
            "the line is square to the plane: every plane through it is perpendicular; pick a line in or along the plane"
        }
        _ => return None,
    };
    Some(text.to_string())
}

/// A kernel error as the construct `asked` words it: a datum refusal in its words, else the
/// refusal's own; any other error as it is.
fn worded(asked: Asked, e: kernel::KernelError) -> DocError {
    match e {
        kernel::KernelError::Datum(r) => bad(words(asked, &r).unwrap_or_else(|| r.to_string())),
        other => DocError::from(other),
    }
}

/// The same read-only constructions and refusals for model features and inspection planes.
pub fn through_lines(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> Result<Plane> {
    kernel::datum::plane_through_lines(a, b).map_err(|e| worded(Asked::PlaneTwoEdges, e))
}

/// A specific point, including a snapped centre, never falls back to a nearby rim.
pub fn through_axis_point(axis: (Vec3, Vec3), point: Vec3) -> Result<Plane> {
    through_axis_point_or_edge(axis, point, None)
}

fn through_axis_point_or_edge(axis: (Vec3, Vec3), point: Vec3, on_edge: Option<Vec3>) -> Result<Plane> {
    let plane = match (kernel::datum::plane_through_line_and_point(axis, point), on_edge) {
        (Err(kernel::KernelError::Datum(DatumRefusal::PointOnAxis)), Some(q)) => kernel::datum::plane_through_line_and_point(axis, q),
        (through, _) => through,
    };
    plane.map_err(|e| worded(Asked::AxisPoint, e))
}

/// Three explicit points in pick order.
pub fn through_points(a: Vec3, b: Vec3, c: Vec3) -> Result<Plane> {
    kernel::datum::plane_through_points(a, b, c).map_err(|e| worded(Asked::ThreePoints, e))
}

fn bodies(st: &ModelState) -> impl Iterator<Item = &ModelBody> + Clone {
    st.bodies.iter().filter(|b| !b.body.is_mesh())
}

/// The construction feature `id` as built, if it comes earlier in the timeline; else an error
/// naming it ([`Document::feature_label`]), or saying that the `what` another `pick` replaces was
/// deleted ([`Document::deleted_reference`]).
fn construct<'a>(ctx: &Ctx<'a>, id: crate::FeatureId, (what, pick): (&'static str, &'static str)) -> Result<&'a ConstructGeom> {
    ctx.st.construct.iter().find(|c| c.feature == id.0).map(|c| &c.geom).ok_or_else(|| {
        ctx.doc
            .deleted_reference(id.0, what, pick)
            .unwrap_or_else(|| DocError::Unknown(format!("construction `{}` (it must come earlier in the timeline)", ctx.doc.feature_label(id.0))))
    })
}

/// The component of the construction feature `feature`, whose frame its geometry is in. A deleted
/// feature reads as the reading feature's component.
fn construct_owner(ctx: &Ctx, feature: u64) -> u64 {
    ctx.doc.feature(feature).map_or(ctx.component, |f| f.component)
}

/// The body and face a face reference picks, as the model is now.
pub(crate) fn face_pick<'a>(st: &'a ModelState, g: &GeoRef) -> Result<(&'a ModelBody, usize)> {
    match g {
        GeoRef::Face { at, name, body } => face_of(st, *at, name, body).map(|(b, i, _)| (b, i)),
        _ => Err(bad("pick a face")),
    }
}

/// The face picked: (body, face index, point on it). A face picked with a name is the face the
/// name finds, or the reference fails, asking for it to be picked again. With `body` (a name
/// two bodies share) it is that body's face of the name, or the name's face elsewhere when
/// that body no longer has one.
fn face_of<'a>(st: &'a ModelState, at: Vec3, name: &Option<String>, body: &Option<crate::BodyName>) -> Result<(&'a ModelBody, usize, Vec3)> {
    // The named face itself: its nearest point to the old pick can lie on an edge it shares
    // (a corner round that a parameter moved away from the pick), where picking again by the
    // point finds the flat face beside it (#1255).
    if let Some(n) = name.as_deref() {
        let hit = match body.as_ref().map(|b| b.0.as_str()) {
            Some(on) => crate::name_lookup::locate_face_on_body(st, Some(on), n, at),
            None => crate::name_lookup::locate_face(st, n, at),
        };
        return hit
            .and_then(|hit| st.bodies.get(hit.body).filter(|b| !b.body.is_mesh() && hit.face < b.body.face_count()).map(|b| (b, hit.face, hit.point)))
            .ok_or_else(|| DocError::reselect(n));
    }
    for b in bodies(st) {
        if let Some(fi) = crate::appearance::face_index_at(b, at) {
            return Ok((b, fi, at));
        }
    }
    // A mesh body has no faces to pick: say so, rather than let the pick read as a miss (#11469).
    if let Some(why) = mesh_pick_refusal(st, at) {
        return Err(bad(why));
    }
    Err(bad(format!("no face at {at}")))
}

/// For a plane read from a face whose name is on several bodies, with no body saved to tell them
/// apart: the plane they all lie on ([`crate::name_lookup::same_plane_face`]), as [`face_of`].
fn same_plane_of<'a>(st: &'a ModelState, at: Vec3, name: &Option<String>) -> Option<(&'a ModelBody, usize, Vec3)> {
    let hit = crate::name_lookup::same_plane_face(st, name.as_deref()?, at)?;
    st.bodies.get(hit.body).map(|b| (b, hit.face, hit.point))
}

/// Why a face pick at `at` finds nothing, where it lies on a mesh body: the body named, and the
/// way out. None where no mesh body is there.
pub fn mesh_pick_refusal(st: &ModelState, at: Vec3) -> Option<String> {
    let m = st.bodies.iter().find(|b| lies_on_mesh(b, at))?;
    Some(format!("no face at {at}: `{}` is a mesh body, which has no faces; use Convert Mesh to make it a solid first", m.name))
}

/// The solid bodies with a face named `name` at `at` ([`crate::name_lookup::locate_face_on_body`]).
fn face_bodies(st: &ModelState, name: &str, at: Vec3) -> Vec<String> {
    st.bodies
        .iter()
        .filter(|b| !b.body.is_mesh() && crate::name_lookup::locate_face_on_body(st, Some(&b.name), name, at).is_some())
        .map(|b| b.name.clone())
        .collect()
}

/// The persistent name of `b`'s face at `at` (on it, else the nearest within the pick
/// tolerance), as [`crate::naming::face_names_at`] names it on the first body that has one.
fn face_name_on(b: &ModelBody, at: Vec3) -> Option<String> {
    let tol = (b.body.size() * 1e-3).max(1e-3);
    let face = b.body.face_at_point(at).ok().flatten().or_else(|| b.body.face_and_dist_at(at, tol).map(|(_, f)| f))?;
    b.picked_face_name(face, at)
}

/// The exact distance from `at` to `b`'s nearest edge (within the pick reach of 1% of the body's
/// size) and that edge's persistent name. Checks both exact curve picking (`kernel::comb_edge_near`,
/// which skips periodic seams) and the cached polyline's nearest edge on its exact curve
/// (`kernel::edge_closest_point`), so curved edges are not beat by chord sag and direct picks on a
/// periodic seam still find the seam. Falls back to `nearest_edge` when exact curve queries are
/// unavailable (for example on a non-solidcore body). `None` when `at` is not finite, lies out of
/// reach, or the edge has no persistent name.
fn edge_name_on(b: &ModelBody, at: Vec3) -> Option<(f64, String)> {
    if !at.is_finite() {
        return None;
    }
    let tol = (b.body.size() * 1e-3).max(1e-3);
    let reach = tol * 10.0;
    if !b.body.edges_may_reach(at, reach) {
        return None;
    }
    let comb = kernel::comb_edge_near(&b.body, at);
    let mut best = comb.as_ref().ok().and_then(|&hit| hit).filter(|(d, _)| d.is_finite());
    // `comb_edge_near` skips periodic seams; refine the cached polyline's nearest edge onto its
    // exact curve too so a pick directly on a seam still finds it.
    let polyline_hit = b
        .edge_lines()
        .nearest(at)
        .filter(|&edge| best.is_none_or(|(_, be)| be != edge))
        .and_then(|edge| kernel::edge_closest_point(&b.body, edge, at).ok().flatten().map(|q| (q.dist(at), edge)))
        .filter(|(d, _)| d.is_finite() && best.is_none_or(|(bd, _)| *d < bd));
    if let Some(hit) = polyline_hit {
        best = Some(hit);
    }
    if best.is_none() && comb.is_err() {
        let (edge, poly_d) = b.body.nearest_edge(at, tol).ok().flatten()?;
        let dist = kernel::edge_closest_point(&b.body, edge, at).ok().flatten().map(|q| q.dist(at)).filter(|d| d.is_finite()).unwrap_or(poly_d);
        best = Some((dist, edge));
    }
    let (dist, edge) = best?;
    if !(dist.is_finite() && dist <= reach) {
        return None;
    }
    Some((dist, b.picked_edge_name(edge, at)?))
}

/// Does `at` lie on the surface of a mesh body, within the pick tolerance? Only mesh bodies:
/// their triangles are the body itself.
pub fn lies_on_mesh(b: &ModelBody, at: Vec3) -> bool {
    if !b.body.is_mesh() {
        return false;
    }
    let Some((positions, triangles)) = b.body.triangle_mesh() else { return false };
    let tol = crate::appearance::pick_tolerance(b);
    triangles.iter().any(|t| {
        let [a, bb, c] = t.map(|i| positions[i as usize]);
        cad_geom::simplify::closest_on_triangle(at, a, bb, c).dist(at) <= tol
    })
}

/// The endpoints of a straight pattern reference edge, resolved on the exact body.
pub(crate) fn pattern_reference_edge(st: &ModelState, at: Vec3, name: Option<&str>) -> Result<(Vec3, Vec3)> {
    let (body, edge) = if let Some(name) = name {
        bodies(st)
            .filter_map(|b| crate::name_lookup::locate_line_edge(b, name, at).ok().map(|hit| (b, hit)))
            .min_by(|(_, a), (_, b)| a.point.dist(at).total_cmp(&b.point.dist(at)))
            .map(|(body, hit)| (body, hit.edge))
            .ok_or_else(|| DocError::reselect(name))?
    } else {
        bodies(st)
            .filter_map(|b| b.body.nearest_edge(at, (b.body.size() * 1e-6).max(1e-6)).ok().flatten().map(|(i, d)| (b, i, d)))
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(body, edge, _)| (body, edge))
            .ok_or_else(|| bad("no edge at the pattern reference"))?
    };
    match kernel::edge_path(&body.body, edge)?.as_slice() {
        [kernel::PathSeg::Line { a, b }] => Ok((*a, *b)),
        _ => Err(bad("the pattern reference must be a straight edge")),
    }
}

/// The edge picked: its body, its index there (as `Body::edges` lists it) and its polyline. An
/// edge picked with a name is the edge the name finds, or the reference fails, asking for it to
/// be picked again.
fn edge_pick<'a>(st: &'a ModelState, at: Vec3, name: &Option<String>) -> Result<(&'a ModelBody, usize, Vec<Vec3>)> {
    if let Some(n) = name {
        let (body, hit) = named_edge(st, at, n).ok_or_else(|| DocError::reselect(n))?;
        let tol = (body.body.size() * 1e-3).max(1e-3);
        let points = body.body.edge_polylines(tol)?.get(hit.edge).cloned().ok_or_else(|| DocError::reselect(n))?;
        return Ok((body, hit.edge, points));
    }
    let mut best: Option<(f64, &ModelBody, usize, Vec<Vec3>)> = None;
    for b in bodies(st) {
        let tol = (b.body.size() * 1e-3).max(1e-3);
        let Ok(edges) = b.body.edge_polylines(tol) else { continue };
        for (i, points) in edges.into_iter().enumerate() {
            let d = points.windows(2).map(|w| at.dist_to_segment(w[0], w[1])).fold(f64::MAX, f64::min);
            if best.as_ref().is_none_or(|(bd, ..)| d < *bd) {
                best = Some((d, b, i, points));
            }
        }
    }
    match best {
        Some((d, b, i, pts)) if pts.len() >= 2 && d <= 1e-3 + 1e-2 * pts.iter().fold(0.0, |m: f64, p| m.max(p.len())).max(1.0) => Ok((b, i, pts)),
        _ => Err(bad(format!("no edge at {at}"))),
    }
}

/// The body and edge index a saved edge reference (`at`, `name`) finds, the way the feature
/// itself finds it; `None` when it finds none. A dialog editing the feature shows this edge
/// picked, so it lights up again (#26900).
pub fn saved_edge(st: &ModelState, at: Vec3, name: &Option<String>) -> Option<(String, usize)> {
    edge_pick(st, at, name).ok().map(|(b, i, _)| (b.name.clone(), i))
}

/// Pick a curve for a centre or axis; these depend on its support, not its endpoints.
fn supporting_edge<'a>(st: &'a ModelState, at: Vec3, name: &Option<String>) -> Result<(&'a ModelBody, usize)> {
    let Some(name) = name else { return edge_pick(st, at, name).map(|(body, edge, _)| (body, edge)) };
    bodies(st)
        .filter_map(|body| crate::name_lookup::locate_supporting_edge(body, name, at).ok().map(|hit| (body, hit)))
        .min_by(|(_, a), (_, b)| a.point.dist(at).total_cmp(&b.point.dist(at)))
        .map(|(body, hit)| (body, hit.edge))
        .ok_or_else(|| DocError::reselect(name))
}

fn named_edge<'a>(st: &'a ModelState, at: Vec3, name: &str) -> Option<(&'a ModelBody, crate::name_lookup::EdgeHit)> {
    named_edge_by(st, at, name, crate::name_lookup::locate_edge)
}

/// [`named_edge`] for a reference that uses only the line a straight edge lies on, such as a
/// Coil's axis: a piece of the edge across a later cut still does.
fn named_line_edge<'a>(st: &'a ModelState, at: Vec3, name: &str) -> Option<(&'a ModelBody, crate::name_lookup::EdgeHit)> {
    named_edge_by(st, at, name, crate::name_lookup::locate_line_edge)
}

fn named_edge_by<'a>(
    st: &'a ModelState,
    at: Vec3,
    name: &str,
    locate: fn(&ModelBody, &str, Vec3) -> std::result::Result<crate::name_lookup::EdgeHit, String>,
) -> Option<(&'a ModelBody, crate::name_lookup::EdgeHit)> {
    let mut candidates: Vec<_> = bodies(st).filter_map(|body| locate(body, name, at).ok().map(|hit| (body, hit))).collect();
    candidates.sort_by(|(_, a), (_, b)| a.point.dist(at).total_cmp(&b.point.dist(at)));
    let mut named = candidates.into_iter();
    let nearest = named.next()?;
    // Older references have only a world point to distinguish placements of the same edge.
    let on_edge = |(body, hit): &(&ModelBody, crate::name_lookup::EdgeHit)| {
        let reach = (body.body.size() * 2e-3).max(1e-3);
        kernel::edge_distance(&body.body, hit.edge, at).ok().flatten().is_some_and(|distance| distance <= reach)
    };
    if on_edge(&nearest) { Some(nearest) } else { named.find(on_edge).or(Some(nearest)) }
}

/// The body, edge index and current point of an edge found by its persistent name.
pub fn named_edge_pick(st: &ModelState, at: Vec3, name: &str) -> Option<(String, usize, Vec3)> {
    let (body, hit) = named_edge(st, at, name)?;
    Some((body.name.clone(), hit.edge, hit.point))
}

fn placed_edge<'a>(
    doc: &Document,
    st: &'a ModelState,
    body: &str,
    path: &[u64],
    at: Vec3,
    name: &str,
) -> Result<(&'a ModelBody, crate::Mat, crate::name_lookup::EdgeHit)> {
    let body = st.body(body).filter(|body| !body.body.is_mesh()).ok_or_else(|| DocError::reselect(name))?;
    let frame = doc.path_transform(doc.model_body_component(body), path).ok_or_else(|| DocError::reselect(name))?;
    let frame = doc.model_body_offset(body).map_or(frame, |offset| crate::mat_mul(&frame, offset));
    // Every caller takes an axis from it, so a straight edge's line is enough.
    let hit = crate::name_lookup::locate_line_edge(body, name, at).map_err(|_| DocError::reselect(name))?;
    Ok((body, frame, hit))
}

/// The placed edge's world body name, edge index and current point for selection refill.
pub fn placed_edge_pick(doc: &Document, st: &ModelState, geo: &GeoRef) -> Option<(String, usize, Vec3)> {
    let GeoRef::PlacedEdge { body, path, at, name, .. } = geo else { return None };
    let (body, frame, hit) = placed_edge(doc, st, body.as_ref(), path, *at, name).ok()?;
    let world_name = doc.world_body_name(st, &body.name, doc.model_body_component(body), path);
    let point = solidcraft_kernel::affine::apply_point(&frame, hit.point.into());
    Some((world_name, hit.edge, point.into()))
}

/// The closest point on a polyline to `target`, projecting onto each segment rather than
/// choosing only its vertices. This keeps an edge pick on the edge between tessellation points.
fn closest_point_on_polyline(pts: &[Vec3], target: Vec3) -> Option<Vec3> {
    let mut best: Option<(f64, Vec3)> = None;
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let ab = b - a;
        let len_sq = ab.dot(ab);
        let q = if len_sq < 1e-18 {
            a
        } else {
            let t = ((target - a).dot(ab) / len_sq).clamp(0.0, 1.0);
            a + ab * t
        };
        let d = target.dist(q);
        if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, q));
        }
    }
    best.map(|(_, q)| q)
}

/// The point on an edge nearest a pick location, projecting onto exact edge geometry
/// (such as `kernel::edge_circle`) when available, else onto its drawn polyline segments.
fn edge_point_at_pick(st: &ModelState, pick: Vec3, name: &Option<String>) -> Option<Vec3> {
    let (b, i, pts) = edge_pick(st, pick, name).ok()?;
    if let Some(c) = kernel::edge_circle(&b.body, i) {
        let v = pick - c.center;
        let v_perp = v - *c.axis * v.dot(*c.axis);
        if let Some(dir) = v_perp.normalized() {
            return Some(c.center + dir * c.radius);
        }
    }
    // Until the kernel can project onto any edge geometry (circles are exact above via
    // kernel::edge_circle), the fallback projects onto the drawn polyline. This is exact for
    // straight edges and approximates splines within mesh display tolerance.
    closest_point_on_polyline(&pts, pick)
}

/// The most edge names a vertex reference keeps.
pub(crate) const MAX_VERTEX_EDGES: usize = 16;

/// Where the edges named `names` meet: the end every one of them has, nearest `at` (two edges
/// between the same two vertices share both). An edge that is in pieces now, as when a face beside
/// it was split, counts with the ends of every piece; a face told apart only by its number, as an
/// extrude's two caps can be (`F3:top#1`), doesn't count as the other one (#42922). `None` when an
/// edge is gone or they share no end.
fn named_vertex(ctx: &Ctx, at: Vec3, names: &[String]) -> Option<Vec3> {
    find_corner(ctx, at, names).named
}

/// The corner picked at `at` whose edges are named `names`, looked up once per [`Ctx`].
fn find_corner(ctx: &Ctx, at: Vec3, names: &[String]) -> Corner {
    if let Some(known) = ctx.found.0.borrow().iter().find(|c| c.at == at && c.names == names) {
        return known.corner;
    }
    let other_number = std::cell::Cell::new(false);
    let own = |b: &ModelBody, name: &str, at: Vec3| {
        let hit = any_edge(b, name, at)?;
        let other = crate::name_lookup::beside_another_number(b, hit.edge, name);
        other_number.set(other_number.get() || other);
        (!other).then_some(hit)
    };
    let whole = named_vertex_of(bodies(ctx.st), at, names, point_tolerance, own);
    // Only an edge of a face with another number tells the two apart.
    let before = if other_number.get() { named_vertex_of(bodies(ctx.st), at, names, point_tolerance, any_edge) } else { whole };
    let corner = Corner { named: whole.or_else(|| vertex_in_pieces(ctx.st, at, names)), before };
    ctx.found.0.borrow_mut().push(FoundCorner { at, names: names.to_vec(), corner });
    corner
}

/// [`named_vertex`] where an edge is in pieces, or one of its faces was merged into another.
fn vertex_in_pieces(st: &ModelState, at: Vec3, names: &[String]) -> Option<Vec3> {
    if names.len() < 2 || names.len() > MAX_VERTEX_EDGES {
        return None;
    }
    let ends_of = |b: &ModelBody, edge: usize| {
        let [v0, v1] = b.body.topology().edge_vertices(edge)?;
        Some([b.body.vertex_point(v0 as usize)?, b.body.vertex_point(v1 as usize)?])
    };
    let nearest = |ends: Vec<Vec<Vec3>>| shared_ends(&ends).into_iter().min_by(|p, q| p.dist(at).total_cmp(&q.dist(at)));
    // In pieces: the corner is where a piece of each named edge meets the others.
    let ends_between = |lookup: fn(&ModelBody, &str) -> Vec<usize>| -> Option<Vec<Vec<Vec3>>> {
        names
            .iter()
            .map(|n| {
                let ends: Vec<Vec3> = bodies(st).flat_map(|b| lookup(b, n).into_iter().filter_map(move |e| ends_of(b, e))).flatten().collect();
                (!ends.is_empty()).then_some(ends)
            })
            .collect()
    };
    if let Some(v) = ends_between(|b, name| crate::name_lookup::edges_between(b, name, true)).and_then(nearest) {
        return Some(v);
    }
    // A face of the reference merged into another body's face, as when a join makes one face of
    // two that lie in one plane: its edges lie beside that face now. Only when one point fits.
    let shared = shared_ends(&ends_between(crate::name_lookup::edges_between_merged)?);
    match shared.as_slice() {
        [v] => Some(*v),
        _ => None,
    }
}

#[cfg(test)]
thread_local! {
    /// How often [`named_vertex_of`] searched bodies for a corner on this thread.
    pub(crate) static CORNER_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`named_vertex`] among `bodies` alone, two ends within `tol` of each other being one point, each
/// name looked up by `edge` ([`corner_edge`]).
fn named_vertex_of<'a>(
    bodies: impl Iterator<Item = &'a ModelBody> + Clone,
    at: Vec3,
    names: &[String],
    tol: impl Fn(Vec3) -> f64,
    edge: impl Fn(&ModelBody, &str, Vec3) -> Option<crate::name_lookup::EdgeHit>,
) -> Option<Vec3> {
    #[cfg(test)]
    CORNER_SEARCHES.with(|n| n.set(n.get() + 1));
    if names.len() < 2 || names.len() > MAX_VERTEX_EDGES {
        return None;
    }
    let found: Vec<(*const ModelBody, usize, [Vec3; 2])> = names
        .iter()
        .map(|n| {
            // The edge with that name itself, never the one nearest the old pick, and its ends
            // on the body that has it: picked again by a point on it, a corner found the first
            // edge of any body through that corner, such as another body's edge running past
            // it, so a vertex took that edge's end (#8650).
            bodies.clone().find_map(|b| {
                let hit = edge(b, n, at)?;
                let [v0, v1] = b.body.topology().edge_vertices(hit.edge)?;
                let p0 = b.body.vertex_point(v0 as usize)?;
                let p1 = b.body.vertex_point(v1 as usize)?;
                Some((std::ptr::from_ref(b), hit.edge, [p0, p1]))
            })
        })
        .collect::<Option<_>>()?;
    // Two names of a vertex name two edges: a name the point decides (where the body grew so the
    // vertex lies inside another edge) can find an edge another name found.
    if found.iter().enumerate().any(|(i, (b, e, _))| found.iter().take(i).any(|(c, f, _)| std::ptr::eq(*b, *c) && e == f)) {
        return None;
    }
    let ends: Vec<[Vec3; 2]> = found.into_iter().map(|(_, _, ends)| ends).collect();
    shared_ends_within(&ends, tol).into_iter().min_by(|p, q| p.dist(at).total_cmp(&q.dist(at)))
}

/// The corner that stands in for one whose sketch sides were deleted and drawn again: the faces
/// beside them have new names, so no edge name finds them. It is the corner nearest `at` on every
/// face of the reference that is still there (the extrude's top, say). The flag says it is
/// clearly the nearest, the next one at least twice as far; otherwise the step says to check it,
/// also where two are equally near and the one with the greater x, then y, then z is taken.
/// `None` when no face was lost to a deleted sketch curve: a corner that was rounded, bevelled or
/// cut away keeps its faces, or loses them with the feature that made them.
fn redrawn_corner(ctx: &Ctx, names: &[String], at: Vec3) -> Option<(Vec3, bool)> {
    let mut faces: Vec<&str> = names.iter().flat_map(|n| crate::name_lookup::split_top_level_bars(n)).collect();
    faces.sort_unstable();
    faces.dedup();
    let redrawn = |face: &str| {
        let Some((feature, curve)) = face.strip_prefix('F').and_then(|f| f.split_once(":side:")) else { return false };
        let Some(FeatureKind::Extrude { sketch, .. }) = feature.parse().ok().and_then(|id| ctx.doc.feature(id)).map(|f| &f.kind) else {
            return false;
        };
        ctx.st.sketch(sketch.0).is_some_and(|s| s.sketch.curve_index(curve).is_none())
    };
    if !faces.iter().any(|f| redrawn(f)) {
        return None;
    }
    let mut corners: Vec<Vec3> = Vec::new();
    for b in bodies(ctx.st) {
        let edges = crate::naming::edge_names(b);
        let topology = b.body.topology();
        // The vertices on each face of the reference this body still has.
        let kept: Vec<std::collections::BTreeSet<u32>> = faces
            .iter()
            .map(|face| {
                edges
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| crate::name_lookup::split_top_level_bars(n).contains(face))
                    .filter_map(|(i, _)| topology.edge_vertices(i))
                    .flatten()
                    .collect::<std::collections::BTreeSet<u32>>()
            })
            .filter(|vertices| !vertices.is_empty())
            .collect();
        let Some((first, rest)) = kept.split_first() else { continue };
        corners.extend(first.iter().filter(|v| rest.iter().all(|k| k.contains(v))).filter_map(|&v| b.body.vertex_point(v as usize)));
    }
    corners.sort_by(|p, q| p.dist(at).total_cmp(&q.dist(at)));
    let nearest = corners.first()?.dist(at);
    // Among equally near corners the choice goes by place, not by the order the bodies list them.
    let best = corners
        .iter()
        .copied()
        .filter(|p| p.dist(at) - nearest <= point_tolerance(*p))
        .max_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z)))?;
    // The same corner of two bodies is one place.
    let next = corners.iter().find(|p| p.dist(best) > point_tolerance(best));
    Some((best, next.is_none_or(|p| p.dist(at) >= 2.0 * nearest)))
}

/// The edge of a vertex reference that no body has any more.
fn lost_edge<'a>(st: &ModelState, at: Vec3, names: &'a [String]) -> Option<&'a String> {
    names.iter().find(|n| bodies(st).all(|b| corner_edge(b, n, at).is_none()))
}

/// The edge named `name` of a vertex reference, never the same edge of a face with another number,
/// such as an extrude's other cap (#42922): its ends are other corners.
fn corner_edge(b: &ModelBody, name: &str, at: Vec3) -> Option<crate::name_lookup::EdgeHit> {
    crate::name_lookup::locate_edge(b, name, at).ok().filter(|hit| !crate::name_lookup::beside_another_number(b, hit.edge, name))
}

/// [`corner_edge`] as 0.75.0 took it: also the same edge of a face with another number.
fn any_edge(b: &ModelBody, name: &str, at: Vec3) -> Option<crate::name_lookup::EdgeHit> {
    crate::name_lookup::locate_edge(b, name, at).ok()
}

/// What a step says when a corner it picked was taken for one whose sketch sides were drawn
/// again, and another corner could fit ([`redrawn_corner`]).
pub(crate) fn redrawn_corner_note(ctx: &Ctx, refs: &[&GeoRef]) -> Option<String> {
    let corner = corners(refs).into_iter().filter(|(_, _, gone)| gone.is_none()).find_map(|(at, names, _)| {
        if named_vertex(ctx, at, names).is_some() {
            return None;
        }
        lost_edge(ctx.st, at, names)?;
        redrawn_corner(ctx, names, at).filter(|(_, sure)| !sure).map(|(v, _)| v)
    })?;
    Some(format!(
        "the sketch sides at a picked corner were drawn again and more than one corner could be it: took the one at {}, check it",
        shown_point(corner)
    ))
}

/// [`redrawn_corner_note`] for the corners a construction plane picks, its base planes' too.
pub(crate) fn plane_redrawn_corner_note(ctx: &Ctx, plane: &PlaneRef) -> Option<String> {
    let mut refs: Vec<&GeoRef> = Vec::new();
    let mut plane = Some(plane);
    let mut depth = 0;
    while let Some(p) = plane.take().filter(|_| depth < 64) {
        depth += 1;
        match p {
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => plane = Some(base),
            PlaneRef::ThroughPoint { base, point } => {
                refs.push(point);
                plane = Some(base);
            }
            PlaneRef::AtAngle { base, line, pivot, .. } => {
                refs.extend(line.iter().chain(pivot).map(|g| &**g));
                plane = Some(base);
            }
            PlaneRef::Midplane { a, b, .. } | PlaneRef::TwoEdges { a, b } => refs.extend([&**a, &**b]),
            PlaneRef::AxisPoint { axis, point } => refs.extend([&**axis, &**point]),
            PlaneRef::ThreePoints { a, b, c } => refs.extend([&**a, &**b, &**c]),
            _ => {}
        }
    }
    redrawn_corner_note(ctx, &refs)
}

/// How near two points of a body are the same point: a millionth of their distance from the
/// origin, and at least a millionth of a millimetre.
pub(crate) fn point_tolerance(p: Vec3) -> f64 {
    1e-6 * (1.0 + p.len())
}

/// Where edges meet: the ends in `ends[0]` that every other list in `ends` has too (to
/// [`point_tolerance`]), each once. Empty when they share none.
pub(crate) fn shared_ends<E: AsRef<[Vec3]>>(ends: &[E]) -> Vec<Vec3> {
    shared_ends_within(ends, point_tolerance)
}

/// [`shared_ends`] to `tol`, a function of the end.
fn shared_ends_within<E: AsRef<[Vec3]>>(ends: &[E], tol: impl Fn(Vec3) -> f64) -> Vec<Vec3> {
    let Some((first, rest)) = ends.split_first() else { return Vec::new() };
    let mut shared: Vec<Vec3> = Vec::new();
    for p in first.as_ref().iter().copied() {
        let everywhere = rest.iter().all(|e| e.as_ref().iter().any(|q| q.dist(p) <= tol(p)));
        if p.is_finite() && everywhere && !shared.iter().any(|q| q.dist(p) <= tol(p)) {
            shared.push(p);
        }
    }
    shared
}

/// The record curves of a sketch curve, each with its interval, in drawing order: the curve
/// itself, not its points; a curve known only as points as its polyline ([`read_sketch_curve`]).
fn sketch_curves(st: &ModelState, sketch: u64, curve: &str) -> Result<Vec<(Curve, [f64; 2])>> {
    let ss = st.sketch(sketch).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?;
    read_sketch_curve(ss, curve).map(|(pieces, _)| pieces)
}

/// Why a sketch curve has no exact form ([`exact_sketch_curve`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotExact {
    /// The sketch has no curve of that id.
    Missing,
    /// A brush stroke.
    Brush,
    /// Known only as points: a curve projected onto a face, an iso curve, a polyline.
    Points,
    /// A planar free-form curve with no exact form here (a degree above 9, or rational spans
    /// other than conics).
    Degree,
    /// A traced intersection curve.
    Intersection,
}

/// The exact record curves of curve `curve` of `ss` (a sketch already in the frame it is read in),
/// each with its interval, in drawing order; or why it has none ([`NotExact`]), where
/// [`sketch_curves`] would give its points instead.
///
/// # Errors
/// A curve with no length, or with numbers that are not finite.
pub(crate) fn exact_sketch_curve(ss: &crate::SolvedSketch, curve: &str) -> Result<std::result::Result<Vec<(Curve, [f64; 2])>, NotExact>> {
    if !ss.sketch.wires.iter().any(|wire| wire.id == curve) && ss.sketch.curve_index(curve).is_none() {
        return Ok(Err(NotExact::Missing));
    }
    Ok(match read_sketch_curve(ss, curve)? {
        (pieces, None) => Ok(pieces),
        (_, Some(why)) => Err(why),
    })
}

/// The record curves of curve `curve` of `ss`, each with its interval, in drawing order, and why
/// they are not its exact form when they are not ([`NotExact`]): one reading of a sketch curve,
/// which [`sketch_curves`] takes as it is and [`exact_sketch_curve`] only where it is exact.
///
/// # Errors
/// No curve of that id, one with no length, or one with numbers that are not finite.
pub fn read_sketch_curve(ss: &crate::SolvedSketch, curve: &str) -> Result<(Vec<(Curve, [f64; 2])>, Option<NotExact>)> {
    if let Some(wire) = ss.sketch.wires.iter().find(|wire| wire.id == curve) {
        // A brush stroke is ink, never a curve to follow exactly, whatever it is drawn through.
        let brush = wire.ink_diameter.is_some().then_some(NotExact::Brush);
        // Evaluation has already mapped wires into this component's frame. Their coordinates
        // are independent of the sketch plane; applying it again would move the path twice.
        if let Some(arc) = &wire.arc {
            let sweep = solidcraft_sketch::arc_sweep(arc);
            return Ok((vec![kernel::datum::arc_curve(arc.center, arc.normal, arc.radius, arc.start, sweep)?], brush));
        }
        if let Some(c) = wire.control_curve() {
            return Ok((vec![(c.curve.clone(), c.interval)], brush));
        }
        if wire.fit.len() >= 3 {
            let spline = kernel::PointPiece::Spline { fit: wire.fit.clone(), reversed: false };
            if let Some(spans) = kernel::piece_spans(&spline)? {
                return Ok((kernel::datum::record_curves(&spans)?, brush));
            }
        }
        if let [a, b] = wire.fit.as_slice() {
            return Ok((vec![(Curve::Line { start: (*a).into(), end: (*b).into() }, [0.0, 1.0])], brush));
        }
        if !wire.exact.is_empty() {
            let pieces: Vec<(Curve, [f64; 2])> = wire.exact.iter().map(|c| (c.curve.clone(), c.interval)).collect();
            let traced = pieces.iter().any(|(c, _)| matches!(c, Curve::SurfaceIntersection { .. })).then_some(NotExact::Intersection);
            let points = pieces.iter().any(|(c, _)| matches!(c, Curve::Polyline { .. })).then_some(NotExact::Points);
            return Ok((pieces, brush.or(traced).or(points)));
        }
        if wire.pts.len() < 2 {
            return Err(bad(format!("curve `{curve}` has no length")));
        }
        // A polyline's parameter runs from 0 at its first point to its last point's index.
        let last = (wire.pts.len() - 1) as f64;
        let points = wire.pts.iter().map(|p| (*p).into()).collect();
        return Ok((vec![(Curve::Polyline { points }, [0.0, last])], Some(brush.unwrap_or(NotExact::Points))));
    }
    let ci = ss.sketch.curve_index(curve).ok_or_else(|| DocError::Unknown(format!("curve `{curve}`")))?;
    // Lines, arcs and circles are exact from their analytic form; a free-form curve without an
    // exact form here is read as its polyline segments.
    let pieces = ss.sketch.exact_pieces(ci);
    let freeform = ss.sketch.curves.get(ci).is_some_and(|c| c.kind.is_freeform());
    let why = (freeform && ss.sketch.exact_segs(ci).is_none()).then_some(NotExact::Degree);
    if pieces.is_empty() {
        return Err(bad(format!("curve `{curve}` has no length")));
    }
    let curves = pieces
        .iter()
        .map(|s| kernel::sketch_record_curve(&ss.plane, s).ok_or_else(|| bad(format!("curve `{curve}` has numbers that are not finite"))))
        .collect::<Result<Vec<_>>>()?;
    Ok((curves, why))
}

/// A sketch curve that is a straight line, as it is drawn now: (a point on it, unit direction).
pub fn sketch_line(st: &ModelState, sketch: u64, curve: &str) -> Result<(Vec3, Vec3)> {
    match sketch_curves(st, sketch, curve)?.as_slice() {
        [(Curve::Line { start, end }, _)] => kernel::datum::line_through_points((*start).into(), (*end).into()).map_err(|e| match e {
            kernel::KernelError::Datum(DatumRefusal::CoincidentPoints) => bad(format!("sketch curve `{curve}` has no length")),
            other => DocError::from(other),
        }),
        _ => Err(bad(format!("sketch curve `{curve}` is not a line"))),
    }
}

/// Where the corner is whose edges are named `names`, else what stands in for it (`gone`).
fn vertex_point(ctx: &Ctx, at: Vec3, names: Option<&[String]>, gone: Option<GoneCorner>) -> Result<Vec3> {
    // (a corner is kept by two names or more)
    let Some(names) = names.filter(|names| (2..=MAX_VERTEX_EDGES).contains(&names.len())) else {
        return nearest_vertex(ctx.st, at, anywhere).ok_or_else(|| bad("there is no vertex"));
    };
    if gone == Some(GoneCorner::Nearest) {
        return find_corner(ctx, at, names).before.or_else(|| nearest_vertex(ctx.st, at, anywhere)).ok_or_else(|| bad("there is no vertex"));
    }
    if let Some(v) = named_vertex(ctx, at, names) {
        return Ok(v);
    }
    // An edge of the corner that is gone (its feature suppressed or deleted) takes the
    // corner with it: only a vertex still at the pick stands in, never one elsewhere.
    let lost = lost_edge(ctx.st, at, names);
    if lost.is_some()
        && gone.is_none()
        && let Some((v, _)) = redrawn_corner(ctx, names, at)
    {
        return Ok(v);
    }
    // Named edges that are all there but no longer meet are no corner either.
    let near = if gone == Some(GoneCorner::Here) { at_place } else { at_pick };
    nearest_vertex(ctx.st, at, near).ok_or_else(|| gone_corner(lost.or(names.first()).map_or("", String::as_str), at))
}

/// How far from the point asked for a corner of `b` may lie to stand in for one that is gone: at the
/// pick of a user, at a place written down ([`GoneCorner::Here`]), or wherever it is.
fn at_pick(b: &ModelBody, _: Vec3) -> f64 {
    (b.body.size() * 1e-3).max(1e-3)
}

fn at_place(_: &ModelBody, at: Vec3) -> f64 {
    point_tolerance(at)
}

fn anywhere(_: &ModelBody, _: Vec3) -> f64 {
    f64::INFINITY
}

/// The corner nearest `at` of any body, no further from it than `near` says.
fn nearest_vertex(st: &ModelState, at: Vec3, near: fn(&ModelBody, Vec3) -> f64) -> Option<Vec3> {
    let mut best: Option<(f64, Vec3)> = None;
    for b in bodies(st) {
        let Ok(ends) = b.body.edge_ends((b.body.size() * 1e-3).max(1e-3)) else { continue };
        for v in ends.into_iter().flatten() {
            let d = v.dist(at);
            if d <= near(b, at) && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, v));
            }
        }
    }
    best.map(|(_, v)| v)
}

/// The corner picked at `at` is gone, with its edge `name`: it says which corner to pick again.
fn gone_corner(name: &str, at: Vec3) -> DocError {
    DocError::reselect_described(name, format!("the corner at {}", shown_point(at)))
}

fn shown_point(p: Vec3) -> String {
    let mm = |x: f64| (x * 1000.0).round() / 1000.0 + 0.0;
    format!("({}, {}, {}) mm", mm(p.x), mm(p.y), mm(p.z))
}

/// How [`gone_corner_note`] begins, by which [`GoneCorners`] finds it in a result's warning.
const CORNER_GONE: &str = "a corner this was picked on is gone";

/// What a step says of a corner of an older design that is gone, while another place stands in for it
/// ([`GoneCorner`]).
pub(crate) fn gone_corner_note(ctx: &Ctx, refs: &[&GeoRef]) -> Option<String> {
    let place = corners(refs).into_iter().find_map(|(at, names, gone)| {
        let stands = vertex_point(ctx, at, Some(names), Some(gone?)).ok()?;
        let found = named_vertex(ctx, at, names);
        found.is_none_or(|v| v.dist(stands) > point_tolerance(stands)).then_some(stands)
    })?;
    Some(format!("{CORNER_GONE}: it keeps its place at {} for now, pick the corner again", shown_point(place)))
}

/// [`gone_corner_note`] for the corners a construction plane picks, its base planes' too.
pub(crate) fn plane_gone_corner_note(ctx: &Ctx, plane: &PlaneRef) -> Option<String> {
    let mut plane = plane.clone();
    gone_corner_note(ctx, &plane.refs_mut().iter().map(|g| &**g).collect::<Vec<_>>())
}

/// Whether a construction plane picks a corner that has a stand-in ([`GoneCorner`]).
pub(crate) fn plane_has_gone_corners(plane: &PlaneRef) -> bool {
    let mut plane = plane.clone();
    plane.refs_mut().iter().any(|g| matches!(g, GeoRef::Vertex { gone: Some(_), .. }))
}

/// The corners with edge names among `refs`.
fn corners<'a>(refs: &[&'a GeoRef]) -> Vec<(Vec3, &'a [String], Option<GoneCorner>)> {
    refs.iter()
        .filter_map(|g| match g {
            GeoRef::Vertex { at, edges: Some(names), gone } => Some((*at, names.as_slice(), *gone)),
            _ => None,
        })
        .collect()
}

/// The references a construction feature is built on.
fn construction_refs_mut(kind: &mut FeatureKind) -> Vec<&mut GeoRef> {
    match kind {
        FeatureKind::ConstructionPlane { plane } => plane.refs_mut(),
        FeatureKind::ConstructionAxis { def, .. } => def.refs_mut(),
        FeatureKind::ConstructionPoint { def } => def.refs_mut(),
        _ => Vec::new(),
    }
}

/// Where the corners stand that a design's construction features were picked on and that have the
/// nearest one for them once they are gone ([`GoneCorner::Nearest`]), as the design was opened.
#[derive(Clone, Default)]
pub struct GoneCorners {
    settled: BTreeMap<u64, Settled>,
}

/// A feature of [`GoneCorners`].
#[derive(Clone)]
struct Settled {
    /// As it is saved.
    saved: FeatureKind,
    /// With its places written down.
    placed: FeatureKind,
    /// Whether it evaluates to the same with its places written down, its warning too.
    same_result: bool,
}

impl GoneCorners {
    /// Notes the places of the features of `doc` not noted yet that `model`, `doc` evaluated, has a
    /// result for.
    pub fn note(&mut self, doc: &Document, model: &crate::Model) {
        let mut current = None;
        for f in doc.features.iter().filter(|f| f.kind.is_construction()) {
            let mut kind = f.kind.clone();
            let mut refs = construction_refs_mut(&mut kind);
            refs.retain(|g| matches!(g, GeoRef::Vertex { gone: Some(GoneCorner::Nearest), .. }));
            if refs.is_empty() || self.settled.get(&f.id).is_some_and(|s| s.saved == f.kind) {
                continue;
            }
            let Some(r) = model.result(f.id).filter(|r| r.error.is_none() && !(r.skipped || r.stale || r.is_unkept())) else { continue };
            // A result of these very inputs says so when a corner is gone. Without that every corner is
            // where its edges meet, as `settle_corner` would find by searching all bodies for them.
            let says_gone = r.whole_warning().as_deref().is_some_and(|w| w.contains(CORNER_GONE));
            let current = *current.get_or_insert_with(|| model.is_current(doc));
            let mut same_result = current;
            if !says_gone && current {
                for g in refs {
                    if let GeoRef::Vertex { edges: Some(_), gone, .. } = g {
                        *gone = None;
                    }
                }
            } else {
                let Ok(st) = crate::eval::construction_state(doc, &r.state, f.component) else { continue };
                let vals = BTreeMap::new();
                let ctx = Ctx { doc, vals: &vals, st: &st, depth: 0, component: f.component, found: Default::default() };
                for g in refs {
                    settle_corner(&ctx, g);
                    // With a vertex at the pick and one of its edges gone it needs no stand-in: the
                    // warning goes, or becomes another one.
                    same_result &= !(says_gone && matches!(g, GeoRef::Vertex { gone: None, .. }));
                }
            }
            self.settled.insert(f.id, Settled { saved: f.kind.clone(), placed: kind, same_result });
        }
    }

    fn settled(&self, f: &crate::Feature) -> Option<&Settled> {
        self.settled.get(&f.id).filter(|s| s.saved == f.kind)
    }

    /// Whether every feature of `doc` evaluates to the same once [`Self::settle`] has written its
    /// places into it.
    #[must_use]
    pub fn keeps_results(&self, doc: &Document) -> bool {
        doc.features.iter().filter_map(|f| self.settled(f)).all(|s| s.same_result)
    }

    /// Writes the places noted into `edited`, the design after an edit: from here on a corner that is
    /// gone stays at its place, or asks to be picked again. One that is where its edges meet needs no
    /// stand-in any more. A feature that was picked anew is left as it is. Whether `edited` was changed.
    pub fn settle(&self, edited: &mut std::sync::Arc<Document>) -> bool {
        if self.settled.is_empty() || !edited.features.iter().any(|f| self.settled(f).is_some_and(|s| s.placed != f.kind)) {
            return false;
        }
        for f in &mut std::sync::Arc::make_mut(edited).features {
            if let Some(s) = self.settled(f) {
                f.kind = s.placed.clone();
            }
        }
        true
    }
}

/// Writes down where the corner `g` stands that is gone, or that it needs no stand-in.
fn settle_corner(ctx: &Ctx, g: &mut GeoRef) {
    let GeoRef::Vertex { at, edges: Some(names), gone } = g else { return };
    let Ok(place) = vertex_point(ctx, *at, Some(names), *gone) else { return };
    match vertex_point(ctx, *at, Some(names), None) {
        Ok(v) if v.dist(place) <= point_tolerance(place) => *gone = None,
        // Its edges meet elsewhere now: it doesn't move there, and keeps its warning.
        Ok(_) if named_vertex(ctx, *at, names).is_some() => {}
        _ => (*at, *gone) = (place, Some(GoneCorner::Here)),
    }
}

/// A reference as a point.
pub(crate) fn point(ctx: &Ctx, g: &GeoRef) -> Result<Vec3> {
    match g {
        GeoRef::Point { p } => Ok(*p),
        GeoRef::Origin => Ok(Vec3::ZERO),
        GeoRef::Vertex { at, edges, gone } => vertex_point(ctx, *at, edges.as_deref(), *gone),
        GeoRef::ConstructPoint { feature } => match construct(ctx, *feature, ("construction point", "point"))? {
            ConstructGeom::Point(p) => Ok(*p),
            _ => Err(bad(format!("`{}` is not a point", ctx.doc.feature_label(feature.0)))),
        },
        GeoRef::SketchPoint { sketch, point } => {
            sketch_point_position(ctx.st, *sketch, point).ok_or_else(|| DocError::Unknown(format!("sketch point `{point}`")))
        }
        // A round edge or face: its centre.
        GeoRef::Edge { .. } | GeoRef::Face { .. } | GeoRef::SketchCurve { .. } => centre(ctx, g),
        GeoRef::Snap { of, kind, at, end } => snap_point(ctx.st, of, *kind, *at, *end).or_else(|_| snap_point_ctx(ctx, of, *kind, *at)),
        GeoRef::Datum { datum } => match resolve_datum_in(ctx.doc, datum, ctx.component)? {
            ConstructGeom::Point(p) => Ok(p),
            _ => Err(bad("the datum is not a point (pick the O of a component)")),
        },
        _ => Err(bad("pick a point, vertex or sketch point")),
    }
}

/// The centres of the circular edges that end a cylinder or cone face, from its B-rep (low, high
/// along its axis), if it is one.
fn face_axis_ends(st: &ModelState, of: &GeoRef) -> Option<Vec<Vec3>> {
    let GeoRef::Face { at, name, body } = of else { return None };
    let (b, fi, _) = face_of(st, *at, name, body).ok()?;
    let (origin, axis) = match kernel::face_surface(&b.body, fi) {
        Some(FaceSurface::Cylinder { origin, axis, .. }) => (origin, axis),
        Some(FaceSurface::Cone { apex, axis, .. }) => (apex, axis),
        _ => return None,
    };
    let tol = 1e-6 * (1.0 + b.body.size());
    let mut ends: Vec<(f64, Vec3)> = kernel::face_edge_indices(&b.body, fi)
        .into_iter()
        .filter_map(|e| kernel::edge_circle(&b.body, e))
        .filter(|c| (c.center - origin).cross(axis).len() <= tol)
        .map(|c| ((c.center - origin).dot(axis), c.center))
        .collect();
    ends.sort_by(|p, q| p.0.total_cmp(&q.0));
    ends.dedup_by(|p, q| (p.0 - q.0).abs() <= tol);
    match ends.as_slice() {
        [] => None,
        [one] => Some(vec![one.1]),
        [lo, .., hi] => Some(vec![lo.1, hi.1]),
    }
}

/// The centres of the circular edges that bound a face (holes, circular bosses, rounded corners),
/// if it has any.
fn face_circular_centres(st: &ModelState, of: &GeoRef) -> Option<Vec<Vec3>> {
    let GeoRef::Face { at, name, body } = of else { return None };
    let (b, fi, _) = face_of(st, *at, name, body).ok()?;
    if b.body.is_mesh() {
        return None;
    }
    let tol = 1e-6 * (1.0 + b.body.size());
    let centres: Vec<Vec3> =
        kernel::face_edge_indices(&b.body, fi).into_iter().filter_map(|e| kernel::edge_circle(&b.body, e)).map(|c| c.center).collect();
    let mut unique = Vec::new();
    for c in centres {
        if !unique.iter().any(|p: &Vec3| p.dist(c) <= tol) {
            unique.push(c);
        }
    }
    if unique.is_empty() { None } else { Some(unique) }
}

/// The middles of the edges bounding a face.
fn face_edge_middles(st: &ModelState, of: &GeoRef) -> Option<Vec<Vec3>> {
    let GeoRef::Face { at, name, body } = of else { return None };
    let (b, fi, _) = face_of(st, *at, name, body).ok()?;
    if b.body.is_mesh() {
        return None;
    }
    let tol = 1e-6 * (1.0 + b.body.size());
    let mut middles = Vec::new();
    for e in kernel::face_edge_indices(&b.body, fi) {
        if b.body.topology().edge_vertices(e).is_some_and(|[start, end]| start == end) {
            continue;
        }
        let edge = b.body.edge_exact(e);
        let mid = kernel::edge_path(&b.body, e).ok().and_then(|segs| kernel::along_path(&segs, 0.5).ok().map(|(p, _)| p)).or_else(|| {
            let ed = edge?;
            let c = solidcraft_kernel::record_eval().curve(ed.parameters()).ok()?;
            let [t0, t1] = ed.interval;
            c.point((t0 + t1) * 0.5)
        });
        if let Some(p) = mid
            && !middles.iter().any(|q: &Vec3| q.dist(p) <= tol)
        {
            middles.push(p);
        }
    }
    if middles.is_empty() { None } else { Some(middles) }
}

/// The one of `found` nearest `at`.
fn nearest(found: Vec<Vec3>, at: Vec3) -> Option<(usize, Vec3)> {
    found.into_iter().enumerate().filter(|(_, p)| p.is_finite()).min_by(|(_, p), (_, q)| p.dist(at).total_cmp(&q.dist(at)))
}

/// The middle of the flat face `of`, from its exact outline ([`crate::face_anchor::face_centroid`]).
fn flat_face_centre(st: &ModelState, of: &GeoRef) -> Result<Vec3> {
    let GeoRef::Face { at, name, body } = of else { return Err(bad(NO_MIDDLE)) };
    let (b, fi, _) = face_of(st, *at, name, body)?;
    if b.body.planar_face(fi).is_none() {
        return Err(bad(NO_MIDDLE));
    }
    crate::face_anchor::face_centroid(b, &[fi]).ok_or_else(|| bad("the middle of the face can't be measured: pick a point"))
}

/// Why a point is needed where none is picked ([`flat_face_centre`]).
const NO_MIDDLE: &str = "only a flat face of a body has a middle: pick the point";

/// A snap point found from the model alone: a cylinder's or cone's end centre (the `end` one,
/// else the one nearest `at`), a face's circular edge centre, or a face's edge middle.
fn snap_point(st: &ModelState, of: &GeoRef, kind: SnapAt, at: Vec3, end: Option<usize>) -> Result<Vec3> {
    match (kind, of) {
        (SnapAt::Centre, GeoRef::Face { at: face_at, name, body }) => {
            if let Some(ends) = face_axis_ends(st, of) {
                return match end {
                    Some(i) => ends.get(i).copied(),
                    None => nearest(ends, at).map(|(_, p)| p),
                }
                .ok_or_else(|| bad("the snap point is gone"));
            }
            if let Ok((b, fi, _)) = face_of(st, *face_at, name, body)
                // A lemon (a turned barrel's side, #34092) snaps to its end circles, as before it
                // was read as a torus.
                && let Some(FaceSurface::Sphere { center, .. } | FaceSurface::Torus { center, .. }) = kernel::face_surface(&b.body, fi).filter(|s| !s.is_lemon())
            {
                return Ok(center);
            }
            if let Some(centres) = face_circular_centres(st, of) {
                return match end {
                    Some(i) => centres.get(i).copied(),
                    None => nearest(centres, at).map(|(_, p)| p),
                }
                .ok_or_else(|| bad("the snap point is gone"));
            }
            Err(bad("the face is not a cylinder, cone, sphere or torus, and has no circular edges"))
        }
        (SnapAt::FaceCentre, GeoRef::Face { .. }) => flat_face_centre(st, of),
        (SnapAt::Middle, GeoRef::Face { .. }) => {
            let middles = face_edge_middles(st, of).ok_or_else(|| bad("the face has no edges"))?;
            match end {
                Some(i) => middles.get(i).copied(),
                None => nearest(middles, at).map(|(_, p)| p),
            }
            .ok_or_else(|| bad("the snap point is gone"))
        }
        _ => Err(bad("not a face's snap point")),
    }
}

/// A snap point of an edge or sketch curve (its middle or centre), or a sphere's or torus's centre.
fn snap_point_ctx(ctx: &Ctx, of: &GeoRef, kind: SnapAt, at: Vec3) -> Result<Vec3> {
    let found: Vec<Vec3> = match (kind, of) {
        (SnapAt::Middle, GeoRef::Edge { .. } | GeoRef::SketchCurve { .. }) => {
            vec![along(ctx, of, 0.5, false)?.0]
        }
        (SnapAt::Middle, GeoRef::Face { .. }) => face_edge_middles(ctx.st, of).ok_or_else(|| bad("the face has no edges"))?,
        (SnapAt::Centre, GeoRef::Face { .. }) => {
            if let Ok(c) = centre(ctx, of) {
                vec![c]
            } else if let Some(centres) = face_circular_centres(ctx.st, of) {
                centres
            } else {
                vec![centre(ctx, of)?]
            }
        }
        (SnapAt::Centre, GeoRef::Edge { .. } | GeoRef::SketchCurve { .. }) => vec![centre(ctx, of)?],
        (SnapAt::FaceCentre, GeoRef::Face { .. }) => vec![flat_face_centre(ctx.st, of)?],
        _ => return Err(bad("a snap point is on an edge, a face or a sketch curve")),
    };
    nearest(found, at).map(|(_, p)| p).ok_or_else(|| bad("the snap point is gone"))
}

/// Resolve a planar point or a drawn 3D wire's `wire:index` node in the evaluated state's frame.
/// Wire coordinates have already been placed; applying the sketch plane again would move them twice.
pub fn sketch_point_position(st: &ModelState, sketch: u64, point: &str) -> Option<Vec3> {
    let ss = st.sketch(sketch)?;
    if let Some(p) = ss.sketch.point_index(point).and_then(|i| ss.sketch.point(i)) {
        return Some(ss.plane.to_world(p));
    }
    if let Some(w) = ss.sketch.wire_index(point).and_then(|i| ss.sketch.wires.get(i))
        && w.pts.len() == 1
    {
        return w.pts.first().copied();
    }
    let (wire, index) = point.rsplit_once(':')?;
    let index = index.parse::<usize>().ok()?;
    let wire = ss.sketch.wires.get(ss.sketch.wire_index(wire)?)?;
    if let Some(p) = wire.fit.get(index).copied() {
        return Some(p);
    }
    (index == 0 && wire.pts.len() == 1).then(|| wire.pts.first().copied()).flatten()
}

/// The point a Scale grows its bodies about, from its pick as the model is now: a flat face's
/// middle, a hole's or shaft's round end nearest the pick (a round edge's centre), else the point
/// [`point`] finds. A named face or edge that is gone fails, asking for it to be picked again.
pub(crate) fn scale_point(ctx: &Ctx, g: &GeoRef) -> Result<Vec3> {
    match g {
        GeoRef::Face { at, name, body } => {
            let (b, fi, p) = face_of(ctx.st, *at, name, body)?;
            if let Some(c) = kernel::cylinder_face_at(&b.body, p) {
                let s = solidcraft_kernel::affine::distance_along(c.axis_point.into(), c.axis.vec().into(), p.into());
                let end = if (s - c.start).abs() <= (c.end - s).abs() { c.start } else { c.end };
                return Ok(c.axis_point + c.axis * end);
            }
            let tol = (b.body.size() * 2e-3).max(1e-3);
            let f = b.body.faces(tol).ok().and_then(|fs| fs.into_iter().find(|f| f.index == fi));
            match f {
                Some(f) if f.plane_normal.is_some() && f.centroid.is_finite() => Ok(f.centroid),
                _ => Err(bad("this face has no centre to scale about: pick a flat or round face, a vertex or a point")),
            }
        }
        _ => point(ctx, g),
    }
}

/// An edge of the model as a line: along a straight edge, or through the centre of a circular
/// edge along its normal. The edge's curve decides which.
pub fn line_of_edge(body: &ModelBody, index: usize) -> Result<(Vec3, Vec3)> {
    match kernel::datum::edge_line(&body.body, index) {
        Err(kernel::KernelError::Datum(DatumRefusal::NotStraight { .. })) => {
            kernel::datum::edge_circle(&body.body, index).map(|(c, axis, _)| (c, axis)).map_err(|e| worded(Asked::ModelLine, e))
        }
        other => other.map_err(|e| worded(Asked::ModelLine, e)),
    }
}

fn model_line(st: &ModelState, g: &GeoRef) -> Result<(Vec3, Vec3)> {
    match g {
        GeoRef::Edge { at, name } => {
            let (b, i) = supporting_edge(st, *at, name)?;
            line_of_edge(b, i)
        }
        GeoRef::Face { at, name, body } => {
            let (b, fi) = if let Some(name) = name {
                let hit = crate::name_lookup::locate_axis_face(st, body.as_ref().map(|b| b.0.as_str()), name, *at)
                    .ok_or_else(|| DocError::reselect(name))?;
                let body = st.bodies.get(hit.body).ok_or_else(|| DocError::reselect(name))?;
                (body, hit.face)
            } else {
                let (body, face, _) = face_of(st, *at, name, body)?;
                (body, face)
            };
            line_of_face(b, fi)
        }
        _ => Err(bad(MODEL_AXIS_REFS)),
    }
}

/// The axis of the round face `face` of `body`.
fn line_of_face(body: &ModelBody, face: usize) -> Result<(Vec3, Vec3)> {
    // A lemon (a turned barrel's side, #34092) is refused, as before it was read as a torus.
    match kernel::face_surface(&body.body, face).filter(|s| !s.is_lemon()) {
        Some(s) => kernel::datum::surface_axis(s).map_err(|e| worded(Asked::FaceAxis, e)),
        None => Err(bad("the face is not a cylinder, cone or torus")),
    }
}

/// A flat face that meets the straight body edge `g` picks, as its body's name, its index and a
/// point inside it: what a plane at an angle about the edge is measured from when no reference
/// plane is given (#20233). A flat face along a straight edge holds the edge's direction, so the
/// plane goes through the edge. The first such face in the body's face order; `None` when there
/// is none, when the edge is not straight (a circular edge's flat cap is square to its axis) or
/// when `g` is not a body edge.
pub fn flat_face_at_edge(st: &ModelState, g: &GeoRef) -> Result<Option<(String, usize, Vec3)>> {
    let GeoRef::Edge { at, name } = g else { return Ok(None) };
    let (b, edge, points) = edge_pick(st, *at, name)?;
    if b.body.is_mesh() || points.len() != 2 || kernel::edge_circle(&b.body, edge).is_some() {
        return Ok(None);
    }
    let mid = (points[0] + points[1]) * 0.5;
    let tol = (b.body.size() * 1e-3).max(1e-3);
    let Ok(lines) = b.body.edge_polylines(tol) else { return Ok(None) };
    let topology = b.body.topology();
    if topology.edge_uses(edge).is_none() {
        return Ok(None);
    }
    let mut faces = topology.edge_faces(edge);
    faces.sort_unstable();
    for face in faces {
        if !matches!(kernel::face_surface(&b.body, face), Some(FaceSurface::Plane { .. })) {
            continue;
        }
        // A point a little way from the edge's middle towards the middle of another edge of the
        // face, kept only when it lies on the face, so the pick is inside the face and not on the
        // edge it shares with its neighbour.
        for other in kernel::face_edge_indices(&b.body, face) {
            let Some(q) = lines.get(other).filter(|_| other != edge).and_then(|l| l.get(l.len() / 2)) else { continue };
            let p = mid + (*q - mid) * 1e-3;
            if let Ok(Some(nearest)) = kernel::point_closest(p, &b.body, kernel::Members::Faces(&[face]))
                && nearest.to.dist(p) < tol * 1e-3
                && nearest.to.dist(mid) > tol * 1e-6
            {
                return Ok(Some((b.name.clone(), face, nearest.to)));
            }
        }
    }
    Ok(None)
}

/// What [`model_axis`] says about a reference that is neither an edge nor a face.
pub const MODEL_AXIS_REFS: &str = "pick a straight or circular edge, or a cylinder, cone or torus face";

/// The axis a feature turns about when an edge or face of the model is picked for it (a revolve,
/// a circular pattern, a plane at an angle), as [`model_line`] finds it. The direction is
/// oriented the same way however the edge or surface runs (its largest component positive), so
/// the feature keeps its turn when an edit rebuilds the edge reversed.
pub fn model_axis(st: &ModelState, g: &GeoRef) -> Result<(Vec3, Vec3)> {
    oriented_axis(model_line(st, g)?)
}

/// Coil's model axis. Keep the index of a named edge even when its pick is on a shared vertex.
/// A flat end face starts the coil at its centre, growing along its outward normal
/// ([`coil_end_face`]); other faces and edges give their axis as [`model_axis`] does.
pub fn coil_model_axis(st: &ModelState, geo: &GeoRef) -> Result<(Vec3, Vec3)> {
    if let GeoRef::Face { at, name, body } = geo
        && let Some((centre, normal, _)) = coil_end_face_on(st, *at, name, body)?
    {
        return Ok((centre, normal));
    }
    let GeoRef::Edge { at, name: Some(name) } = geo else { return model_axis(st, geo) };
    let (body, hit) = named_line_edge(st, *at, name).ok_or_else(|| DocError::reselect(name))?;
    oriented_axis(line_of_edge(body, hit.edge)?)
}

/// A Coil started on a flat face: the face's centre, its outward normal and the diameter of the
/// largest whole circle among its edges (a cylinder's end, a boss's top). The centre is that
/// circle's centre, or the face's area centroid when no edge of it is a whole circle. `None` when
/// the face is not flat.
pub fn coil_end_face(st: &ModelState, at: Vec3, name: &Option<String>) -> Result<Option<(Vec3, Vec3, Option<f64>)>> {
    coil_end_face_on(st, at, name, &None)
}

/// [`coil_end_face`] of a face reference that names the body it was picked on ([`GeoRef::Face`]).
fn coil_end_face_on(st: &ModelState, at: Vec3, name: &Option<String>, body: &Option<crate::BodyName>) -> Result<Option<(Vec3, Vec3, Option<f64>)>> {
    let (b, fi, _) = face_of(st, at, name, body)?;
    let Some(FaceSurface::Plane { normal, .. }) = kernel::face_surface(&b.body, fi) else { return Ok(None) };
    let circle = kernel::face_edge_indices(&b.body, fi)
        .into_iter()
        .filter_map(|edge| kernel::edge_circle(&b.body, edge))
        .filter(|c| c.angle >= std::f64::consts::TAU - 1e-9 && c.radius > 0.0 && c.center.is_finite())
        .max_by(|a, b| a.radius.total_cmp(&b.radius));
    let centre = match circle {
        Some(c) => c.center,
        None => {
            let tol = (b.body.size() * 2e-3).max(1e-3);
            let faces = b.body.faces(tol).map_err(|e| bad(format!("the face has no centre: {e}")))?;
            faces
                .into_iter()
                .find(|f| f.index == fi && f.area > 0.0 && f.centroid.is_finite())
                .map(|f| f.centroid)
                .ok_or_else(|| bad("the face has no centre"))?
        }
    };
    Ok(Some((centre, *normal, circle.map(|c| 2.0 * c.radius))))
}

/// The diameter a Coil's picked edge or face gives it when the coil has no `diameter` of its own:
/// a circular edge's, a cylinder face's, or a flat end face's largest whole circle
/// ([`coil_end_face`]). `None` for any other pick.
pub fn coil_model_diameter(st: &ModelState, geo: &GeoRef) -> Result<Option<f64>> {
    match geo {
        GeoRef::Edge { at, name: Some(name) } => {
            let (body, hit) = named_line_edge(st, *at, name).ok_or_else(|| DocError::reselect(name))?;
            Ok(kernel::edge_circle(&body.body, hit.edge).map(|c| 2.0 * c.radius))
        }
        GeoRef::Edge { at, name } => {
            let (b, i, _) = edge_pick(st, *at, name)?;
            Ok(kernel::edge_circle(&b.body, i).map(|c| 2.0 * c.radius))
        }
        GeoRef::Face { at, name, body } => {
            if let Some((_, _, d)) = coil_end_face_on(st, *at, name, body)? {
                return Ok(d);
            }
            let (b, fi, _) = face_of(st, *at, name, body)?;
            Ok(match kernel::face_surface(&b.body, fi) {
                Some(FaceSurface::Cylinder { radius, .. }) => Some(2.0 * radius),
                _ => None,
            })
        }
        _ => Ok(None),
    }
}

/// [`coil_model_diameter`] for an edge picked on a placed component (its size is the same in
/// any placement).
pub fn coil_placed_edge_diameter(doc: &Document, st: &ModelState, geo: &GeoRef) -> Result<Option<f64>> {
    let GeoRef::PlacedEdge { body, path, at, name, .. } = geo else { return Ok(None) };
    let (body, _, hit) = placed_edge(doc, st, body.as_ref(), path, *at, name)?;
    Ok(kernel::edge_circle(&body.body, hit.edge).map(|c| 2.0 * c.radius))
}

fn oriented_axis((origin, direction): (Vec3, Vec3)) -> Result<(Vec3, Vec3)> {
    let direction = solidcraft_kernel::affine::unit_axis_direction(direction.into(), solidcraft_geom::EPS)
        .filter(|_| origin.is_finite())
        .ok_or_else(|| bad("the axis has no direction"))?;
    Ok((origin, direction.into()))
}

/// [`model_axis`] for references that may name a component's origin datum: the datum is placed
/// through the document's placements ([`resolve_datum_in`], as the component `component` sees
/// it), the rest as [`model_axis`] finds it in the model state. `None` for a datum asks for an
/// evaluation.
pub fn model_axis_in(doc: Option<&Document>, st: &ModelState, g: &GeoRef, component: u64) -> Result<(Vec3, Vec3)> {
    match g {
        GeoRef::Datum { datum } => {
            let doc = doc.ok_or_else(|| bad("this axis is built from a component's origin: evaluate first"))?;
            match resolve_datum_in(doc, datum, component)? {
                ConstructGeom::Axis { origin, dir } => Ok((origin, dir)),
                _ => Err(bad("the datum is not an axis (pick the X, Y or Z of a component)")),
            }
        }
        GeoRef::PlacedEdge { body, path, author_path, at, name } => {
            let doc = doc.ok_or_else(|| bad("resolve the edge through its occurrence"))?;
            let (body, frame, hit) = placed_edge(doc, st, body.as_ref(), path, *at, name)?;
            let (origin, direction) = line_of_edge(body, hit.edge)?;
            let author = if author_path.is_empty() {
                doc.component_transform(component)
            } else {
                doc.path_transform(component, author_path).ok_or_else(|| DocError::reselect(name.as_str()))?
            };
            let inverse = solidcraft_kernel::affine::inverse(&author).map_err(|_| bad("the feature's component frame is invalid"))?;
            let (origin, direction) = solidcraft_kernel::affine::placed_axis(&frame, &inverse, origin.into(), direction.into())
                .map_err(|_| bad("the axis has no direction"))?;
            Ok((origin.into(), direction.into()))
        }
        // A construction axis: where it is on each evaluation, so what turns about it follows it.
        GeoRef::Axis { feature } => crate::eval::construction_axis_in(doc, st, *feature, component),
        // A sketch line as it is drawn now, oriented as a model edge is (#17274).
        GeoRef::SketchCurve { sketch, curve } => sketch_line(st, *sketch, curve).map(|(o, d)| (o, canonical_dir(d))),
        _ => model_axis(st, g),
    }
}

/// The line a measurement is taken about, now: [`model_axis_in`] at the top of the design, except
/// that a plain edge or face pick is the edge or face the point lies on (within
/// [`crate::name_lookup::pick_reach`], on its exact curve or trimmed surface). A feature takes the
/// edge nearest its pick; a measurement whose edge is gone says so, rather than give the value
/// about a neighbour. An edge or face kept by its name that several bodies have (a part placed
/// twice) is the one the point lies on and is nearest to, on its exact curve or trimmed surface too.
/// Where the point lies on none, the body with the pick is taken only if it can't be another placement
/// that got its name ([`name_may_have_passed`]).
pub fn measured_axis(doc: &Document, st: &ModelState, g: &GeoRef) -> Result<(Vec3, Vec3)> {
    let at = match g {
        GeoRef::Edge { at, name: None } => at,
        GeoRef::Edge { at, name: Some(name) } => return measured_named_edge(doc, st, *at, name),
        GeoRef::Face { at, name: None, .. } => return measured_face_axis(st, *at),
        GeoRef::Face { at, name: Some(name), body } => {
            // As for a feature: on the body it was saved on, else on the one that has the face now. There
            // the point must lie on it, or it can be the face of another placement than the one picked.
            let on = body.as_ref().map(|b| b.0.as_str());
            let named = |on: Option<&str>| crate::name_lookup::named_face_at(st, on, name, *at);
            let lies_on = |body: &ModelBody, face: usize| {
                crate::name_lookup::face_distance(body, face, *at).is_some_and(|distance| distance <= crate::name_lookup::pick_reach(body))
            };
            if let Some((body, face)) = named(on) {
                if name_may_have_passed(doc, body) && !lies_on(body, face) {
                    return Err(DocError::reselect(name));
                }
                return oriented_axis(line_of_face(body, face)?);
            }
            // While its own body still has part of that face, another body is taken only for a face of that very
            // name: found by the point alone, it is another placement's, under the place its own was moved from.
            let owner = bodies(st).find(|b| on == Some(b.name.as_str()) && crate::name_lookup::has_part_of_face(b, name));
            let elsewhere = on.and_then(|_| named(None)).filter(|(b, _)| owner.is_none() || crate::name_lookup::body_has_exact_face_named(b, name));
            if let Some((body, face)) = elsewhere {
                if !lies_on(body, face) {
                    return Err(DocError::reselect(name));
                }
                return oriented_axis(line_of_face(body, face)?);
            }
            if let Some(owner) = owner {
                let located = || {
                    let hit = crate::name_lookup::locate_axis_face(st, on, name, *at)?;
                    st.bodies.get(hit.body).filter(|b| std::ptr::eq(*b, owner)).map(|b| (b, hit.face))
                };
                let (body, face) =
                    crate::name_lookup::recovered_axis_face_at(st, on, name, *at).or_else(located).ok_or_else(|| DocError::reselect(name))?;
                if name_may_have_passed(doc, body) && !lies_on(body, face) {
                    return Err(DocError::reselect(name));
                }
                return oriented_axis(line_of_face(body, face)?);
            }
            if crate::name_lookup::several_bodies_have_face(st, name) {
                return Err(DocError::reselect(name));
            }
            if let Some((body, face)) = crate::name_lookup::recovered_axis_face_at(st, None, name, *at) {
                return oriented_axis(line_of_face(body, face)?);
            }
            return model_axis_in(Some(doc), st, g, 0);
        }
        _ => return model_axis_in(Some(doc), st, g, 0),
    };
    let (body, edge) = bodies(st)
        .flat_map(|b| {
            let reach = crate::name_lookup::pick_reach(b);
            (0..b.body.topology().edge_count())
                .filter_map(move |edge| Some((b, edge, kernel::edge_distance(&b.body, edge, *at).ok().flatten().filter(|d| *d <= reach)?)))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(body, edge, _)| (body, edge))
        .ok_or_else(|| bad(format!("no edge at {at}")))?;
    oriented_axis(line_of_edge(body, edge)?)
}

/// [`measured_axis`] for an edge kept by its name. A feature's lookup reads every edge of the name
/// within its reach as holding the point, so it can't tell two placements that near apart
/// ([`on_picked_body`]).
fn measured_named_edge(doc: &Document, st: &ModelState, at: Vec3, name: &str) -> Result<(Vec3, Vec3)> {
    let found: Vec<(&ModelBody, usize, f64)> = bodies(st)
        .filter_map(|b| {
            let edge = crate::name_lookup::locate_supporting_edge(b, name, at).ok()?.edge;
            Some((b, edge, kernel::edge_distance(&b.body, edge, at).ok().flatten().unwrap_or(f64::INFINITY)))
        })
        .collect();
    let (body, edge) = on_picked_body(doc, found).ok_or_else(|| DocError::reselect(name))?;
    oriented_axis(line_of_edge(body, edge)?)
}

/// Of the bodies that have a saved edge or vertex, each with it and how far the pick is from it, the
/// one that was picked. The only one has it wherever the pick is now, unless it can be another
/// placement than the one picked ([`name_may_have_passed`]). Of several it is the nearest, within
/// [`crate::name_lookup::pick_reach`]: a pick on none of them was on a placement that is gone.
fn on_picked_body<'a, T>(doc: &Document, found: Vec<(&'a ModelBody, T, f64)>) -> Option<(&'a ModelBody, T)> {
    let several = found.len() > 1;
    found
        .into_iter()
        .filter(|(b, _, distance)| *distance <= crate::name_lookup::pick_reach(b) || !(several || name_may_have_passed(doc, b)))
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(b, what, _)| (b, what))
}

/// Whether body `b` can have got its name from another placement of its part since a pick was saved
/// ([`Document::world_name_may_have_passed`]). A pick that is not on `b` was then made on a placement that
/// is gone, or `b` was moved or changed since: what is saved doesn't tell which, and a measurement never
/// guesses.
fn name_may_have_passed(doc: &Document, b: &ModelBody) -> bool {
    doc.world_name_may_have_passed(&b.name, b.definition_name(), doc.model_body_component(b))
}

/// [`measured_axis`] for a plain face pick: the nearest face, each measured to as it is trimmed
/// (`Query::faces_at` gives the distance to the surface a face lies in).
fn measured_face_axis(st: &ModelState, at: Vec3) -> Result<(Vec3, Vec3)> {
    let (body, face) = bodies(st)
        .flat_map(|b| {
            let reach = crate::name_lookup::pick_reach(b);
            let faces = kernel::query::Query::of(&b.body).faces_at(at, reach);
            faces.into_iter().filter_map(move |(_, face)| {
                crate::name_lookup::face_distance(b, face, at).filter(|distance| *distance <= reach).map(|distance| (b, face, distance))
            })
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(body, face, _)| (body, face))
        .ok_or_else(|| bad(mesh_pick_refusal(st, at).unwrap_or_else(|| format!("no face at {at}"))))?;
    oriented_axis(line_of_face(body, face)?)
}

/// The vertex a measurement is taken about, now: where the edges named `edges` meet on one body (a
/// part placed twice has them twice: the placement whose vertex `at` lies on), or without names
/// the vertex `at` lies on (within [`crate::name_lookup::pick_reach`]). Never another one
/// near it, which a feature's vertex falls back to: a measurement whose vertex is gone says so.
/// The edges meet to the body's own tolerance, however far from the origin the body is placed.
pub fn measured_vertex(doc: &Document, st: &ModelState, at: Vec3, edges: Option<&[String]>) -> Result<Vec3> {
    if let Some(names) = edges {
        let found: Vec<(&ModelBody, Vec3, f64)> = bodies(st)
            .filter_map(|b| {
                let vertex = named_vertex_of(std::iter::once(b), at, names, |_| crate::name_lookup::on_tolerance(b), corner_edge)?;
                Some((b, vertex, vertex.dist(at)))
            })
            .collect();
        return on_picked_body(doc, found).map(|(_, vertex)| vertex).ok_or_else(|| DocError::reselect(names.join(", ")));
    }
    bodies(st)
        .flat_map(|b| {
            let reach = crate::name_lookup::pick_reach(b);
            (0..b.body.topology().vertex_count()).filter_map(|v| b.body.vertex_point(v)).filter(move |p| p.dist(at) <= reach)
        })
        .min_by(|p, q| p.dist(at).total_cmp(&q.dist(at)))
        .ok_or_else(|| bad(format!("no vertex at {at}")))
}

/// [`model_axis_in`] for a plane turned about `g`: a sketch line runs the way it is drawn, or the
/// other way, as `along_line` says ([`PlaneRef::AtAngle`]).
pub(crate) fn turning_axis_in(doc: &Document, st: &ModelState, g: &GeoRef, component: u64, along_line: Option<bool>) -> Result<(Vec3, Vec3)> {
    match (g, along_line) {
        (GeoRef::SketchCurve { sketch, curve }, Some(along)) => sketch_line(st, *sketch, curve).map(|(o, d)| (o, if along { d } else { -d })),
        _ => model_axis_in(Some(doc), st, g, component),
    }
}

/// Whether [`model_axis_in`] gives the sketch line `g` the way it is drawn, in the frame that
/// `into` maps the state's coordinates into (`None`: the state's own): what a plane made now
/// keeps as its `along_line` ([`PlaneRef::AtAngle`]). `None` for any other reference.
pub fn runs_along_line(st: &ModelState, g: &GeoRef, into: Option<&crate::Mat>) -> Result<Option<bool>> {
    let GeoRef::SketchCurve { sketch, curve } = g else { return Ok(None) };
    let (_, drawn) = sketch_line(st, *sketch, curve)?;
    let drawn = into.map_or(drawn, |m| crate::assembly::apply_vector(m, drawn));
    // It gives the direction as it is, or reversed.
    Ok(Some(canonical_dir(drawn) == drawn))
}

/// What a plane through the sketch line `line` alone is square to at 0 degrees (#17274): the plane
/// its sketch lies on, found again on each evaluation. A 3D sketch line has no such plane.
pub fn sketch_line_plane(st: &ModelState, line: &GeoRef) -> Result<GeoRef> {
    let GeoRef::SketchCurve { sketch, curve } = line else { return Err(bad("pick a sketch line")) };
    let ss = st.sketch(*sketch).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?;
    if ss.sketch.wires.iter().any(|w| w.id == *curve) {
        return Err(bad("a 3D sketch line has no sketch plane: pick a line of a 2D sketch"));
    }
    Ok(GeoRef::SketchPlane { sketch: *sketch })
}

/// `d` or `-d`, whichever has its largest component (the first of equal ones) positive: how
/// [`model_axis`] orients an axis, for a preview of one to point the same way.
pub fn canonical_dir(d: Vec3) -> Vec3 {
    solidcraft_kernel::affine::canonical_axis_direction(d.into()).into()
}

/// The direction of a straight line a feature is turned parallel to: a straight model edge, a
/// sketch line, a world, construction or component origin axis. Not a round edge or face (whose
/// axis [`model_axis`] would give).
pub fn straight_direction(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, g: &GeoRef) -> Result<Vec3> {
    straight_line(doc, vals, st, g).map(|(_, d)| d)
}

/// [`straight_direction`], with a point on the line.
pub fn straight_line(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, g: &GeoRef) -> Result<(Vec3, Vec3)> {
    let ctx = Ctx { doc, vals, st, depth: 0, component: 0, found: Default::default() };
    let (p, d) = match g {
        GeoRef::Edge { at, name } => {
            let (b, i) = supporting_edge(st, *at, name)?;
            kernel::datum::edge_line(&b.body, i).map_err(|e| worded(Asked::AxisEdge, e))?
        }
        GeoRef::Face { .. } => return Err(bad("pick a straight edge, line or axis")),
        _ => line(&ctx, g)?,
    };
    d.normalized().filter(|d| d.is_finite() && p.is_finite()).map(|d| (p, d)).ok_or_else(|| bad("the line has no direction"))
}

/// A reference as a line (origin, unit direction).
pub(crate) fn line(ctx: &Ctx, g: &GeoRef) -> Result<(Vec3, Vec3)> {
    match g {
        GeoRef::Datum { datum } => match resolve_datum_in(ctx.doc, datum, ctx.component)? {
            ConstructGeom::Axis { origin, dir } => Ok((origin, dir)),
            _ => Err(bad("the datum is not an axis (pick the X, Y or Z of a component)")),
        },
        GeoRef::Edge { .. } | GeoRef::Face { .. } => model_line(ctx.st, g),
        GeoRef::SketchCurve { sketch, curve } => sketch_line(ctx.st, *sketch, curve),
        GeoRef::World { axis } => {
            let d = match axis.to_ascii_uppercase().as_str() {
                "X" => Vec3::X,
                "Y" => Vec3::Y,
                "Z" => Vec3::Z,
                _ => return Err(DocError::Unknown(format!("axis `{axis}`"))),
            };
            Ok((Vec3::ZERO, d))
        }
        GeoRef::Axis { feature } => match construct(ctx, *feature, ("construction axis", "axis"))? {
            ConstructGeom::Axis { origin, dir } => Ok((*origin, *dir)),
            _ => Err(bad(format!("`{}` is not an axis", ctx.doc.feature_label(feature.0)))),
        },
        _ => Err(bad("pick an edge, line or axis")),
    }
}

/// The plane of a verified planar B-rep face at `at` (rejects curved faces and mesh bodies).
pub fn planar_face_plane(st: &ModelState, at: Vec3) -> Result<Plane> {
    let (b, fi, _) = face_of(st, at, &None, &None)?;
    match kernel::face_surface(&b.body, fi) {
        Some(FaceSurface::Plane { normal, point }) => Plane::from_normal(point, normal).ok_or_else(|| bad("degenerate face")),
        _ => Err(bad("the face is not planar")),
    }
}

/// A reference as a plane.
pub(crate) fn plane(ctx: &Ctx, g: &GeoRef) -> Result<Plane> {
    match g {
        GeoRef::Plane { plane } => ctx.doc.resolve_plane_in(ctx.vals, plane, ctx.depth + 1, ctx.component, Some(ctx.st)),
        GeoRef::Face { at, name, body } => {
            let (b, fi, q) = face_of(ctx.st, *at, name, body).or_else(|refused| same_plane_of(ctx.st, *at, name).ok_or(refused))?;
            match kernel::face_surface(&b.body, fi) {
                Some(FaceSurface::Plane { normal, point }) => {
                    let o = q - normal * (q - point).dot(normal);
                    Plane::from_normal(o, normal).ok_or_else(|| bad("degenerate face"))
                }
                _ => Err(bad("the face is not planar")),
            }
        }
        GeoRef::Datum { datum } => match resolve_datum_in(ctx.doc, datum, ctx.component)? {
            ConstructGeom::Plane(p) => Ok(p),
            _ => Err(bad("the datum is not a plane (pick the XY, XZ or YZ of a component)")),
        },
        GeoRef::SketchPlane { sketch } => ctx.st.sketch(*sketch).map(|ss| ss.plane).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}"))),
        _ => Err(bad("pick a plane or planar face")),
    }
}

/// Where a To / From Object reference ([`crate::ObjectRef`]) is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObjectAt {
    /// A construction point, a sketch point or the origin.
    Point(Vec3),
    /// An origin or construction plane.
    Plane(Plane),
}

/// [`ObjectAt`] of `r` in the model `ctx.st`. A construction plane or a sketch later in the
/// timeline is refused: it would be read as it is defined, and moving it would not rebuild the
/// extrude. One that was deleted is refused as deleted, by the name it had
/// ([`Document::deleted_reference`]): no move in the timeline brings it back.
pub(crate) fn object_at(ctx: &Ctx, r: &crate::ObjectRef) -> Result<ObjectAt> {
    use crate::walk::Walk;
    let mut later = None;
    r.walk_refs(&mut |item| {
        // A deleted feature is not later: finding it below refuses it as deleted.
        if let crate::feature_refs::Ref::Feature(id) = item
            && later.is_none()
            && !ctx.st.construct.iter().any(|c| c.feature == id.0)
            && ctx.doc.deleted_feature_name(id.0).is_none()
        {
            later = Some(id.0);
        }
    });
    if let Some(id) = later {
        let name = ctx.doc.feature(id).map_or_else(|| id.to_string(), |f| f.name.clone());
        return Err(bad(format!("`{name}` must come before the feature that uses it in the timeline")));
    }
    match &r.0 {
        // A construction plane of another component, where that component puts it (#11734).
        GeoRef::Plane { plane } => {
            let plane = crate::eval::construction_planes_in_frame(ctx.doc, ctx.st, ctx.component, plane)?;
            Ok(ObjectAt::Plane(ctx.doc.resolve_plane_in(ctx.vals, &plane, ctx.depth + 1, ctx.component, Some(ctx.st))?))
        }
        // A point of a sketch (#29553), where the sketch stands now: an evaluated sketch already
        // stands where its part puts it, as the profiles do, so the end follows the point and
        // its part.
        g @ GeoRef::SketchPoint { sketch, .. } => {
            // Gone, or not drawn yet where the timeline stands: refused, as a later plane is.
            if ctx.st.sketch(*sketch).is_none() {
                return Err(match ctx.doc.feature(*sketch) {
                    Some(f) => bad(format!("`{}` must come before the feature that uses it in the timeline", f.name)),
                    None => ctx
                        .doc
                        .deleted_reference(*sketch, "sketch", "point")
                        .unwrap_or_else(|| bad("the sketch of the picked point is no longer in the design: pick the point again")),
                });
            }
            Ok(ObjectAt::Point(point(ctx, g)?))
        }
        // A construction point of another component, where that component puts it, as for a plane.
        g @ GeoRef::ConstructPoint { feature } => {
            let p = point(ctx, g)?;
            let owner = construct_owner(ctx, feature.0);
            if owner == ctx.component || ctx.doc.occurrences.is_empty() {
                return Ok(ObjectAt::Point(p));
            }
            use solidcraft_kernel::affine;
            let inverse =
                affine::inverse(&ctx.doc.component_transform(ctx.component)).map_err(|_| bad("the feature's component frame is invalid"))?;
            let relative =
                affine::then(&ctx.doc.component_transform(owner), &inverse).map_err(|_| bad("the feature's component frame is invalid"))?;
            Ok(ObjectAt::Point(affine::apply_point(&relative, p.into()).into()))
        }
        GeoRef::Origin => Ok(ObjectAt::Point(point(ctx, &GeoRef::Origin)?)),
        _ => Err(bad("not supported yet: To / From Object on this reference; give a plane, a construction point or a sketch point")),
    }
}

/// [`object_at`] of `r` in the model `st` as evaluated (each sketch in its own component's
/// frame), for a feature in `component`. A sketch point is moved into `component`'s frame first,
/// as the evaluator reads it (#29553).
pub fn object_at_in(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, component: u64, r: &crate::ObjectRef) -> Result<ObjectAt> {
    if matches!(r.0, GeoRef::SketchPoint { .. }) {
        let st = &*crate::state_in_frame(doc, st, component)?;
        return object_at(&Ctx { doc, vals, st, depth: 0, component, found: Default::default() }, r);
    }
    object_at(&Ctx { doc, vals, st, depth: 0, component, found: Default::default() }, r)
}

/// The centre of the circle that is the whole outer edge of flat face `face`, whatever holes the
/// face has: one round edge, or its pieces where the circle is split. `None` for a face that is not
/// flat and for another outline, one only near a circle included.
fn round_outline_centre(body: &kernel::Body, face: usize) -> Option<Vec3> {
    let plane = body.planar_face(face)?;
    let tol = 1e-6 * (1.0 + body.size());
    body.face_pcurves(face).ok()?.iter().find_map(|edges| {
        let mut circles = edges.iter().map(|used| {
            let (centre, _, radius) = kernel::datum::edge_circle(body, usize::try_from(used.edge).ok()?).ok()?;
            Some((centre, (plane.to_local(centre), radius)))
        });
        let (centre, first) = circles.next()??;
        // A closed loop that stays on one circle goes all the way round it. Holes run the other way
        // round the face than its outer edge does.
        let round = circles.all(|c| c.is_some_and(|(_, circle)| kernel::affine::same_circle(first, circle, tol)));
        (round && crate::project::loop_area(edges).is_some_and(|area| area > 0.0)).then_some(centre)
    })
}

/// Where a construction point made from the one pick `g` stands: the centre of a flat round face,
/// such as the end of a cylinder (#36683), else what [`point`] reads. Only the point commands take
/// such a face: a plane or axis built from a flat face reads the face as a plane, and must not
/// find a point in it instead.
fn picked_centre(ctx: &Ctx, g: &GeoRef) -> Result<Vec3> {
    if let GeoRef::Face { at, name, body } = g {
        let (b, fi, _) = face_of(ctx.st, *at, name, body)?;
        if let Some(c) = round_outline_centre(&b.body, fi) {
            return Ok(c);
        }
    }
    point(ctx, g)
}

/// The centre of a round edge, sketch circle, sphere or torus.
fn centre(ctx: &Ctx, g: &GeoRef) -> Result<Vec3> {
    match g {
        GeoRef::Edge { at, name } => {
            let (b, i) = supporting_edge(ctx.st, *at, name)?;
            kernel::datum::edge_circle(&b.body, i).map(|(c, _, _)| c).map_err(|e| worded(Asked::CentreEdge, e))
        }
        GeoRef::SketchCurve { sketch, curve } => {
            let circles = sketch_curves(ctx.st, *sketch, curve)?
                .iter()
                .map(|(c, _)| kernel::datum::curve_circle(c))
                .collect::<kernel::Result<Vec<_>>>()
                .map_err(|e| match e {
                    kernel::KernelError::Datum(r) => {
                        bad(format!("sketch curve `{curve}` {}", words(Asked::CentreSketch, &r).unwrap_or_else(|| r.to_string())))
                    }
                    other => DocError::from(other),
                })?;
            // The pieces of one sketch curve lie on one circle: the first piece's centre.
            circles.first().map(|(c, _, _)| *c).ok_or_else(|| bad(format!("sketch curve `{curve}` has no length")))
        }
        GeoRef::Face { at, name, body } => {
            let (b, fi, _) = face_of(ctx.st, *at, name, body)?;
            // Flat on a plane, or on a spline surface that is flat (as an imported face can be).
            if b.body.planar_face(fi).is_some() {
                return Err(bad("a flat face gives no centre here: pick the round edge instead"));
            }
            // A lemon (a turned barrel's side, #34092) is refused, as before it was read as a torus.
            match kernel::face_surface(&b.body, fi).filter(|s| !s.is_lemon()) {
                Some(s) => kernel::datum::surface_centre(s).map_err(|e| worded(Asked::CentreFace, e)),
                None => Err(bad("the face is not a sphere or torus")),
            }
        }
        _ => Err(bad("pick a circular edge, a sphere or a torus")),
    }
}

/// The point a fraction `t` (0…1) of the way along a picked edge or sketch curve by arc length,
/// and the unit direction of travel there, exact on the curve itself. A picked edge runs from the
/// end its drawn polyline starts at.
fn along(ctx: &Ctx, g: &GeoRef, t: f64, chain: bool) -> Result<(Vec3, Vec3)> {
    path_at(&resolve_path(ctx, g, chain)?, t)
}

/// The points at `positions` (each 0…1) of the way along `path` (an edge, with `chain` its
/// tangent chain, or a sketch curve) in the model `st`, each with its position: the path
/// picked and walked once, as the saved plane or point reads it. For a caller that shows a
/// path, such as Plane Along Path's handle. A position the path refuses is left out.
pub fn along_path_points(doc: &Document, st: &ModelState, path: &GeoRef, chain: bool, positions: &[f64]) -> Result<Vec<(f64, Vec3)>> {
    let vals = BTreeMap::new();
    let ctx = Ctx { doc, vals: &vals, st, depth: 0, component: 0, found: Default::default() };
    let run = resolve_path(&ctx, path, chain)?;
    Ok(positions.iter().filter_map(|&t| path_at(&run, t).ok().map(|(p, _)| (t, p))).collect())
}

/// A path resolved once (its edge picked, its chain walked), to be read at any position.
enum PathRun<'a> {
    /// A picked edge, or with Tangent chain its whole chain: the body's edges in walking order.
    Edges { b: &'a ModelBody, pieces: Vec<ChainEdge> },
    /// Record curves read by length from the first's start: an intersection edge's drawn
    /// points, or sketch curves.
    Curves(Vec<(Curve, [f64; 2])>),
    /// A sketch curve with Tangent chain on: it and the curves of its sketch that continue it
    /// tangentially, in walking order, as a projected outline's curves are (#26900).
    SketchChain(Vec<ChainCurve>),
}

/// One sketch curve of a [`PathRun::SketchChain`] as it is walked: its record curves, whether
/// it runs against its own direction, and its exact length.
struct ChainCurve {
    curves: Vec<(Curve, [f64; 2])>,
    reversed: bool,
    length: f64,
}

/// A piece of a walked path, measured by its length.
trait Piece {
    fn length(&self) -> f64;
}

impl Piece for ChainEdge {
    fn length(&self) -> f64 {
        self.length
    }
}

impl Piece for ChainCurve {
    fn length(&self) -> f64 {
        self.length
    }
}

/// One edge of a path as it is walked: its index, whether it runs against its own direction,
/// and its exact length (only read when the path has more than one edge).
struct ChainEdge {
    edge: usize,
    reversed: bool,
    length: f64,
}

/// Resolve `g` as a path: pick its edge once and, with `chain`, walk the edge's tangent chain
/// once ([`path_at`] reads it at a position).
fn resolve_path<'a>(ctx: &Ctx<'a>, g: &GeoRef, chain: bool) -> Result<PathRun<'a>> {
    match g {
        GeoRef::Edge { at, name } => {
            let (b, i, pts) = edge_pick(ctx.st, *at, name)?;
            if b.body.edge_exact(i).is_some_and(|e| matches!(e.parameters(), Curve::SurfaceIntersection { .. })) {
                // An intersection edge has no exact curve: it runs along its drawn points.
                let last = pts.len().saturating_sub(1) as f64;
                let points = pts.iter().map(|p| (*p).into()).collect();
                return Ok(PathRun::Curves(vec![(Curve::Polyline { points }, [0.0, last])]));
            }
            let [first, ..] = pts.as_slice() else { return Err(bad("pick an edge or sketch curve as the path")) };
            // The drawn edge sets which way the path runs.
            let refused = |e: kernel::KernelError| worded(Asked::AlongPath { t: 0.0 }, e);
            let start = kernel::datum::point_along_edge(&b.body, i, 0.0).map_err(refused)?.0;
            let end = kernel::datum::point_along_edge(&b.body, i, 1.0).map_err(refused)?.0;
            let flip = end.dist(*first) < start.dist(*first);
            let found = if chain { chain_order(b, i)? } else { None };
            let (mut order, closed) = found.unwrap_or_else(|| (vec![(i, false)], false));
            if flip {
                order = order.into_iter().rev().map(|(e, r)| (e, !r)).collect();
                // A closed chain still starts on the picked edge, at the end it is drawn from.
                if closed && let Some(k) = order.iter().position(|&(e, _)| e == i) {
                    order.rotate_left(k);
                }
            }
            let pieces = if order.len() == 1 {
                order.into_iter().map(|(edge, reversed)| ChainEdge { edge, reversed, length: 0.0 }).collect()
            } else {
                let mut pieces = Vec::with_capacity(order.len());
                for (edge, reversed) in order {
                    let e = b.body.edge_exact(edge).ok_or_else(|| bad("an edge of the chain is gone"))?;
                    let length = kernel::curves::arc_length(e.parameters(), Some(e.interval))
                        .ok()
                        .filter(|l| l.is_finite() && *l >= 0.0)
                        .ok_or_else(|| bad("an edge of the chain has no length"))?;
                    pieces.push(ChainEdge { edge, reversed, length });
                }
                pieces
            };
            Ok(PathRun::Edges { b, pieces })
        }
        GeoRef::SketchCurve { sketch, curve } => {
            if chain && let Some(pieces) = sketch_chain(ctx.st, *sketch, curve)? {
                return Ok(PathRun::SketchChain(pieces.into_iter().map(|(_, piece)| piece).collect()));
            }
            Ok(PathRun::Curves(sketch_curves(ctx.st, *sketch, curve)?))
        }
        _ => Err(bad("pick an edge or sketch curve as the path")),
    }
}

/// The curves in walking order, before measuring their lengths. A selection stops at a
/// fork, while a plane or point positioned by length must refuse an ambiguous path.
struct SketchStep {
    id: String,
    curves: Vec<(Curve, [f64; 2])>,
    reversed: bool,
}

fn sketch_steps(st: &ModelState, sketch: u64, curve: &str, branch: AtBranch) -> Result<Option<Vec<SketchStep>>> {
    let mut ends = Vec::new();
    let mut read = Vec::new();
    let mut picked = None;
    for id in sketch_chain_ids(st, sketch, curve)? {
        let curves = match sketch_curves(st, sketch, &id) {
            Ok(curves) => curves,
            // The picked curve's own error is the path's; another curve that cannot be read is no
            // part of the chain.
            Err(e) if id == curve => return Err(e),
            Err(_) => continue,
        };
        let start = kernel::datum::point_along_curves(&curves, 0.0);
        let end = kernel::datum::point_along_curves(&curves, 1.0);
        let (Ok(start), Ok(end)) = (start, end) else { continue };
        if id == curve {
            picked = Some(read.len());
        }
        ends.push(cad_geom::chain::CurveEnds { start: (start.0.into(), start.1.into()), end: (end.0.into(), end.1.into()) });
        read.push(Some((id, curves)));
    }
    let Some(i) = picked else { return Ok(None) };
    let order = cad_geom::chain::tangent_chain_order_with(&ends, i, solidcraft_geom::TANGENT_CHAIN.det_cos(), |p| point_tolerance(p.into()), branch)
        .map_err(|_| bad("the tangent chain branches at a point, so it has no one way round: turn Tangent chain off or pick a curve of a chain that doesn't branch"))?;
    let Some(order) = order else { return Ok(None) };
    let mut pieces = Vec::with_capacity(order.len());
    for (k, reversed) in order {
        let (id, curves) = read.get_mut(k).and_then(Option::take).ok_or_else(|| bad("a curve of the chain is gone"))?;
        pieces.push(SketchStep { id, curves, reversed });
    }
    Ok(Some(pieces))
}

/// The picked sketch curve and its smooth continuations up to the first corner or fork
/// in each direction. A pick that cannot be walked stays selected on its own.
pub fn sketch_curve_chain(st: &ModelState, sketch: u64, curve: &str) -> Vec<String> {
    match sketch_steps(st, sketch, curve, AtBranch::Stop) {
        Ok(Some(steps)) => steps.into_iter().map(|step| step.id).collect(),
        _ => vec![curve.to_string()],
    }
}

/// Only the curves used by a Plane or Point Along Path need their lengths measured.
fn sketch_chain(st: &ModelState, sketch: u64, curve: &str) -> Result<Option<Vec<(String, ChainCurve)>>> {
    let Some(steps) = sketch_steps(st, sketch, curve, AtBranch::Refuse)? else { return Ok(None) };
    let mut pieces = Vec::with_capacity(steps.len());
    for SketchStep { id, curves, reversed } in steps {
        let length: f64 = curves.iter().map(|(c, i)| kernel::curves::arc_length(c, Some(*i)).unwrap_or(f64::NAN)).sum();
        if !(length.is_finite() && length >= 0.0) {
            return Err(bad("a curve of the chain has no length"));
        }
        pieces.push((id, ChainCurve { curves, reversed, length }));
    }
    Ok(Some(pieces))
}

/// The ids of the curves of sketch `sketch` a chain from `curve` may take: the sketch's curves of
/// `curve`'s line type (drawn or construction), infinite lines and centerlines left out, and
/// with drawn ones its 3D curves; `curve` itself always. Refused when there is no such sketch.
fn sketch_chain_ids(st: &ModelState, sketch: u64, curve: &str) -> Result<Vec<String>> {
    let ss = st.sketch(sketch).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?;
    let picked = ss.sketch.curves.iter().find(|c| c.id == curve);
    // An infinite line or a centerline is no part of a chain, so a picked one is its own path.
    if picked.is_some_and(|c| c.infinite || c.centerline) {
        return Ok(vec![curve.to_string()]);
    }
    let construction = picked.is_some_and(|c| c.construction);
    let mut ids: Vec<String> =
        ss.sketch.curves.iter().filter(|c| !c.infinite && !c.centerline && c.construction == construction).map(|c| c.id.clone()).collect();
    if !construction {
        ids.extend(ss.sketch.wires.iter().map(|w| w.id.clone()));
    }
    if !ids.iter().any(|id| id == curve) {
        ids.push(curve.to_string());
    }
    Ok(ids)
}

/// The ids of the curves of sketch `sketch` that a Plane or Point Along Path with Tangent chain
/// on runs along from its curve `curve`, as the saved plane or point walks them, or `curve` alone
/// where nothing continues it or the chain cannot be walked. The dialog lights these up as the
/// path, as [`along_path_chain`] does for an edge (#26900).
pub fn along_path_sketch_chain(st: &ModelState, sketch: u64, curve: &str) -> Vec<String> {
    match sketch_chain(st, sketch, curve) {
        Ok(Some(pieces)) => pieces.into_iter().map(|(id, _)| id).collect(),
        _ => vec![curve.to_string()],
    }
}

/// The edges of edge `i`'s tangent chain ([`kernel::tangent_chain_edges`], the walk Fillet's
/// Tangent chain takes) in walking order, each with whether it runs against its own direction:
/// from the far end of the chain behind `i`, through `i` the way it runs, to the far end ahead.
/// A closed chain (`true` with it) starts where `i` starts. `None` when the chain is `i` alone
/// or holds an intersection edge, which has no exact curve to measure. A chain that branches at
/// a vertex has no one way round and is refused.
fn chain_order(b: &ModelBody, i: usize) -> Result<Option<(Vec<(usize, bool)>, bool)>> {
    let refused = |e: kernel::KernelError| worded(Asked::AlongPath { t: 0.5 }, e);
    let mid = kernel::datum::point_along_edge(&b.body, i, 0.5).map_err(refused)?.0;
    let members = kernel::tangent_chain_edges(&b.body, &[mid])?;
    let topology = b.body.topology();
    if members.len() < 2
        || !members.contains(&i)
        || members.iter().any(|&e| b.body.edge_exact(e).is_none_or(|x| matches!(x.parameters(), Curve::SurfaceIntersection { .. })))
    {
        return Ok(None);
    }
    let ends = |e: usize| topology.edge_vertices(e);
    let mut at_vertex: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for &e in &members {
        // Each end counts, so an edge closed on itself meets its vertex twice.
        if let Some([a, z]) = ends(e) {
            at_vertex.entry(a).or_default().push(e);
            at_vertex.entry(z).or_default().push(e);
        }
    }
    let mut taken = vec![false; topology.edge_count()];
    let mut take = |e: usize| taken.get_mut(e).is_some_and(|t| !std::mem::replace(t, true));
    take(i);
    let Some([start, end]) = ends(i) else { return Ok(None) };
    // Walk on from a vertex through the members not yet taken, each edge entered at the vertex
    // it shares with the one before. Each step takes an edge, so a walk ends within the chain.
    let mut walk = |from: u32| -> (Vec<(usize, bool)>, u32) {
        let mut out = Vec::new();
        let mut at = from;
        while let Some(e) = at_vertex.get(&at).and_then(|es| es.iter().copied().find(|&e| take(e))) {
            let Some([a, z]) = ends(e) else { break };
            let reversed = a != at;
            out.push((e, reversed));
            at = if reversed { a } else { z };
        }
        (out, at)
    };
    let (ahead, reached) = walk(end);
    let (behind, _) = walk(start);
    let closed = behind.is_empty() && reached == start;
    let mut order: Vec<(usize, bool)> = behind.into_iter().rev().map(|(e, r)| (e, !r)).collect();
    order.push((i, false));
    order.extend(ahead);
    // A vertex met by more than two member ends is a branch: the walks may still reach every
    // member (a loop hanging off it), but which way they turn there would be a guess. A branch
    // they miss leaves members out.
    if order.len() != members.len() || at_vertex.values().any(|es| es.len() > 2) {
        return Err(bad(
            "the tangent chain branches at a vertex, so it has no one way round: turn Tangent chain off or pick an edge of a chain that doesn't branch",
        ));
    }
    Ok(Some((order, closed)))
}

/// The edges of `b` that a Plane or Point Along Path with Tangent chain on runs along from its
/// edge `edge`: the whole smooth chain through it, as the saved plane or point walks it, or
/// `edge` alone where the path is that one edge (a lone edge, a chain through an intersection
/// edge) or the chain cannot be walked (it branches, or the kernel cannot walk it), which the
/// plane refuses. The dialog lights these up as the path (#26900).
pub fn along_path_chain(b: &ModelBody, edge: usize) -> Vec<usize> {
    match chain_order(b, edge) {
        Ok(Some((order, _))) => order.into_iter().map(|(e, _)| e).collect(),
        _ => vec![edge],
    }
}

/// The point and unit tangent a fraction `t` (0…1) of the way along `path`: by exact arc length
/// over its edges, each read on its own curve ([`kernel::datum::point_along_edge`]).
fn path_at(path: &PathRun, t: f64) -> Result<(Vec3, Vec3)> {
    let refused = |e: kernel::KernelError| worded(Asked::AlongPath { t }, e);
    let (b, pieces) = match path {
        PathRun::Curves(curves) => return kernel::datum::point_along_curves(curves, t).map_err(refused),
        PathRun::SketchChain(pieces) => {
            let (piece, local) = piece_at(pieces, t)?;
            let (p, tangent) = kernel::datum::point_along_curves(&piece.curves, if piece.reversed { 1.0 - local } else { local }).map_err(refused)?;
            return Ok((p, if piece.reversed { tangent * -1.0 } else { tangent }));
        }
        PathRun::Edges { b, pieces } => (b, pieces),
    };
    let read = |piece: &ChainEdge, local: f64| -> Result<(Vec3, Vec3)> {
        let (p, tangent) = kernel::datum::point_along_edge(&b.body, piece.edge, if piece.reversed { 1.0 - local } else { local }).map_err(refused)?;
        Ok((p, if piece.reversed { tangent * -1.0 } else { tangent }))
    };
    let (piece, local) = piece_at(pieces, t)?;
    read(piece, local)
}

/// The piece of `pieces` at `t` of the way along them, by length, and how far along that piece
/// it is (0 to 1). One piece, or a `t` outside 0 to 1, is the first piece at `t` itself, which
/// the edge refuses in the usual words.
fn piece_at<P: Piece>(pieces: &[P], t: f64) -> Result<(&P, f64)> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else { return Err(bad("pick an edge or sketch curve as the path")) };
    if pieces.len() == 1 || !(0.0..=1.0).contains(&t) {
        return Ok((first, t));
    }
    let total: f64 = pieces.iter().map(Piece::length).sum();
    if !(total.is_finite() && total > 0.0) {
        return Err(bad("the chain has no length"));
    }
    let mut left = t * total;
    for piece in pieces {
        let length = piece.length();
        if left <= length {
            return Ok((piece, if length > 0.0 { (left / length).clamp(0.0, 1.0) } else { 0.0 }));
        }
        left -= length;
    }
    Ok((last, 1.0))
}

/// The plane that lies along the path `run` at `p`, `t` of the way along it, where it runs
/// along `tangent` (#26900): it holds the tangent and stands square to the plane the path turns
/// in, facing out of the path's turn ([`kernel::datum::plane_along_path`]). On a body's edge, a
/// face beside the edge within 60° of the plane's normal (the wall, on an upright rim) decides
/// the side instead: the plane faces out of the material as that face does, on a hole's rim too.
fn lying_along(run: &PathRun, t: f64, p: Vec3, tangent: Vec3) -> Result<Plane> {
    let walls: Vec<Vec3> = match run {
        PathRun::Edges { b, pieces } => piece_at(pieces, t)
            .map(|(piece, _)| {
                b.body.topology().edge_faces(piece.edge).into_iter().filter_map(|f| b.body.face_normal_at(f, p).ok().flatten()).collect()
            })
            .unwrap_or_default(),
        PathRun::Curves(_) | PathRun::SketchChain(_) => Vec::new(),
    };
    // A position the path refuses has no direction to read and is left out; any other failure
    // (a cancel, the kernel's own error) is the plane's.
    let mut failed = None;
    let plane = kernel::datum::plane_along_path(p, tangent, &walls, |s| match path_at(run, s) {
        Ok((_, d)) => Some(d),
        Err(DocError::Invalid(_)) => None,
        Err(e) => {
            failed.get_or_insert(e);
            None
        }
    });
    match failed {
        Some(e) => Err(e),
        None => plane.map_err(|e| worded(Asked::LieAlong, e)),
    }
}

/// What a tangent plane touches: a surface of one of the analytic kinds, or a face of any other
/// kind (a spline face, such as a loft's), kept as its body and its index there.
enum Touched<'a> {
    Surface(FaceSurface),
    Face(&'a ModelBody, usize),
}

fn touched<'a>(ctx: &Ctx<'a>, g: &GeoRef) -> Result<Touched<'a>> {
    match g {
        GeoRef::Face { at, name, body } => {
            let (b, fi, _) = face_of(ctx.st, *at, name, body)?;
            Ok(touched_face(b, fi))
        }
        // A construction or origin plane, or a component's origin plane (#23006).
        GeoRef::Plane { .. } | GeoRef::Datum { .. } => {
            let pl = plane(ctx, g)?;
            Ok(Touched::Surface(FaceSurface::Plane { normal: pl.normal().unit().ok_or_else(|| bad("degenerate plane"))?, point: pl.origin }))
        }
        _ => Err(bad("pick a face")),
    }
}

/// Face `f` of `b` as a tangent plane touches it. A lemon (a turned barrel's side, #34092) is a
/// face with no analytic surface, as before it was read as a torus.
fn touched_face(b: &ModelBody, f: usize) -> Touched<'_> {
    kernel::face_surface(&b.body, f).filter(|s| !s.is_lemon()).map_or(Touched::Face(b, f), Touched::Surface)
}

/// The face a tangent plane touches, its body and its index there: a face saved as a piece
/// that no name or point finds any more is the one face its stem names now
/// ([`crate::name_lookup::whole_again_surface_face`]), and [`whole_again_note`] says so. A name
/// that flat faces of several bodies carry at the point, all on one plane, is that plane
/// ([`crate::name_lookup::coplanar_level_face`]): both halves of a split keep the cut face's
/// name (#31138).
fn tangent_face<'a>(st: &'a ModelState, at: Vec3, name: &Option<String>, body: &Option<crate::BodyName>) -> Result<(&'a ModelBody, usize)> {
    match (face_of(st, at, name, body), name) {
        (Err(DocError::Reselect { .. }), Some(n)) => {
            let hit = crate::name_lookup::merged_surface_face(st, n, at)
                .or_else(|| crate::name_lookup::whole_again_surface_face(st, n, at))
                .or_else(|| crate::name_lookup::coplanar_level_face(st, n, at))
                .or_else(|| crate::name_lookup::same_plane_face(st, n, at))
                .ok_or_else(|| DocError::reselect(n.as_str()))?;
            let b = st.bodies.get(hit.body).filter(|b| hit.face < b.body.face_count()).ok_or_else(|| DocError::reselect(n.as_str()))?;
            Ok((b, hit.face))
        }
        (found, _) => found.map(|(b, f, _)| (b, f)),
    }
}

/// [`touched`] for a tangent plane, which finds its face as [`tangent_face`] does.
fn touched_surface<'a>(ctx: &Ctx<'a>, g: &GeoRef) -> Result<Touched<'a>> {
    let GeoRef::Face { at, name, body } = g else { return touched(ctx, g) };
    let (b, f) = tangent_face(ctx.st, *at, name, body)?;
    Ok(touched_face(b, f))
}

/// What a tangent plane says when its face was found as the one face its stem names now
/// ([`tangent_face`]): the saved piece is gone and the saved point lies off the face. A
/// tangent under an offset, a flip or an angle is read from that base. `None` for any other
/// plane, or a face its name or point still finds.
pub(crate) fn whole_again_note(st: &ModelState, plane: &PlaneRef) -> Option<String> {
    whole_again_note_in(st, plane, 0)
}

fn whole_again_note_in(st: &ModelState, plane: &PlaneRef, depth: usize) -> Option<String> {
    let face = match plane {
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::Attached { base, .. }
            if depth < 64 =>
        {
            return whole_again_note_in(st, base, depth + 1);
        }
        PlaneRef::Tangent { face, .. } => face,
        _ => return None,
    };
    let GeoRef::Face { at, name, body } = &**face else { return None };
    let n = name.as_deref()?;
    if face_of(st, *at, name, body).is_ok() {
        return None;
    }
    crate::name_lookup::whole_again_surface_face(st, n, *at).map(|_| {
        format!(
            "face `{}` was found by geometry: its pieces are one face again and the saved point no longer lies on it; the plane touches that face, check it",
            crate::name_lookup::quoted(n)
        )
    })
}

fn face_surface_at(ctx: &Ctx, g: &GeoRef) -> Result<FaceSurface> {
    match touched(ctx, g)? {
        Touched::Surface(s) => Ok(s),
        Touched::Face(..) => Err(bad("the face's surface is not a plane, cylinder, cone, sphere or torus")),
    }
}

/// The most faces a body may have before a tangent plane placed by a point is read on the picked
/// face alone: walking the faces joined to it copies the whole body, so a fine faceted import
/// cannot turn every rebuild into a whole-body walk.
const TANGENT_POINT_FACES: usize = 10_000;

/// A plane tangent to the picked `face` where the point `point_ref` is (#26900). The point must
/// lie on that face, or on a face joined to it across smooth edges, to about the body's own
/// tolerance. The plane touches it at its exact point nearest the point, facing as a plane
/// touching there without a point does. A point on the picked face keeps that face, so the pick
/// says which is meant where several meet; off it, the nearest face of the chain wins rather than the first the walk reaches,
/// because the chain is transitive and its faces need only meet within `TANGENT_CHAIN`, so the
/// order the walk returns says nothing about which plane is right. A point on none of them is
/// refused rather than touched on a face it is not on.
fn tangent_at_point(ctx: &Ctx, face: &GeoRef, point_ref: &GeoRef) -> Result<Plane> {
    let GeoRef::Face { at: pick, name, body } = face else {
        return Err(bad("the plane touches a body's face where the point is: pick a face"));
    };
    let p = point(ctx, point_ref)?;
    let (b, picked) = tangent_face(ctx.st, *pick, name, body)?;
    // How far off a face a point counted as on it may sit. A construction point is read on its own
    // exact curve, not on the polyline the body is drawn with (`path_at`), so it misses its face by
    // about the fit the record keeps between a face and its edges, not by the display chord. Slack
    // wider than a thin slot or rib reaches clean across it and takes a face on the far side.
    let reach = (b.body.size() * 1e-6).max(crate::name_lookup::on_tolerance(b));
    let out_of = |f: usize, at: Vec3| b.body.face_normal_at(f, at)?.ok_or_else(|| bad("the face has no normal where the point is"));
    // On the picked face the plane faces as one touching there without a point does: a round
    // surface away from its axis or centre, in a hole too (#36438), any other face out of the
    // material. That side is kept on the faces joined to it, so the plane does not turn over
    // where a hole's wall meets the round on its rim. A wall saved by number keeps the side it
    // faced then ([`facing_as_saved`]).
    let inward = {
        let on =
            kernel::point_closest(p, &b.body, kernel::Members::Faces(&[picked]))?.ok_or_else(|| bad("the face has no exact surface to touch"))?.to;
        let inward = match touched_face(b, picked) {
            Touched::Surface(s) => kernel::datum::surface_foot_and_normal(s, on).is_ok_and(|(_, n)| n.dist(out_of(picked, on).unwrap_or(n)) > 1.0),
            Touched::Face(..) => false,
        };
        match out_of(picked, on) {
            Ok(out) => {
                let n = if inward { -out } else { out };
                inward != cad_geom::facing::opposed(facing_as_saved(ctx, face, on, n), n)
            }
            Err(_) => inward,
        }
    };
    let touch = |f: usize| -> Result<Option<(f64, Plane)>> {
        let Some(c) = kernel::point_closest(p, &b.body, kernel::Members::Faces(&[f]))?.filter(|c| c.distance <= reach) else { return Ok(None) };
        let out = out_of(f, c.to)?;
        Ok(Plane::from_normal(c.to, if inward { out * -1.0 } else { out }).map(|plane| (c.distance, plane)))
    };
    // The picked face is the one the user meant, so a point on it keeps it.
    if let Some((_, plane)) = touch(picked)? {
        return Ok(plane);
    }
    let joined = b.body.face_count() <= TANGENT_POINT_FACES;
    let mut best: Option<(f64, Plane)> = None;
    if joined {
        let faces = kernel::tangent_face_chain_of_faces(&b.body, &[picked], solidcraft_geom::TANGENT_CHAIN)?;
        for f in faces.into_iter().filter(|&f| f != picked) {
            let found = match touch(f) {
                Err(e) if kernel::watch::cancelled() => return Err(e),
                // A face the kernel cannot measure is passed over, not the whole search.
                found => found.ok().flatten(),
            };
            if let Some((away, plane)) = found
                && best.as_ref().is_none_or(|&(nearest, _)| away < nearest)
            {
                best = Some((away, plane));
            }
        }
    }
    if let Some((_, plane)) = best {
        return Ok(plane);
    }
    Err(bad(if joined {
        "the point is not on the picked face or a face joined smoothly to it, so the plane has no face to touch there: pick the face the point is on, or move the point back onto it"
    } else {
        "the point is not on the picked face, and this body has too many faces to read the ones joined to it: pick the face the point is on, or move the point back onto it"
    }))
}

/// Which way a wall saved by number and found again ([`crate::name_lookup::wall_found_again`]) faced
/// when it was saved, at `on`: `None` for a face found any other way, `Some(None)` where that can't
/// be worked out any more: also on a solid, whose walls face out of the material, and on a body with
/// other faces, which sewing may have turned to agree with each other.
fn saved_wall_normal(doc: &Document, st: &ModelState, component: u64, face: &GeoRef, on: Vec3) -> Option<Option<Vec3>> {
    let GeoRef::Face { at, name: Some(name), .. } = face else { return None };
    let (hit, alone) = crate::name_lookup::wall_found_again(st, name, *at)?;
    Some((|| {
        let loft = name.strip_prefix('F')?.split_once(':')?.0.parse().ok()?;
        let b = st.bodies.get(hit.body).filter(|b| alone && !b.is_closed())?;
        let turned = crate::eval::blended_loft_wall_turned(doc, st, component, loft)?;
        let (_, now) = face_normal_near(b, hit.face, on).ok()?;
        Some(if turned { -now } else { now })
    })())
}

/// The normal `n` of a tangent plane at `on`, turned to the side its wall faced when it was saved, so
/// what was built on the plane stays on its side (#22855). [`wall_side_note`] says where that isn't known.
fn facing_as_saved(ctx: &Ctx, face: &GeoRef, on: Vec3, n: Vec3) -> Vec3 {
    match saved_wall_normal(ctx.doc, ctx.st, ctx.component, face, on) {
        Some(Some(saved)) if cad_geom::facing::opposed(saved, n) => -n,
        _ => n,
    }
}

/// What a tangent plane says when its wall was saved by number and found again, but the side it
/// faced then can't be worked out. A tangent under an offset, a flip or an angle is read from that base.
pub(crate) fn wall_side_note(doc: &Document, st: &ModelState, component: u64, plane: &PlaneRef) -> Option<String> {
    let mut plane = plane;
    for _ in 0..64 {
        match plane {
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } | PlaneRef::AtAngle { base, .. } => plane = base,
            PlaneRef::Tangent { face, at, .. } => {
                let GeoRef::Face { name: Some(name), .. } = &**face else { return None };
                return saved_wall_normal(doc, st, component, face, *at)?.is_none().then(|| {
                    format!(
                        "the wall `{}` was saved by number and found again, but not which way it faced: the plane may face the other way, check what stands on it",
                        crate::name_lookup::quoted(name)
                    )
                });
            }
            _ => return None,
        }
    }
    None
}

/// The point of face `face` of `b` nearest `at` and the face's unit normal there, both exact:
/// the kernel's closest point on the face as it is trimmed ([`kernel::point_closest`]) and its
/// normal at that point ([`kernel::Body::face_normal_at`]), out of the material or, on a
/// surface body, to the side the face faces. A pick lies on the display mesh, a little off the
/// face, so the point is found first and the normal taken there (#6074).
fn face_normal_near(b: &ModelBody, face: usize, at: Vec3) -> Result<(Vec3, Vec3)> {
    let on = kernel::point_closest(at, &b.body, kernel::Members::Faces(&[face]))?.ok_or_else(|| bad("the face has no exact surface to touch"))?.to;
    let n = b.body.face_normal_at(face, on)?.ok_or_else(|| bad("the face has no normal at the point nearest the pick"))?;
    Ok((on, n))
}

/// The bodies a construction built from `refs` lies on: each face, edge and vertex pick's body,
/// and the bodies of the constructions it is built from. Empty when any pick is not on a body
/// (a fixed point, the origin, a plane, a world axis, a sketch) or is not found: such a
/// construction is held by something a move of the bodies leaves where it is, so it stays.
pub(crate) fn source_bodies(ctx: &Ctx, refs: &[&GeoRef]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for g in refs {
        let found: Vec<String> = match g {
            GeoRef::Face { at, name, body } => {
                face_of(ctx.st, *at, name, body).map(|(b, ..)| vec![b.definition_name().to_string()]).unwrap_or_default()
            }
            GeoRef::Edge { at, name } => edge_pick(ctx.st, *at, name)
                .map(|(b, ..)| b)
                .or_else(|_| {
                    let (body, edge) = supporting_edge(ctx.st, *at, name)?;
                    if kernel::datum::edge_line(&body.body, edge).is_err() {
                        kernel::datum::edge_circle(&body.body, edge)?;
                    }
                    Ok::<_, DocError>(body)
                })
                .map(|b| vec![b.definition_name().to_string()])
                .unwrap_or_default(),
            GeoRef::Vertex { .. } => {
                point(ctx, g).ok().and_then(|p| vertex_body(ctx.st, p)).map(|b| vec![b.definition_name().to_string()]).unwrap_or_default()
            }
            GeoRef::Snap { of, .. } => source_bodies(ctx, &[of]),
            GeoRef::Axis { feature } | GeoRef::ConstructPoint { feature } => {
                ctx.st.construct.iter().find(|c| c.feature == feature.0).map(|c| c.bodies.clone()).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        if found.is_empty() {
            return Vec::new();
        }
        for b in found {
            if !out.contains(&b) {
                out.push(b);
            }
        }
    }
    out
}

/// The body with a vertex (an end of one of its edges) at `p`.
fn vertex_body(st: &ModelState, p: Vec3) -> Option<&ModelBody> {
    bodies(st).find(|b| {
        let tol = (b.body.size() * 1e-3).max(1e-3);
        b.body
            .edge_polylines(tol)
            .is_ok_and(|edges| edges.iter().flat_map(|e| [e.first(), e.last()]).flatten().any(|v| v.dist(p) <= 1e-6 * (1.0 + p.len())))
    })
}

pub(crate) fn resolve_axis(ctx: &Ctx, d: &AxisDef) -> Result<(Vec3, Vec3)> {
    match d {
        AxisDef::ThroughFace { face } => line(ctx, face).map_err(|e| match face_surface_at(ctx, face) {
            // #11065: what the pick asks for has a command of its own.
            Ok(FaceSurface::Plane { .. }) if matches!(face, GeoRef::Face { .. }) => {
                bad(format!("{e}: for an axis through the middle of a flat face, use Axis Perpendicular To Face or Plane"))
            }
            _ => e,
        }),
        AxisDef::Edge { edge } => match edge {
            GeoRef::Edge { at, name } => {
                let (b, i) = supporting_edge(ctx.st, *at, name)?;
                kernel::datum::edge_line(&b.body, i).map_err(|e| worded(Asked::AxisEdge, e))
            }
            _ => line(ctx, edge),
        },
        AxisDef::NormalToFace { face, point: p } => {
            let s = face_surface_at(ctx, face)?;
            let q = point(ctx, p)?;
            kernel::datum::surface_foot_and_normal(s, q).map_err(|e| worded(Asked::NormalToFace, e))
        }
        AxisDef::TwoPlanes { a, b } => kernel::datum::planes_meet(&plane(ctx, a)?, &plane(ctx, b)?).map_err(|e| worded(Asked::TwoPlanes, e)),
        AxisDef::TwoPoints { a, b } => {
            let (p, q) = (point(ctx, a)?, point(ctx, b)?);
            kernel::datum::line_through_points(p, q).map_err(|e| worded(Asked::TwoPoints, e))
        }
    }
}

pub(crate) fn resolve_point(ctx: &Ctx, d: &PointDef) -> Result<Vec3> {
    match d {
        PointDef::At { point: p } => picked_centre(ctx, p),
        PointDef::Center { of } => match of {
            GeoRef::Face { .. } => picked_centre(ctx, of),
            _ => centre(ctx, of),
        },
        PointDef::TwoEdges { a, b } => kernel::datum::lines_closest(line(ctx, a)?, line(ctx, b)?).map_err(|e| worded(Asked::TwoEdges, e)),
        PointDef::ThreePlanes { a, b, c } => {
            let (pa, pb, pc) = (plane(ctx, a)?, plane(ctx, b)?, plane(ctx, c)?);
            kernel::datum::three_planes(&pa, &pb, &pc).map_err(|e| worded(Asked::ThreePlanes, e))
        }
        PointDef::EdgeAndPlane { edge, plane: p, other_side } => match edge_plane_points(ctx, edge, p)?.as_slice() {
            [] => Err(bad("the curve does not cross the plane")),
            [q] => Ok(*q),
            [first, second] => Ok(if *other_side { *second } else { *first }),
            _ => Err(bad("the curve crosses the plane more than twice")),
        },
        PointDef::AlongPath { path, t, chain } => {
            let t = Document::eval_in(ctx.vals, t, Kind::Unitless)?;
            along(ctx, path, t, *chain).map(|(p, _)| p)
        }
        PointDef::Average { points } => {
            if points.len() < 2 {
                return Err(DocError::Invalid("a point at the average of points needs two or more points".into()));
            }
            let pts = points.iter().map(|p| point(ctx, p)).collect::<Result<Vec<_>>>()?;
            Ok(kernel::datum::centroid(&pts)?)
        }
    }
}

/// The exact curves of a picked sketch curve or model edge, each over its interval; none for a
/// curve held only as points or as a 3D sketch arc or fit-point spline without them.
fn curve_pieces(ctx: &Ctx, g: &GeoRef) -> Result<Vec<solidcraft_sketch::WireCurve>> {
    Ok(match g {
        GeoRef::SketchCurve { sketch, curve } => {
            let ss = ctx.st.sketch(*sketch).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?;
            match ss.sketch.wires.iter().find(|wire| wire.id == *curve) {
                Some(wire) => wire.control_curve().map_or_else(|| wire.exact.clone(), |c| vec![c]),
                None => {
                    let ci = ss.sketch.curve_index(curve).ok_or_else(|| DocError::Unknown(format!("curve `{curve}`")))?;
                    crate::project::sketch_curves(ss, ci)
                }
            }
        }
        GeoRef::Edge { at, name } => {
            let (b, i, _) = edge_pick(ctx.st, *at, name)?;
            let edge = b.body.edge_exact(i);
            edge.map(|e| solidcraft_sketch::WireCurve { interval: e.interval, curve: e.form.unwrap_or(e.curve) }).into_iter().collect()
        }
        _ => Vec::new(),
    })
}

/// Where a picked edge or curve crosses or touches a plane. A line, or a round edge whose axis
/// meets the plane, gives the one point where the line or axis does.
fn edge_plane_points(ctx: &Ctx, edge: &GeoRef, p: &GeoRef) -> Result<Vec<Vec3>> {
    let l = line(ctx, edge);
    if let Ok(l) = &l {
        match kernel::datum::line_meets_plane(*l, &plane(ctx, p)?) {
            // The axis of a round edge is parallel to a plane that the edge itself can cross (#33741).
            Err(kernel::KernelError::Datum(DatumRefusal::LineParallelToPlane)) if is_round_edge(ctx.st, edge) => {}
            met => return met.map(|q| vec![q]).map_err(|e| worded(Asked::EdgeAndPlane, e)),
        }
    }
    // A sketch curve or model edge that is no line meets the plane itself.
    let pieces = curve_pieces(ctx, edge)?;
    if pieces.is_empty() {
        return Err(l.err().unwrap_or_else(|| bad("the edge has no exact curve to cross the plane")));
    }
    let circle = l.ok().or_else(|| pieces.first().and_then(|piece| kernel::datum::curve_circle(&piece.curve).ok()).map(|(c, axis, _)| (c, axis)));
    curve_plane(&pieces, circle, &plane(ctx, p)?)
}

/// Whether a reference is a circular edge of a body.
fn is_round_edge(st: &ModelState, g: &GeoRef) -> bool {
    let GeoRef::Edge { at, name } = g else { return false };
    edge_pick(st, *at, name).is_ok_and(|(b, i, _)| kernel::datum::edge_circle(&b.body, i).is_ok())
}

/// Whether `def` is a point at an edge and a plane with two crossings to choose from: whether a
/// dialog shows Other side (#33741). `def` and `st` are in the frame of `component`, the point's
/// own, where YZ is the component's plane.
pub fn has_other_side(doc: &Document, st: &ModelState, component: u64, def: &PointDef) -> bool {
    let PointDef::EdgeAndPlane { edge, plane, .. } = def else { return false };
    let (vals, _) = doc.param_values();
    edge_plane_points(&Ctx { doc, vals: &vals, st, depth: 0, component, found: Default::default() }, edge, plane)
        .is_ok_and(|points| points.len() == 2)
}

/// Where a curve crosses or touches a plane. The two points of a `circle` (centre, axis) are in
/// order along the line where its own plane meets `p`: where the circle's curve starts can change
/// when the model does, and the order must not. Other curves keep the order of the crossings.
fn curve_plane(pieces: &[solidcraft_sketch::WireCurve], circle: Option<(Vec3, Vec3)>, p: &Plane) -> Result<Vec<Vec3>> {
    let failed = |e: kernel::curves::CurveRefused| bad(e.to_string());
    for piece in pieces {
        match kernel::curves::plane_section(&piece.curve, piece.interval, p).map_err(failed)? {
            kernel::curves::PlaneSection::Meets { in_plane, .. } if in_plane.is_empty() => {}
            _ => return Err(bad("the curve lies in the plane, or part of it does")),
        }
    }
    let refs: Vec<_> = pieces.iter().map(|piece| (&piece.curve, piece.interval)).collect();
    let mut points: Vec<Vec3> = kernel::curves::piece_plane_crossings(&refs, p).map_err(failed)?.into_iter().map(|q| p.to_world(q)).collect();
    if let Some((centre, axis)) = circle
        && let Some(own) = Plane::from_normal(centre, axis)
        && let Ok((from, along)) = kernel::datum::planes_meet(&own, p)
    {
        let place = |q: &Vec3| kernel::affine::distance_along(from.into(), along.into(), (*q).into());
        points.sort_by(|a, b| place(a).total_cmp(&place(b)));
    }
    Ok(points)
}

/// Drop `at` onto the plane midway between two parallel planes. `None` when they are not
/// parallel; the bisector of planes that meet is `kernel::datum::midplane`'s.
pub(crate) fn midway(a: (Vec3, Vec3), b: (Vec3, Vec3), at: Vec3) -> Option<Vec3> {
    let (pa, na) = a;
    let (pb, nb) = b;
    // Measure both levels from `at`. `square_plane_offset` also checks that the normals are
    // parallel.
    let a = kernel::affine::square_plane_offset(&crate::IDENTITY, (pa - at).into(), na.into(), nb.into()).ok()??;
    let b = kernel::affine::distance_along(at.into(), nb.into(), pb.into());
    Some(at + nb * a.midpoint(b))
}

/// Planes built from model geometry (the `PlaneRef` kinds that need the model).
pub(crate) fn resolve_geo_plane(ctx: &Ctx, p: &PlaneRef) -> Result<Plane> {
    let degenerate = || bad("degenerate plane");
    match p {
        PlaneRef::Midplane { a, b, old_frame, other_bisector } => {
            let (pa, pb) = (plane(ctx, a)?, plane(ctx, b)?);
            let m = kernel::datum::midplane(&pa, &pb)?;
            let parallel = matches!(kernel::datum::planes_meet(&pa, &pb), Err(kernel::KernelError::Datum(DatumRefusal::ParallelPlanes)));
            if *other_bisector {
                if parallel {
                    return Err(bad("the planes are parallel and have only one midplane: turn Other bisector off"));
                }
                // Through the line the planes meet along (the bisector's own x), square to the first bisector.
                let meet = (m.origin, m.x);
                return Ok(kernel::datum::plane_perpendicular_through_line(&m, meet)?);
            }
            // Planes that meet take the kernel's bisector; parallel planes keep the frame they were saved with (#18260).
            if !parallel || *old_frame {
                return Ok(m);
            }
            // Parallel planes parallel to a world plane give a midplane in that world plane's frame: its origin on the world axis
            // and not at the point the planes were picked, and its axes the world's. A sketch on it then keeps its world place (#18260).
            // Use the kernel's own parallelism check (`planes_meet`, linear in sin(angle)) rather than a cosine threshold,
            // which snapped planes tilted by up to ~0.0014 rad (~0.08 deg) onto a world axis (#27437).
            let frame = [Plane::XY, Plane::YZ, Plane::XZ]
                .into_iter()
                .find(|world| matches!(kernel::datum::planes_meet(&m, world), Err(kernel::KernelError::Datum(DatumRefusal::ParallelPlanes))));
            match frame {
                Some(frame) => Ok(kernel::datum::plane_through_point(&frame, m.origin)?),
                None => Ok(m),
            }
        }
        PlaneRef::TwoEdges { a, b } => through_lines(line(ctx, a)?, line(ctx, b)?),
        PlaneRef::AxisPoint { axis, point: at } => {
            let l = line(ctx, axis)?;
            let on_edge = match at.as_ref() {
                GeoRef::Edge { at: pick, name } => edge_point_at_pick(ctx.st, *pick, name),
                _ => None,
            };
            let p = match point(ctx, at) {
                Ok(p) => p,
                Err(e) => on_edge.ok_or(e)?,
            };
            // A circular edge's centre on the axis: the plane goes through the point picked on the edge.
            through_axis_point_or_edge(l, p, on_edge)
        }
        PlaneRef::ThreePoints { a, b, c } => {
            let (pa, pb, pc) = (point(ctx, a)?, point(ctx, b)?, point(ctx, c)?);
            through_points(pa, pb, pc)
        }
        PlaneRef::Tangent { reference: Some(_), point: Some(_), .. } => {
            Err(bad("a point places the plane where it touches, and a reference turns it: give one or the other"))
        }
        PlaneRef::Tangent { face, point: Some(at), .. } => tangent_at_point(ctx, face, at),
        PlaneRef::Tangent { face, at, reference, angle, point: None } => {
            let s = match touched_surface(ctx, face)? {
                Touched::Surface(s) => s,
                // Any other curved face: where it is nearest the point, with its normal there.
                Touched::Face(b, fi) => {
                    if reference.is_some() {
                        return Err(bad(
                            "a reference lines the plane up only on a cylinder, cone, sphere or torus: this face has no axis or centre to turn the plane about; leave the reference out and pick where the plane touches",
                        ));
                    }
                    let (on, n) = face_normal_near(b, fi, *at)?;
                    return Plane::from_normal(on, facing_as_saved(ctx, face, on, n)).ok_or_else(degenerate);
                }
            };
            let at = match reference {
                Some(r) => {
                    let towards = plane(ctx, r)?.normal();
                    let angle = angle.as_ref().map(|a| Document::eval_in(ctx.vals, a, Kind::Angle)).transpose()?.unwrap_or(0.0);
                    if !angle.is_finite() {
                        return Err(bad("the angle is not a number"));
                    }
                    kernel::datum::facing_point(s, *at, towards, angle).map_err(|e| worded(Asked::Tangent, e))?
                }
                None => *at,
            };
            let (on, n) = kernel::datum::surface_foot_and_normal(s, at).map_err(|e| worded(Asked::Tangent, e))?;
            Plane::from_normal(on, facing_as_saved(ctx, face, on, n)).ok_or_else(degenerate)
        }
        PlaneRef::Perpendicular { plane: base, line: l } => {
            let pl = plane(ctx, base)?;
            kernel::datum::plane_perpendicular_through_line(&pl, line(ctx, l)?).map_err(|e| worded(Asked::Perpendicular, e))
        }
        PlaneRef::SquareToLine { line: l, point: at } => {
            let (_, d) = line(ctx, l)?;
            Plane::from_normal(point(ctx, at)?, d).ok_or_else(|| bad("the line has no direction"))
        }
        PlaneRef::AlongPath { path, t, chain, lie_along } => {
            let t = Document::eval_in(ctx.vals, t, Kind::Unitless)?;
            let run = resolve_path(ctx, path, *chain)?;
            let (p, tangent) = path_at(&run, t)?;
            if *lie_along {
                return lying_along(&run, t, p, tangent);
            }
            Plane::from_normal(p, tangent).ok_or_else(degenerate)
        }
        PlaneRef::ThroughPoint { base, point: at } => {
            let b = ctx.doc.resolve_plane_in(ctx.vals, base, ctx.depth + 1, ctx.component, Some(ctx.st))?;
            Ok(kernel::datum::plane_through_point(&b, point(ctx, at)?)?)
        }
        PlaneRef::Sketch { sketch } => sketch_centre_plane(ctx.st, sketch.0),
        _ => ctx.doc.resolve_plane_in(ctx.vals, p, ctx.depth + 1, ctx.component, Some(ctx.st)),
    }
}

/// The plane sketch `id` lies on as `st` has it, with its origin moved to the middle of its
/// geometry: the centre of the box round its curves in the sketch's own axes, which keep their
/// directions. A sketch with no curves keeps its own origin. What [`PlaneRef::Sketch`] resolves to.
pub fn sketch_centre_plane(st: &ModelState, id: u64) -> Result<Plane> {
    let ss = st.sketch(id).ok_or_else(|| DocError::Unknown(format!("sketch {id}")))?;
    let middle = ss.sketch.bounds().map(|(lo, hi)| (lo + hi) * 0.5).filter(|c| c.x.is_finite() && c.y.is_finite());
    match middle {
        Some(c) => Plane::new(ss.plane.to_world(c), ss.plane.x, ss.plane.y).ok_or_else(|| bad("degenerate plane")),
        None => Ok(ss.plane),
    }
}

/// A model edge or face resolved as an axis reference, in the state it was looked up in.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelAxisPick {
    Edge { body: String, index: usize, point: Vec3 },
    Face { body: String, index: usize, point: Vec3 },
}

impl GeoRef {
    /// Where a picked edge or face is now, found the way evaluation finds it (by its persistent
    /// name when it has one, else at the picked point): a point on it. `None` for other references and for an
    /// edge or face that is gone.
    pub fn picked_point(&self, st: &ModelState) -> Option<Vec3> {
        match self {
            GeoRef::Edge { at, name } => {
                let on = match name.as_deref() {
                    Some(n) => bodies(st).find_map(|b| crate::naming::find_edge(b, n, *at).ok())?,
                    None => *at,
                };
                edge_pick(st, on, &None).ok().map(|_| on)
            }
            GeoRef::Face { at, name, body } => face_of(st, *at, name, body).ok().map(|(_, _, p)| p),
            _ => None,
        }
    }

    /// The exact body, index and point an edge or face axis reference resolves to in `st`, found
    /// the same way [`model_axis`] finds it (including round-face axis recovery via
    /// [`crate::name_lookup::locate_axis_face`]). `None` for other references or a gone target.
    pub fn model_axis_pick(&self, st: &ModelState) -> Option<ModelAxisPick> {
        match self {
            GeoRef::Edge { at, name } => match name.as_deref() {
                Some(n) => {
                    let (body, hit) = named_line_edge(st, *at, n)?;
                    (hit.edge < body.body.edge_count()).then(|| ModelAxisPick::Edge { body: body.name.clone(), index: hit.edge, point: hit.point })
                }
                None => {
                    let (body, index, _) = edge_pick(st, *at, &None).ok()?;
                    (index < body.body.edge_count()).then(|| ModelAxisPick::Edge { body: body.name.clone(), index, point: *at })
                }
            },
            GeoRef::Face { at, name, body } => match name.as_deref() {
                Some(n) => {
                    let hit = crate::name_lookup::locate_axis_face(st, body.as_ref().map(|b| b.0.as_str()), n, *at)?;
                    let b = st.bodies.get(hit.body).filter(|b| !b.body.is_mesh() && hit.face < b.body.face_count())?;
                    Some(ModelAxisPick::Face { body: b.name.clone(), index: hit.face, point: hit.point })
                }
                None => {
                    let (b, index, point) = face_of(st, *at, &None, body).ok()?;
                    Some(ModelAxisPick::Face { body: b.name.clone(), index, point })
                }
            },
            _ => None,
        }
    }

    /// Map the reference's world points (component frames).
    pub fn map_points(&mut self, pt: &mut dyn FnMut(&mut Vec3), plane: &mut dyn FnMut(&mut PlaneRef)) {
        match self {
            GeoRef::Point { p } => pt(p),
            GeoRef::Vertex { at, .. } | GeoRef::Edge { at, .. } | GeoRef::Face { at, .. } => pt(at),
            GeoRef::Plane { plane: p } => plane(p),
            GeoRef::Snap { of, at, .. } => {
                pt(at);
                of.map_points(pt, plane);
            }
            _ => {}
        }
    }

    /// Picked faces and edges get their persistent names, and picked vertices the names of the
    /// edges that meet there (only those still missing them).
    pub fn name_picks(&mut self, st: &ModelState) {
        self.name_picks_on(st, None);
    }

    /// The bodies a named face pick without a body could mean (#31340): where its name alone
    /// finds no one face, each body that has a face of that name at its point. The cut faces of a
    /// split body share a name and a place, and only the body says which half is meant. Empty
    /// for any other pick.
    pub fn face_bodies(&self, st: &ModelState) -> Vec<String> {
        match self {
            GeoRef::Face { at, name: Some(n), body: None } if crate::name_lookup::locate_face(st, n, *at).is_none() => face_bodies(st, n, *at),
            _ => Vec::new(),
        }
    }

    /// [`Self::name_picks`] of a pick made on the body called `picked`: a face or edge is named on
    /// that body when it has one within the pick reach, and a face keeps the body where several
    /// bodies have a face of the name (#31340, #33219; an edge stores only its persistent name). A
    /// body with no face or edge at the point names none, so the pick is named as with no body
    /// given (for edges, on the body with the nearest edge).
    pub fn name_picks_on(&mut self, st: &ModelState, picked: Option<&str>) {
        match self {
            GeoRef::Face { at, name: name @ None, body } => {
                let on = picked.and_then(|p| st.bodies.iter().find(|b| b.name == p && !b.body.is_mesh()));
                let on_picked = on.and_then(|b| face_name_on(b, *at).map(|n| (b, n)));
                let on = on_picked.as_ref().map(|(b, _)| *b);
                *name = match on_picked {
                    Some((_, n)) => Some(n),
                    None => crate::naming::face_names_at(st, &[*at]).into_iter().next().filter(|n| !n.is_empty()),
                };
                // Where several bodies have a face of the name, the body picked on is kept, or the
                // one body whose face of the name is at the point: the point tells them apart only
                // until an edit moves the face off it (#33219). Several bodies with that face at
                // the point are not guessed between ([`Self::face_bodies`]).
                if let Some(n) = name.as_deref() {
                    let alone = crate::name_lookup::locate_face(st, n, *at);
                    if alone.is_none() || crate::name_lookup::several_bodies_have_face(st, n) {
                        let holding = match (on, alone) {
                            (Some(b), _) => crate::name_lookup::locate_face_on_body(st, Some(&b.name), n, *at).map(|_| b.name.clone()),
                            (None, Some(hit)) => st.bodies.get(hit.body).map(|b| b.name.clone()),
                            (None, None) => match face_bodies(st, n, *at).as_slice() {
                                [one] => Some(one.clone()),
                                _ => None,
                            },
                        };
                        *body = holding.map(crate::BodyName);
                    }
                }
            }
            GeoRef::Edge { at, name: name @ None } => {
                let on_picked = picked.and_then(|p| bodies(st).find(|b| b.name == p)).and_then(|b| edge_name_on(b, *at)).map(|(_, n)| n);
                *name = on_picked.or_else(|| {
                    let found: Vec<(f64, f64, String)> =
                        bodies(st).filter_map(|b| edge_name_on(b, *at).map(|(d, n)| (d, crate::name_lookup::on_tolerance(b), n))).collect();
                    let (nearest, nearest_tie) = found.iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(d, tie, _)| (*d, *tie))?;
                    found.into_iter().find(|(d, tie, _)| d - nearest <= nearest_tie.max(*tie)).map(|(_, _, n)| n)
                });
            }
            GeoRef::Vertex { at, edges: edges @ None, .. } => {
                for b in bodies(st) {
                    let tol = (b.body.size() * 1e-3).max(1e-3);
                    let topology = b.body.topology();
                    let ends_here = |e: usize| {
                        topology.edge_vertices(e).into_iter().flatten().filter_map(|v| b.body.vertex_point(v as usize)).any(|q| q.dist(*at) <= tol)
                    };
                    let edge_names = crate::naming::edge_name_index(b);
                    let mut meet: Vec<String> = (0..topology.edge_count())
                        .zip(&edge_names.names)
                        .filter(|(e, n)| !n.is_empty() && ends_here(*e))
                        .map(|(_, n)| crate::merged_side_names::named_by_line_at(b, n, *at))
                        .collect();
                    if meet.is_empty() {
                        continue;
                    }
                    meet.sort();
                    meet.dedup();
                    if (2..=MAX_VERTEX_EDGES).contains(&meet.len()) {
                        *edges = Some(meet);
                    }
                    break;
                }
            }
            GeoRef::Plane { plane } => plane.name_picks(st),
            GeoRef::Snap { of, kind: SnapAt::Centre, at, end: end @ None } => {
                // Which end of a cylinder or cone: it stays that end when the face grows.
                *end = face_axis_ends(st, of).and_then(|ends| nearest(ends, *at)).map(|(i, _)| i);
                of.name_picks(st);
            }
            GeoRef::Snap { of, .. } => of.name_picks(st),
            _ => {}
        }
    }
}

impl AxisDef {
    /// The axis square to `face` through its own middle, where it is a flat face of a body (#11065).
    #[must_use]
    pub fn normal_at_middle(face: GeoRef) -> Self {
        let at = if let GeoRef::Face { at, .. } = &face { *at } else { Vec3::ZERO };
        let point = GeoRef::Snap { of: Box::new(face.clone()), kind: SnapAt::FaceCentre, at, end: None };
        Self::NormalToFace { face, point }
    }

    /// Whether `point`, which the axis square to `face` goes through, is that face's own middle.
    #[must_use]
    pub fn is_middle(face: &GeoRef, point: &GeoRef) -> bool {
        matches!(point, GeoRef::Snap { of, kind: SnapAt::FaceCentre, .. } if **of == *face)
    }

    pub fn refs(&self) -> Vec<&GeoRef> {
        match self {
            AxisDef::ThroughFace { face } => vec![face],
            AxisDef::Edge { edge } => vec![edge],
            AxisDef::NormalToFace { face, point } => vec![face, point],
            AxisDef::TwoPlanes { a, b } | AxisDef::TwoPoints { a, b } => vec![a, b],
        }
    }

    pub fn refs_mut(&mut self) -> Vec<&mut GeoRef> {
        match self {
            AxisDef::ThroughFace { face } => vec![face],
            AxisDef::Edge { edge } => vec![edge],
            AxisDef::NormalToFace { face, point } => vec![face, point],
            AxisDef::TwoPlanes { a, b } | AxisDef::TwoPoints { a, b } => vec![a, b],
        }
    }
}

impl PointDef {
    pub fn refs(&self) -> Vec<&GeoRef> {
        match self {
            PointDef::At { point } => vec![point],
            PointDef::Center { of } => vec![of],
            PointDef::TwoEdges { a, b } => vec![a, b],
            PointDef::Average { points } => points.iter().collect(),
            PointDef::ThreePlanes { a, b, c } => vec![a, b, c],
            PointDef::EdgeAndPlane { edge, plane, .. } => vec![edge, plane],
            PointDef::AlongPath { path, .. } => vec![path],
        }
    }

    pub fn refs_mut(&mut self) -> Vec<&mut GeoRef> {
        match self {
            PointDef::At { point } => vec![point],
            PointDef::Center { of } => vec![of],
            PointDef::TwoEdges { a, b } => vec![a, b],
            PointDef::Average { points } => points.iter_mut().collect(),
            PointDef::ThreePlanes { a, b, c } => vec![a, b, c],
            PointDef::EdgeAndPlane { edge, plane, .. } => vec![edge, plane],
            PointDef::AlongPath { path, .. } => vec![path],
        }
    }
}

impl PlaneRef {
    /// Plane at Angle from one sketch line (#17274): the plane through `line`, turned by `angle`
    /// from the plane through it square to `reference` (the line's sketch).
    /// `axis_origin` and `axis_dir` are the line where it was picked. [`PlaneRef::one_line`] reads
    /// this shape back, so the command that builds it and the window that edits it agree.
    pub fn from_one_line(reference: GeoRef, line: GeoRef, axis_origin: crate::PointExpr, axis_dir: Vec3, angle: crate::Expr) -> PlaneRef {
        let line = Box::new(line);
        let base = PlaneRef::Perpendicular { plane: Box::new(reference), line: line.clone() };
        PlaneRef::AtAngle {
            base: Box::new(base),
            axis_origin,
            axis_dir,
            angle,
            line: Some(line),
            direction_only: false,
            pivot: None,
            through_axis: false,
            auto_base: false,
            along_line: None,
        }
    }

    /// A plane turned about a sketch line, keeping the way round it has now (`along_line` of
    /// [`PlaneRef::AtAngle`]). Any other plane as it is.
    #[must_use]
    pub fn turning_along(mut self, along: Option<bool>) -> PlaneRef {
        if let PlaneRef::AtAngle { along_line, .. } = &mut self {
            *along_line = along;
        }
        self
    }

    /// The way round a plane turned about the sketch line `about` keeps ([`PlaneRef::turning_along`]);
    /// `None` for one that keeps none, turns about something else, or is no such plane.
    pub fn along_line(&self, about: &GeoRef) -> Option<bool> {
        match self.support().unreversed().0 {
            PlaneRef::AtAngle { line: Some(line), along_line, .. } if line.as_ref() == about => *along_line,
            _ => None,
        }
    }

    /// A construction plane with Reverse normal (#30164): the plane seen from its other side, in
    /// the same place, its normal and y axis reversed. What is built on it (a sketch, an offset
    /// plane) turns over with it.
    pub fn reversed(self) -> PlaneRef {
        PlaneRef::Flipped { base: Box::new(self), about_y: false }
    }

    /// The plane an attachment moves, which keeps how it was made; any other plane as it is. An
    /// attachment is always the outermost part, around a reversed plane too.
    pub fn support(&self) -> &PlaneRef {
        if let PlaneRef::Attached { base, .. } = self { base } else { self }
    }

    /// A construction plane's own definition and whether it is reversed ([`PlaneRef::reversed`]):
    /// `Some(about_y)` for a plane seen from its other side, `None` for one as defined.
    pub fn unreversed(&self) -> (&PlaneRef, Option<bool>) {
        match self {
            PlaneRef::Flipped { base, about_y } => (base, Some(*about_y)),
            plane => (plane, None),
        }
    }

    /// The line a [`PlaneRef::from_one_line`] plane goes through; `None` for any other plane, such as
    /// one turned from a picked plane about a line.
    pub fn one_line(&self) -> Option<&GeoRef> {
        let PlaneRef::AtAngle { base, line: Some(line), direction_only: false, .. } = self else { return None };
        matches!(base.as_ref(), PlaneRef::Perpendicular { line: through, .. } if through == line).then_some(line.as_ref())
    }

    /// A sketch's framed state places bodies and sketches, but leaves construction geometry
    /// in its owner's coordinates. Bring just the attachment's foreign points and axes across.
    /// A root construction evaluated in the placed world already sees them there.
    pub fn frame_attachment(&self, doc: &Document, state: &mut std::borrow::Cow<'_, ModelState>, author: u64, frame: &crate::Mat) -> Result<()> {
        let Self::Attached { attachment, .. } = self else { return Ok(()) };
        if doc.occurrences.is_empty() {
            return Ok(());
        }
        let mut previous = None;
        for g in attachment.refs() {
            let (GeoRef::ConstructPoint { feature } | GeoRef::Axis { feature }) = g else { continue };
            if previous == Some(*feature) {
                continue;
            }
            previous = Some(*feature);
            let Some(owner) = doc.feature(feature.0).map(|f| f.component).filter(|c| *c != author) else { continue };
            let inverse = crate::mat_inverse(frame).ok_or_else(|| bad("the attachment frame cannot be inverted"))?;
            let relative = crate::mat_mul(&inverse, &doc.component_transform(owner));
            if let Some(c) = state.to_mut().construct.iter_mut().find(|c| c.feature == feature.0) {
                c.geom = c.geom.placed(&relative);
            }
        }
        Ok(())
    }

    /// The references of a plane built from model geometry.
    pub fn refs_mut(&mut self) -> Vec<&mut GeoRef> {
        match self {
            PlaneRef::Midplane { a, b, .. }
            | PlaneRef::TwoEdges { a, b }
            | PlaneRef::AxisPoint { axis: a, point: b }
            | PlaneRef::SquareToLine { line: a, point: b } => vec![a.as_mut(), b.as_mut()],
            PlaneRef::Perpendicular { plane, line } => vec![plane.as_mut(), line.as_mut()],
            PlaneRef::ThreePoints { a, b, c } => vec![a.as_mut(), b.as_mut(), c.as_mut()],
            PlaneRef::Tangent { face, reference, point, .. } => {
                let mut v = vec![face.as_mut()];
                v.extend(reference.as_deref_mut());
                v.extend(point.as_deref_mut());
                v
            }
            PlaneRef::AlongPath { path, .. } => vec![path.as_mut()],
            PlaneRef::Attached { base, attachment } => {
                let mut refs = base.refs_mut();
                refs.extend(attachment.refs_mut());
                refs
            }
            PlaneRef::ThroughPoint { base, point } => {
                let mut refs = base.refs_mut();
                refs.push(point.as_mut());
                refs
            }
            PlaneRef::AtAngle { base, line, pivot, .. } => {
                let mut v = base.refs_mut();
                v.extend(line.as_deref_mut());
                v.extend(pivot.as_deref_mut());
                v
            }
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => base.refs_mut(),
            _ => Vec::new(),
        }
    }

    pub fn name_picks(&mut self, st: &ModelState) {
        for r in self.refs_mut() {
            r.name_picks(st);
        }
    }

    /// Does resolving it need the model (edges, faces, construction axes and points)?
    pub fn needs_model(&self) -> bool {
        let mut k = self.clone();
        !k.refs_mut().is_empty()
    }
}

#[cfg(test)]
mod words_tests {
    use super::{Asked, words};
    use solidcraft_kernel::datum::DatumRefusal as R;

    /// Each datum refusal reads as the construct asking for it words it (a refusal of another
    /// construct, or one with no words of its own, reads as ops says it).
    #[test]
    fn every_refusal_reads_as_its_construct_words() {
        let rows: [(Asked, R, &str); 22] = [
            (Asked::AxisEdge, R::NotStraight { edge: None }, "the edge is not straight"),
            (Asked::ModelLine, R::NotStraight { edge: None }, "the edge is neither straight nor circular"),
            (Asked::ModelLine, R::NotCircular { edge: None }, "the edge is neither straight nor circular"),
            (Asked::FaceAxis, R::NoAxis { face: None }, "the face is not a cylinder, cone or torus"),
            (Asked::NormalToFace, R::PointOnAxis, "the point is on the face's axis"),
            (Asked::TwoPlanes, R::ParallelPlanes, "the planes are parallel"),
            (Asked::TwoPoints, R::CoincidentPoints, "the two points coincide"),
            (Asked::TwoEdges, R::ParallelLines, "the edges are parallel"),
            (Asked::ThreePlanes, R::ParallelPlanes, "two of the planes are parallel"),
            (Asked::ThreePlanes, R::ParallelLines, "the planes don't meet in a point"),
            (Asked::EdgeAndPlane, R::LineParallelToPlane, "the edge is parallel to the plane"),
            (Asked::CentreEdge, R::NotCircular { edge: None }, "the edge is not circular"),
            (Asked::CentreSketch, R::NotCircular { edge: None }, "is not a circle or arc"),
            (Asked::CentreFace, R::NoCentre { face: None }, "the face is not a sphere or torus"),
            (
                Asked::AlongPath { t: 1.5 },
                R::PastEnd { fraction: 0.5 },
                "t is 1.5: a point along a path is 0 (its start) to 1 (its end) of the way along it",
            ),
            (Asked::PlaneTwoEdges, R::NotCoplanar, "the edges are not in one plane"),
            (Asked::PlaneTwoEdges, R::CollinearPoints, "the edges are on one line"),
            (
                Asked::AxisPoint,
                R::PointOnAxis,
                "the point is on the axis: pick a point off the axis to define a unique plane. For a plane square to the axis through this point, use Plane Through Point, Square To Line",
            ),
            (Asked::ThreePoints, R::CollinearPoints, "the three points are on one line"),
            (Asked::ThreePoints, R::CoincidentPoints, "the three points are on one line"),
            (
                Asked::Tangent,
                R::ReferenceAlongAxis,
                "the reference is square to the face's axis: every plane tangent to the face meets it at a right angle",
            ),
            (
                Asked::Perpendicular,
                R::LineSquareToPlane,
                "the line is square to the plane: every plane through it is perpendicular; pick a line in or along the plane",
            ),
        ];
        for (asked, refusal, expected) in rows {
            assert_eq!(words(asked, &refusal).as_deref(), Some(expected), "{asked:?} {refusal:?}");
        }
        assert_eq!(
            words(Asked::Tangent, &R::NoAxis { face: None }).as_deref(),
            Some("a sphere has no axis to turn the plane about: leave the angle out")
        );
        assert_eq!(words(Asked::Tangent, &R::PointOnAxis).as_deref(), Some("the point is on the face's axis"));
        assert_eq!(words(Asked::TwoPlanes, &R::BehindApex), None);
    }
}
