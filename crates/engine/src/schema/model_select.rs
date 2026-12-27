//! Contract and reply of `model.select`, `cmd/model_select.rs` (RFC #32260, PR 2): one face and edge
//! query that every host (MCP, the CLI, the Python and TypeScript clients, scripts) shares.

use schemars::JsonSchema;
use serde::Deserialize;

use super::types::{Direction3, IdOrName};

/// The most face names `adjacent_to` takes.
pub const MAX_ADJACENT: usize = 16;

/// The most candidates a refusal names one by one; the rest are counted.
pub const MAX_NAMED: usize = 50;

/// What to find.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectKind {
    Face,
    Edge,
}

/// How many matches the call accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectMode {
    /// Every match, none included.
    #[default]
    All,
    /// Exactly one match. None, or more than one, refuses the call, naming every candidate with
    /// what tells them apart; the first is never picked.
    One,
}

/// The geometry a face or an edge lies on, as `model.faces` (`surface_type`) and the kernel name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GeometryType {
    /// A face on a plane.
    Plane,
    /// A face on a cylinder.
    Cylinder,
    /// A face on a cone.
    Cone,
    /// A face on a sphere.
    Sphere,
    /// A face on a torus.
    Torus,
    /// A face or an edge held as a B-spline or NURBS.
    Spline,
    /// A straight edge.
    Line,
    /// A circular edge, whole or an arc.
    Circle,
    /// An elliptical edge, whole or an arc.
    Ellipse,
    /// An edge of straight pieces end to end.
    Polyline,
    /// Any other face or edge.
    Other,
}

/// A range of a measure: either end may be left out. Both ends count as inside.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct Range {
    /// The least value kept.
    #[serde(default)]
    pub min: Option<f64>,
    /// The greatest value kept.
    #[serde(default)]
    pub max: Option<f64>,
}

/// Find faces or edges of the model by what they are and where they lie, on one consistent state
/// of the design, and return their persistent names. Every filter given must hold; `furthest`
/// applies last, to what the others kept.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SelectParams {
    /// `face` or `edge`.
    pub kind: SelectKind,
    /// Only this body (default: every solid body; mesh bodies have no faces or edges to name).
    #[serde(default)]
    #[schemars(length(min = 1, max = 512))]
    pub body: Option<String>,
    /// Only faces or edges on this geometry: plane, cylinder, cone, sphere, torus, spline or other
    /// for a face; line, circle, ellipse, polyline, spline or other for an edge.
    #[serde(default, rename = "type")]
    pub geometry: Option<GeometryType>,
    /// Faces only: planar faces whose outward normal points this way (within `angle_tolerance`).
    #[serde(default)]
    pub normal: Option<Direction3>,
    /// Faces: cylindrical and conical faces whose axis runs this way, either sense. Edges:
    /// straight edges that run this way and circular edges whose axis does, either sense.
    #[serde(default)]
    pub axis: Option<Direction3>,
    /// Keep only what lies furthest along this direction (`[0, 0, 1]`: the highest; `[0, 0, -1]`:
    /// the lowest): the candidates whose furthest point along it is greatest. Of faces tied
    /// there, those whose outward normal at that point is this direction win where any does (a
    /// box's top, not the sides that meet it at the top edge; a cylinder's side along a radial
    /// direction, not its caps); of edges tied there, those whose nearest point is furthest too.
    /// Ties that are left are all kept. A face is measured on its boundary, where a plane's,
    /// cylinder's or cone's extremes lie, so it must be one of those (filter by `type` first).
    /// Straight and circular edges are measured in closed form; other curves are sampled, and
    /// `reach_slack` says by how much the reach may then be short.
    #[serde(default)]
    pub furthest: Option<Direction3>,
    /// Only faces this feature made (a pattern's or mirror's copy counts as the copy's), and the
    /// edges of such faces: the feature's id or name.
    #[serde(default)]
    pub feature: Option<IdOrName>,
    /// Faces only: the area range (mm²).
    #[serde(default)]
    pub area: Option<Range>,
    /// Edges only: the length range (mm).
    #[serde(default)]
    pub length: Option<Range>,
    /// Faces: those that share an edge with every face named here. Edges: those that bound every
    /// face named here (two names: the edges between those two faces). Persistent face names, as
    /// `model.faces` and this command return them, of the body searched (1 to 16).
    #[serde(default)]
    #[schemars(length(min = 1, max = 16))]
    pub adjacent_to: Option<Vec<String>>,
    /// How far a direction in `normal` or `axis` may be off, in degrees (default 0.5, at most 45).
    #[serde(default)]
    pub angle_tolerance: Option<f64>,
    /// `all` (default) returns every match; `one` returns exactly one or refuses, naming every
    /// candidate and what tells them apart.
    #[serde(default)]
    pub mode: Option<SelectMode>,
}

/// The feature that made a face, as its name says.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct MadeBy {
    /// The feature's id.
    pub id: u64,
    /// Its name; `null` when the design has no feature of that id (one deleted since).
    pub name: Option<String>,
}

/// One face or edge found.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct Selected {
    /// The body it is on.
    pub body: String,
    /// Its persistent name: what fillets, sketches on faces, `face.delete` and other commands take,
    /// and what stays with it through upstream edits. `null` when it has none.
    pub name: Option<String>,
    /// Its index on the body, which changes when the body is rebuilt differently.
    pub index: usize,
    /// A point on it that picks it: a face's interior point, an edge's midpoint.
    pub point: Option<[f64; 3]>,
    /// The geometry it lies on.
    #[serde(rename = "type")]
    pub geometry: GeometryType,
    /// A face's area (mm²).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<f64>,
    /// An edge's length (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    /// A planar face's outward unit normal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
    /// A cylindrical or conical face's axis, a straight edge's direction from its start to its
    /// end, or a circular edge's axis (unit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<[f64; 3]>,
    /// With `furthest`: how far along that direction its furthest point lies (mm from the origin).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<f64>,
    /// With `furthest`: how far along that direction its nearest point lies (mm from the origin).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach_nearest: Option<f64>,
    /// With `furthest`: how far `reach` may be short of the exact value (mm): 0 when every edge it
    /// was measured on is straight or circular, else the sampling chord of the other curves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach_slack: Option<f64>,
    /// The feature that made it (a face), as its name says; for an edge, the features that made
    /// the faces it bounds.
    pub made_by: Vec<MadeBy>,
    /// Whether the name follows the face's exact history (a face; `false` when it was worked out
    /// from the geometry).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_exact: Option<bool>,
}

/// What `model.select` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SelectResult {
    /// What was searched for.
    pub kind: SelectKind,
    /// How many matched.
    pub count: usize,
    /// The matches, by body in the model's order and then by index. With `mode: one`, exactly one.
    pub matches: Vec<Selected>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
