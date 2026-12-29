//! References to the model by persistent name (RFC 0025, §4.4): an edge, a face or a point of a
//! body, by its name, the feature that made the body and its occurrence path, and where such a
//! reference stands with the model now ([`Status`]). Drawing dimensions, drawing GD&T and model
//! annotations keep the same records; `drawing::dimension` re-exports them, and their saved shape is
//! the one drawings have always written.

use cad_values::Vec3;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

/// An edge of a body, by its persistent name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEdge {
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
    /// The centre of a slot, halfway between the centres of its two round ends, which are the two
    /// edges named (#38838).
    SlotCentre,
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

/// One outline (silhouette) line of a cylinder or a cone, as a view draws it: the face it is of, by
/// name, and which of its two lines it is, by the way that line faces on the body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelOutline {
    pub face: ModelFace,
    /// The way the line faces, a vector in the body's own frame (the frame its faces' surfaces are
    /// read in, before the placement of the occurrences it is in): the surface's outward normal
    /// square to its axis where the line was picked. Of the two lines the view shows, the one
    /// facing nearer this is meant, so the choice follows the occurrences the body is placed through
    /// when they are moved or turned, and the view when it is turned about. A change inside the body (a
    /// move or rotate feature, a sketch edit) that turns the surface's axis takes this way along by the
    /// smallest turn from [`ModelOutline::axis`]. When both lines face equally near, a cylinder reads
    /// either, as they run the same way; of a cone's none is chosen.
    #[serde(deserialize_with = "toward")]
    pub toward: [f64; 3],
    /// The direction of the surface's axis in the body's own frame as it was when the line was
    /// picked, a vector kept with its sign: what tells how far the shape was turned inside its body
    /// since. A cylinder's axis counts up to its sign (the same rod built from the other end is the same
    /// shape); a cone's does not, and one turned about end for end asks for its line to be picked again.
    /// A turn about the axis itself is not detected, and for a cone it swaps the values of its two lines.
    #[serde(deserialize_with = "axis")]
    pub axis: [f64; 3],
}

/// Three finite numbers as the file has them, a field `what` of an outline.
fn three_numbers<'de, D: Deserializer<'de>>(d: D, what: &str) -> std::result::Result<[f64; 3], D::Error> {
    let shape = || D::Error::custom(format!("an outline's `{what}` is [x, y, z], three finite numbers"));
    let v = serde_json::Value::deserialize(d)?;
    let list = v.as_array().filter(|list| list.len() == 3).ok_or_else(shape)?;
    let mut out = [0.0; 3];
    for (slot, n) in out.iter_mut().zip(list) {
        *slot = n.as_f64().filter(|n| n.is_finite()).ok_or_else(shape)?;
    }
    Ok(out)
}

/// An outline's `toward` as the file has it.
fn toward<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<[f64; 3], D::Error> {
    three_numbers(d, "toward")
}

/// An outline's `axis` as the file has it.
fn axis<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<[f64; 3], D::Error> {
    three_numbers(d, "axis")
}

/// An outline as saved where a line is named: `{"outline": {face, toward, axis}}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutlineRef {
    pub outline: ModelOutline,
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

/// One line of an angle dimension (#33251): an edge, saved as angles have always saved theirs, the
/// axis of a cylinder or cone face ([`AxisLine`]), or an outline line of one ([`OutlineRef`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum AngleArm {
    /// A straight edge (or a round edge seen edge-on).
    Edge(ModelEdge),
    /// The axis of a cylinder or cone face.
    Axis(AxisLine),
    /// An outline (silhouette) line of a cylinder or cone face.
    Outline(OutlineRef),
}

impl<'de> Deserialize<'de> for AngleArm {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        if v.get("outline").is_some() {
            return OutlineRef::deserialize(v).map(AngleArm::Outline).map_err(D::Error::custom);
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Edge(ModelEdge),
            Axis(AxisLine),
        }
        Saved::deserialize(v)
            .map(|saved| match saved {
                Saved::Edge(edge) => AngleArm::Edge(edge),
                Saved::Axis(line) => AngleArm::Axis(line),
            })
            .map_err(|_| D::Error::custom("data did not match any variant of untagged enum AngleArm"))
    }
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
            AngleArm::Outline(line) => Reference::Face(&line.outline.face),
        }
    }

    /// Its body's name, for a rename of the body.
    pub fn body_mut(&mut self) -> &mut String {
        match self {
            AngleArm::Edge(edge) => &mut edge.body,
            AngleArm::Axis(line) => &mut line.axis.body,
            AngleArm::Outline(line) => &mut line.outline.face.body,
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
/// straight edge or slot centre the middle of the slot whose round ends its two named edges are, or
/// with `extreme` that circle's or arc's outermost point along the direction its
/// dimension measures.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyPoint {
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
    /// With [`EdgeEnd::SlotCentre`], no corner: the middle between the centres of the two arcs named.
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

/// A drawing's centre annotation as a point of a chain or a set, by its id: saved as a distance
/// between centres saves the same ends (`{"mark": id}`, `{"line_end": {"line": id, "end": 0}}`,
/// `{"circle": id}`), and found again through the annotation's own references each time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CentrePoint {
    /// A centre mark's centre.
    Mark(#[serde(with = "crate::ids")] u64),
    /// One of a centre line's own ends, `end` 0 for `a` and 1 for `b`.
    LineEnd {
        #[serde(with = "crate::ids")]
        line: u64,
        end: u8,
    },
    /// A pitch circle's centre.
    Circle(#[serde(with = "crate::ids")] u64),
}

impl CentrePoint {
    /// The centre annotation it is, by id.
    pub fn annotation(&self) -> u64 {
        match self {
            CentrePoint::Mark(id) | CentrePoint::LineEnd { line: id, .. } | CentrePoint::Circle(id) => *id,
        }
    }
}

/// A named point: a corner or circle/arc centre on one body ([`BodyPoint`]), the virtual sharp
/// where two named lines intersect ([`IntersectionPoint`]), where a named edge crosses a section's
/// cutting plane ([`CrossingPoint`]), or, in a drawing's chain or set only, a centre annotation's
/// point ([`CentrePoint`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ModelPoint {
    Body(BodyPoint),
    Intersection(IntersectionPoint),
    Crossing(CrossingPoint),
    Centre(CentrePoint),
}

impl ModelPoint {
    /// A virtual sharp at the intersection of two named lines.
    pub fn intersection(a: ModelLine, b: ModelLine) -> ModelPoint {
        ModelPoint::Intersection(IntersectionPoint { intersection: LineIntersection { a, b } })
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
    /// (one per line) for a line intersection, the edge for a crossing. A centre annotation's are
    /// the annotation's.
    pub fn references(&self) -> Vec<Reference<'_>> {
        match self {
            ModelPoint::Body(point) => vec![Reference::Point(point)],
            ModelPoint::Intersection(point) => vec![point.intersection.a.reference(), point.intersection.b.reference()],
            ModelPoint::Crossing(point) => vec![Reference::Edge(&point.crossing.edge)],
            ModelPoint::Centre(_) => Vec::new(),
        }
    }

    /// The centre annotation it is, by id, if it is one.
    pub fn annotation(&self) -> Option<u64> {
        match self {
            ModelPoint::Centre(point) => Some(point.annotation()),
            ModelPoint::Body(_) | ModelPoint::Intersection(_) | ModelPoint::Crossing(_) => None,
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
