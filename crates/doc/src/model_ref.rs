//! References to an edge, face, or point of a body by its identity, occurrence path, and
//! persistent topology name (RFC 0025, §4.4). Drawing dimensions, drawing GD&T, and model
//! annotations share these records and [`Status`]. Older records retain their saved body names.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use crate::{BodyId, Document, ModelBody};

/// Document metadata written by a model generator. Keys identify bodies across independent
/// runs, and values are the current build's BodyIds (`{ "feature": 4, "output": 0 }`).
pub const BODY_SOURCE_KEYS: &str = "org.solidcraft.body-source-keys";

/// The body of a geometric reference. An authored source key is optional and is only needed
/// when a generator creates a new design from scratch and can assign different feature IDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelBodyIdentity {
    pub id: BodyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_key: Option<String>,
}

impl ModelBodyIdentity {
    pub(crate) fn valid_source_key(key: &str) -> bool {
        !key.trim().is_empty() && key.len() <= 255 && !key.chars().any(char::is_control)
    }

    fn source_entries(doc: &Document) -> impl Iterator<Item = (&str, BodyId)> {
        doc.metadata.get(BODY_SOURCE_KEYS).and_then(serde_json::Value::as_object).into_iter().flatten().filter_map(|(key, value)| {
            let id = BodyId::deserialize(value).ok()?;
            (id.feature != 0 && Self::valid_source_key(key)).then_some((key.as_str(), id))
        })
    }

    /// Capture the body's stable identity. Only a source key explicitly assigned by the author
    /// is eligible, and each body must have just one key for automatic capture.
    pub fn capture(doc: &Document, body: &ModelBody) -> Option<Self> {
        if body.id.feature == 0 {
            return None;
        }
        let mut keys = Self::source_entries(doc).filter(|(_, id)| *id == body.id);
        let source_key = keys.next().filter(|_| keys.next().is_none()).map(|(key, _)| key.to_owned());
        Some(Self { id: body.id, source_key })
    }

    /// When a generator supplied a stable key, its current mapping is authoritative. A missing
    /// key cannot fall back to a positional ID that another generated body might now occupy.
    pub(crate) fn resolve(&self, doc: &Document) -> Option<BodyId> {
        match &self.source_key {
            Some(key) => {
                let value = doc.metadata.get(BODY_SOURCE_KEYS)?.as_object()?.get(key)?;
                let id = BodyId::deserialize(value).ok()?;
                (id.feature != 0 && Self::valid_source_key(key)).then_some(id)
            }
            None => Some(self.id),
        }
    }
}

/// An edge of a body, by its persistent name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEdge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<ModelBodyIdentity>,
    pub body: String,
    /// The feature that made the body.
    pub origin_feature: u64,
    pub name: String,
    /// The occurrences the body is placed through, from the top; empty for the design's own body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
}

/// A face of a body, by its persistent name, as [`ModelEdge`] names an edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<ModelBodyIdentity>,
    pub body: String,
    /// The feature that made the body.
    pub origin_feature: u64,
    /// The face's persistent name.
    pub name: String,
    /// As [`ModelEdge::path`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
}

/// Which point of an edge a corner is, as the edge runs along its curve: one of its ends, or the
/// middle of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeEnd {
    /// Where the edge starts.
    Start,
    /// Where the edge ends.
    End,
    /// The one end of it that no other edge of its body reaches: a corner of one named edge, as
    /// where a revolved face closes on its axis, a dome's tip (#30320).
    Alone,
    /// The middle of one named straight edge, halfway between its ends (#32542): a dimension's
    /// end dropped on an edge's midpoint.
    Midpoint,
}

/// Which outermost point of a circle or an arc a point is, along the direction its dimension
/// measures (the view's width, its height, or the direction given).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Extreme {
    /// The point that lies least far along the direction: on the left of a horizontal dimension.
    Low,
    /// The point that lies farthest along the direction: on the right of a horizontal dimension.
    High,
}

/// A corner's `end_of_first` as saved: `start` or `end`, or `true` or `false` as the first
/// version of it wrote, where `true` was the end the first edge runs to.
fn end_of_first<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<EdgeEnd>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        End(EdgeEnd),
        Runs(bool),
    }
    Ok(match Option::<Saved>::deserialize(d)? {
        Some(Saved::End(end)) => Some(end),
        Some(Saved::Runs(true)) => Some(EdgeEnd::End),
        Some(Saved::Runs(false)) | None => None,
    })
}

/// A line of a body, by its persistent name: a straight edge (or a round edge seen edge-on), or
/// the axis of a cylinder or cone face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelLine {
    /// A straight edge (or a round edge seen edge-on).
    Edge(ModelEdge),
    /// The axis of a cylinder or cone face.
    Axis(ModelFace),
}

impl ModelLine {
    /// The underlying edge or face reference.
    pub fn reference(&self) -> Reference<'_> {
        match self {
            ModelLine::Edge(edge) => Reference::Edge(edge),
            ModelLine::Axis(face) => Reference::Face(face),
        }
    }

    /// The occurrences its body is placed through, as [`ModelEdge::path`].
    pub fn path(&self) -> &[u64] {
        self.reference().path()
    }

    /// Its body's name, as its definition names it.
    pub fn body(&self) -> &str {
        self.reference().body()
    }
}

/// Saved wrapper for an angle's axis line: `{"axis": face}`, as [`ModelLine::Axis`] is saved. An
/// angle doesn't take a whole [`ModelLine`], whose `{"edge": …}` would be a second saved form of
/// the edge an angle saves bare.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisLine {
    /// A cylinder or cone face whose axis the line is.
    pub axis: ModelFace,
}

/// One line of an angle dimension (#33251): an edge, saved as angles have always saved theirs, or
/// the axis of a cylinder or cone face ([`AxisLine`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AngleArm {
    /// A straight edge (or a round edge seen edge-on).
    Edge(ModelEdge),
    /// The axis of a cylinder or cone face.
    Axis(AxisLine),
}

impl AngleArm {
    /// The axis of the cylinder or cone `face` lies on.
    pub fn axis(face: ModelFace) -> AngleArm {
        AngleArm::Axis(AxisLine { axis: face })
    }

    /// The edge or face it names.
    pub fn reference(&self) -> Reference<'_> {
        match self {
            AngleArm::Edge(edge) => Reference::Edge(edge),
            AngleArm::Axis(line) => Reference::Face(&line.axis),
        }
    }

    /// Its body's name, for a rename of the body.
    pub fn body_mut(&mut self) -> &mut String {
        match self {
            AngleArm::Edge(edge) => &mut edge.body,
            AngleArm::Axis(line) => &mut line.axis.body,
        }
    }
}

impl From<ModelEdge> for AngleArm {
    fn from(edge: ModelEdge) -> AngleArm {
        AngleArm::Edge(edge)
    }
}

impl From<ModelLine> for AngleArm {
    fn from(line: ModelLine) -> AngleArm {
        match line {
            ModelLine::Edge(edge) => AngleArm::Edge(edge),
            ModelLine::Axis(face) => AngleArm::axis(face),
        }
    }
}

/// A point of one body: a corner, the end its named edges share, with `centre` the centre of the
/// circle or arc its one named edge is, with `end_of_first` midpoint the middle of its one named
/// straight edge, or with `extreme` that circle's or arc's outermost point along the direction its
/// dimension measures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyPoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<ModelBodyIdentity>,
    pub body: String,
    /// The feature that made the body.
    pub origin_feature: u64,
    /// The persistent names of the edges that meet there, or of the circle or arc.
    pub edges: Vec<String>,
    /// The centre of the circle or arc `edges` names, not a corner.
    #[serde(default, skip_serializing_if = "is_false")]
    pub centre: bool,
    /// Of a corner whose named edges share more than one end (the two halves of a hole's rim,
    /// whose vertices have no other edge): which end of the first named edge it is. Without it
    /// such a corner reads ambiguous, as it did before it was saved. Of a corner of one named edge,
    /// [`EdgeEnd::Alone`]: the end of it no other edge reaches, or [`EdgeEnd::Midpoint`]: its middle.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "end_of_first")]
    pub end_of_first: Option<EdgeEnd>,
    /// The outermost point of the circle or arc its one named edge is, the least or the farthest
    /// along the direction its dimension measures: where a dimension across a round edge seen face
    /// on ends, which no corner marks (#28247). Only a dimension with a direction of its own
    /// (horizontal, vertical or along one) has such a point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extreme: Option<Extreme>,
    /// The unit direction in the design `extreme` was picked along (#36404): its view may be
    /// reversed later, and the dimension then measures the other way, but the point stays on the
    /// side of the circle it was picked on. A record saved before it has none, and reads `extreme`
    /// along the dimension's direction as it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extreme_along: Option<[f64; 3]>,
    /// As [`ModelEdge::path`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
}

/// Two named lines whose intersection defines a virtual sharp point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineIntersection {
    pub a: ModelLine,
    pub b: ModelLine,
}

/// Saved wrapper for a line-intersection point: `{"intersection": {"a": …, "b": …}}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntersectionPoint {
    pub intersection: LineIntersection,
}

/// Where a named edge crosses the cutting plane of the section view the point is read on: a corner
/// the section draws, as where its cut crosses a hole's rim, which is no vertex of the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeCrossing {
    pub edge: ModelEdge,
    /// Where it was picked, in the design's frame: of the edge's crossings, the one nearest here.
    /// A circle crosses a plane through its centre twice, once on each side.
    pub near: Vec3,
}

/// Saved wrapper for an edge-crossing point: `{"crossing": {"edge": …, "near": […]}}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossingPoint {
    pub crossing: EdgeCrossing,
}

/// A named point: a corner or circle/arc centre on one body ([`BodyPoint`]), the virtual sharp
/// where two named lines intersect ([`IntersectionPoint`]), or where a named edge crosses a
/// section's cutting plane ([`CrossingPoint`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ModelPoint {
    Body(BodyPoint),
    Intersection(Box<IntersectionPoint>),
    Crossing(CrossingPoint),
}

impl ModelPoint {
    /// A virtual sharp at the intersection of two named lines.
    pub fn intersection(a: ModelLine, b: ModelLine) -> ModelPoint {
        ModelPoint::Intersection(Box::new(IntersectionPoint { intersection: LineIntersection { a, b } }))
    }

    /// Whether this point names the centre of a circle or arc.
    pub fn is_centre(&self) -> bool {
        matches!(self, ModelPoint::Body(point) if point.centre)
    }

    /// Where the named `edge` crosses the cutting plane of the section it is read on, the crossing
    /// nearest `near`.
    pub fn crossing(edge: ModelEdge, near: Vec3) -> ModelPoint {
        ModelPoint::Crossing(CrossingPoint { crossing: EdgeCrossing { edge, near } })
    }

    /// The underlying model references this point depends on: one for a corner or centre, two
    /// (one per line) for a line intersection, the edge for a crossing.
    pub fn references(&self) -> Vec<Reference<'_>> {
        match self {
            ModelPoint::Body(point) => vec![Reference::Point(point)],
            ModelPoint::Intersection(point) => vec![point.intersection.a.reference(), point.intersection.b.reference()],
            ModelPoint::Crossing(point) => vec![Reference::Edge(&point.crossing.edge)],
        }
    }
}

/// Where a dimension, or a balloon's edge, stands with the model.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Measured.
    Ok,
    /// Measured, and showing the text given instead of its number.
    Overridden,
    /// A name finds several things, and none is chosen: at most [`MAX_CANDIDATES`](crate::drawing::dimension::MAX_CANDIDATES) of them, in
    /// the model's order.
    Ambiguous(Vec<Candidate>),
    /// A feature it depends on is suppressed or rolled back.
    Suppressed,
    /// A feature it depends on failed: why. It comes back when that feature works again.
    Failed(String),
    /// What it measures is gone: why, and at most [`MAX_CANDIDATES`](crate::drawing::dimension::MAX_CANDIDATES) leads to what took its place,
    /// offered and never taken.
    Lost(String, Vec<Candidate>),
    /// Found, but the view can't measure it so: why (such as an angle to a line the view sees
    /// end-on).
    Unmeasurable(String),
}

impl Status {
    /// Lost, and why, with no leads: its body or occurrence is gone, or its edges no longer meet.
    pub(crate) fn lost(why: impl Into<String>) -> Status {
        Status::Lost(why.into(), Vec::new())
    }
}

/// One of the things an ambiguous name finds, or a lead a lost one lists.
#[derive(Clone, Debug, PartialEq)]
pub enum Candidate {
    /// An edge of the body, by its index (as a `{body, index}` reference names it).
    Edge { body: String, index: usize },
    /// A point where the named edges meet, in the design's frame.
    Corner(Vec3),
    /// A face of the body, by its index (as a `{body, index}` face pick names it).
    Face { body: String, index: usize },
}

/// One model reference a record keeps ([`DimensionKind::references`](crate::drawing::dimension::DimensionKind::references), a note's anchor's), for
/// [`Document::finds_one`](crate::Document::finds_one), its path and what it covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reference<'a> {
    Edge(&'a ModelEdge),
    Point(&'a BodyPoint),
    Face(&'a ModelFace),
}

impl<'a> Reference<'a> {
    pub fn identity(self) -> Option<&'a ModelBodyIdentity> {
        match self {
            Reference::Edge(edge) => edge.identity.as_ref(),
            Reference::Point(point) => point.identity.as_ref(),
            Reference::Face(face) => face.identity.as_ref(),
        }
    }

    pub fn origin_feature(self) -> u64 {
        match self {
            Reference::Edge(edge) => edge.origin_feature,
            Reference::Point(point) => point.origin_feature,
            Reference::Face(face) => face.origin_feature,
        }
    }

    /// The occurrences its body is placed through, as [`ModelEdge::path`].
    pub fn path(self) -> &'a [u64] {
        match self {
            Reference::Edge(edge) => &edge.path,
            Reference::Point(point) => &point.path,
            Reference::Face(face) => &face.path,
        }
    }

    /// Its body's name, as its definition names it.
    pub fn body(self) -> &'a str {
        match self {
            Reference::Edge(edge) => &edge.body,
            Reference::Point(point) => &point.body,
            Reference::Face(face) => &face.body,
        }
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}
