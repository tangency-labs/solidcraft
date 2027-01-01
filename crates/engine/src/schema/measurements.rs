//! Contracts and result types for the kept measurement commands in `cmd/measurements.rs` (#39287).

use schemars::JsonSchema;
use serde::de::{Error as _, IntoDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_doc::ids::ObjectId;

use super::section::Plane;
use super::types::{LengthExpr, Point3, present};

/// What a kept measurement measures of its items, as `inspect.measure` gives it. Two items:
/// `distance` (the closest), `center_distance` (between centres or axes), `max_distance` (the
/// farthest) and `angle`. One item: `diameter` and `radius` (a circle, an arc, a round face),
/// `length` (an edge), `area` (a face), `volume` (a closed body), `angle` (an arc's sweep) and
/// `cut_area` (where the plane `cut` cuts a closed body).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementValue {
    Distance,
    CenterDistance,
    MaxDistance,
    Angle,
    Diameter,
    Radius,
    Length,
    Area,
    Volume,
    CutArea,
}

/// The kind of thing a kept measurement measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementItemKind {
    Face,
    Edge,
    Body,
}

/// An item's `type`. A section's cut face, and its edges and corners, are refused with the reason:
/// `inspect.measure` takes them.
fn kept_kind<'de, D: Deserializer<'de>>(given: D) -> Result<MeasurementItemKind, D::Error> {
    let word = String::deserialize(given)?;
    if matches!(word.as_str(), "cut_face" | "cut_edge" | "cut_vertex") {
        return Err(D::Error::custom(format!("{}: keep the area of a cut as `cut_area` of the body", crate::cut_face::NOT_KEPT)));
    }
    MeasurementItemKind::deserialize(IntoDeserializer::<D::Error>::into_deserializer(word.as_str()))
}

/// A face, an edge or a whole body to measure.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementPick {
    #[serde(rename = "type", deserialize_with = "kept_kind")]
    pub kind: MeasurementItemKind,
    /// The body, as the design shows it (`model.info`): one placement of a component's body.
    pub body: String,
    /// A point on the face or edge (mm), where the design shows it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point3")]
    pub at: Option<Point3>,
    /// The face or edge by its index (`model.faces`, `model.edges`), in place of `at` or with it.
    /// Only for this call: the design keeps the lasting name.
    #[serde(default)]
    pub index: Option<usize>,
}

/// The plane that cuts the body of a `cut_area`: a `plane` as `inspect.section.measure` takes it,
/// or a plane of the `section` on show.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementCut {
    /// XY/XZ/YZ, construction name/id, or {origin?,normal}. The measurement follows a construction
    /// plane; any other plane stays where it is in the component of the body.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Plane")]
    pub plane: Option<Plane>,
    /// Signed distance against the plane's normal, in design units or an expression, which is
    /// kept. It can't use what is measured in the model.
    pub offset: Option<LengthExpr>,
    /// World coordinate on a named plane's normal axis; mutually exclusive with offset.
    pub at: Option<LengthExpr>,
    /// In place of `plane`: a plane of the section on show, by its id (`inspect.section`). One of a
    /// saved section that follows something is followed.
    pub section: Option<u64>,
    /// With `section`: a point on the cut (mm). A slice cuts twice, and this says which cut it is.
    pub point: Option<Point3>,
}

/// Keep a measurement with the design. What is measured is saved, never the number:
/// `measurement.list` measures it again in the design as it is then.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementAddParams {
    /// Its name (1 to 128 characters). Default: what it measures and a number, such as `Distance 1`.
    #[serde(default)]
    pub name: Option<String>,
    pub value: MeasurementValue,
    /// The one or two things to measure.
    #[schemars(length(min = 1, max = 2))]
    pub items: Vec<MeasurementPick>,
    /// For `cut_area`, and only for it: the plane that cuts the body.
    #[serde(default)]
    pub cut: Option<MeasurementCut>,
}

/// Measure every kept measurement in the design as it is shown now (takes nothing).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementListParams {}

/// Rename a kept measurement, or pick what it measures again.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementEditParams {
    /// The measurement's id.
    pub measurement: u64,
    /// Its new name (1 to 128 characters).
    #[serde(default)]
    pub name: Option<String>,
    /// The things to measure from now on, as in `measurement.add`: for one that is lost.
    #[serde(default)]
    #[schemars(length(min = 1, max = 2))]
    pub items: Option<Vec<MeasurementPick>>,
    /// The plane to cut the body with from now on, as in `measurement.add`.
    #[serde(default)]
    pub cut: Option<MeasurementCut>,
}

/// Delete a kept measurement.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementDeleteParams {
    /// The measurement's id.
    pub measurement: u64,
}

/// Where a kept measurement, or one of its items, stands in the design now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementState {
    /// Found and measured.
    Ok,
    /// Not in the model now but still in the design: the history marker, a suppression or another
    /// configuration leaves it out. It comes back by itself.
    NotNow,
    /// Deleted or replaced: nothing makes it any more.
    Lost,
    /// It is there but could not be measured.
    Unchecked,
}

/// One thing a kept measurement measures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementItem {
    /// `face`, `edge` or `body`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The body as the design shows it now; for one that is not there, its own name.
    pub body: String,
    /// The face or edge by its index now (`model.faces`, `model.edges`). Absent for a body, and
    /// for one that is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// The point of the face or edge that was picked, or the nearest one now (mm), where the
    /// design shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// The lasting name of the face or edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The placement it is measured in: occurrence ids from the top. Absent at the design's root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<Vec<u64>>,
    pub state: MeasurementState,
}

/// The plane that cuts the body of a kept `cut_area`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementCutPlane {
    /// The construction plane, axis, face or edge it follows, by name. Absent: it stays where it is
    /// in the component of the body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follows: Option<String>,
    /// How far it is moved against its normal: a length, or an expression.
    pub offset: String,
    /// A point on it now (mm), where the design shows it. Absent when it is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<[f64; 3]>,
    /// Its unit normal now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f64; 3]>,
}

/// A kept measurement measured now. Only one whose `state` is `ok` has a number, in the field its
/// unit names; any other says `why` and never the number it had before.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementRow {
    #[schemars(with = "u64")]
    pub id: ObjectId,
    pub name: String,
    /// What it measures, as `measurement.add` takes it.
    pub value: String,
    pub state: MeasurementState,
    /// A distance, diameter, radius or length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mm: Option<f64>,
    /// An angle, in degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deg: Option<f64>,
    /// An area.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mm2: Option<f64>,
    /// A volume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mm3: Option<f64>,
    /// Whether the number was read off the exact shape (`false`: off the display mesh, so it is
    /// only about right). A mesh body's triangles are its exact shape.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<bool>,
    /// A distance: where it starts on the first item (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<[f64; 3]>,
    /// A distance: where it ends on the second item (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<[f64; 3]>,
    /// Why there is no number, in words that name no id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The measurement as a read-only parameter. Its value can be another one than the row's own
    /// number, which is of the design as it is shown now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter: Option<MeasurementParameter>,
    pub items: Vec<MeasurementItem>,
    /// The plane of a `cut_area`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<MeasurementCutPlane>,
}

/// A kept measurement as a read-only parameter: expressions of the steps after `after` can use it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementParameter {
    /// Its name in expressions. Absent when it is no parameter: `why` says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The step of the timeline it is measured after, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// That step's feature id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<u64>,
    /// What it is there: mm, degrees, mm² or mm³, as the row's own number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Why it has no value, or can't be a parameter. What uses it stops with this reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// The result of `measurement.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementList {
    /// In the order they were added.
    pub measurements: Vec<MeasurementRow>,
}

/// The result of `measurement.delete`: the id that was removed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementDeleted {
    #[schemars(with = "u64")]
    pub deleted: ObjectId,
}
