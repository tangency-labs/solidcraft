//! Contracts and result types for the kept measurement commands in `cmd/measurements.rs` (#39287).

use schemars::JsonSchema;
use serde::de::{Error as _, IntoDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_doc::ids::ObjectId;

use super::component::About;
use super::component_link::ComponentRef;
use super::types::{Point3, present};

/// What a kept measurement measures of its items, as `inspect.measure` gives it. Two items:
/// `distance` (the closest), `center_distance` (between centres or axes), `max_distance` (the
/// farthest) and `angle`. One item: `diameter` and `radius` (a circle, an arc, a round face),
/// `length` (an edge), `area` (a face), `volume` (a closed body) and `angle` (an arc's sweep).
///
/// One or more bodies, or one component with everything in it, as `component.properties` gives
/// them: `mass`, `volume`, `surface_area`, `center_of_mass`, `center_of_volume` (the centre if all
/// bodies had one density), `inertia` (about the centre of mass, or what `about` names),
/// `principal_moments` and `radii_of_gyration` (both about the centre of mass). One flat face, and
/// with a straight edge along it the X axis: `second_moments_of_area` about its centroid.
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
    Mass,
    SurfaceArea,
    CenterOfMass,
    CenterOfVolume,
    Inertia,
    PrincipalMoments,
    RadiiOfGyration,
    SecondMomentsOfArea,
}

/// The kind of thing a kept measurement measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementItemKind {
    Face,
    Edge,
    Body,
    /// A placed component with everything in it, or the whole design.
    Component,
}

/// An item's `type`. A section's cut face, and its edges and corners, are refused with the reason:
/// `inspect.measure` takes them.
fn kept_kind<'de, D: Deserializer<'de>>(given: D) -> Result<MeasurementItemKind, D::Error> {
    let word = String::deserialize(given)?;
    if matches!(word.as_str(), "cut_face" | "cut_edge" | "cut_vertex") {
        return Err(D::Error::custom(crate::cut_face::NOT_KEPT));
    }
    MeasurementItemKind::deserialize(IntoDeserializer::<D::Error>::into_deserializer(word.as_str()))
}

/// A face, an edge, a whole body or a component to measure.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementPick {
    #[serde(rename = "type", deserialize_with = "kept_kind")]
    pub kind: MeasurementItemKind,
    /// The body, as the design shows it (`model.info`): one placement of a component's body. Every
    /// type but `component` needs it.
    #[serde(default)]
    pub body: Option<String>,
    /// `component`: which one, by id or name; 0, or neither this nor `occurrence`, is the whole
    /// design. Its first placement is measured.
    #[serde(default)]
    pub component: Option<ComponentRef>,
    /// `component`: the placement to measure in place of the first, as occurrence ids from the top.
    #[serde(default)]
    pub occurrence: Option<Vec<u64>>,
    /// A point on the face or edge (mm), where the design shows it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point3")]
    pub at: Option<Point3>,
    /// The face or edge by its index (`model.faces`, `model.edges`), in place of `at` or with it.
    /// Only for this call: the design keeps the lasting name.
    #[serde(default)]
    pub index: Option<usize>,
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
    /// The things to measure: one or two, or for what `component.properties` gives any number of
    /// bodies.
    #[schemars(length(min = 1, max = 1000))]
    pub items: Vec<MeasurementPick>,
    /// `inertia`: what it is about, as `component.properties` takes it. Default: the centre of
    /// mass. A picked edge or face must be on the component measured. A vertex, a sketch line and
    /// a component's origin have no lasting name yet and are refused.
    #[serde(default)]
    pub about: Option<About>,
    /// Show it in the model view, as `measurement.callout` does. Default: false.
    #[serde(default)]
    pub show_callout: bool,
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
    #[schemars(length(min = 1, max = 1000))]
    pub items: Option<Vec<MeasurementPick>>,
    /// `inertia`: what it is about from now on, as in `measurement.add`. With `items` and without
    /// this it is about the centre of mass.
    #[serde(default)]
    pub about: Option<About>,
}

/// Show, hide or place a kept measurement without resolving its references.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeasurementCalloutParams {
    pub measurement: u64,
    pub visible: bool,
    /// Left to right, top to bottom (0 to 1). Omit to keep the current placement.
    #[serde(default)]
    pub position: Option<[f32; 2]>,
}

/// The presentation of one kept measurement after the change.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementCallout {
    #[schemars(with = "u64")]
    pub measurement: ObjectId,
    pub visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 2]>,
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
    /// `face`, `edge`, `body` or `component`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The body as the design shows it now; for one that is not there, its own name. A component:
    /// its placement's name, or the design's.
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

/// One number of a kept measurement that has several.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementPart {
    /// `x`, `y`, `z` of a centre; `xx`, `yy`, `zz`, `xy`, `yz`, `xz` of the inertia (the products as
    /// the tensor has them); `p1`, `p2`, `p3` of the principal axes, smallest moment first; `xx`,
    /// `yy`, `xy` of the second moments of area (`xy` is the product).
    pub part: String,
    pub value: f64,
    /// `mm`, `g·mm²` or `mm⁴`.
    pub unit: String,
}

/// What a kept moment of inertia is about, where the design shows it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementAbout {
    /// `center_of_mass`, `point`, `axis`, `item`, `construction_point` or `construction_axis`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The point, or one on the axis (mm). Absent for the centre of mass, and for what is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// Along the axis: a unit vector.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub along: Option<[f64; 3]>,
    /// The construction point or axis, or the body of the picked edge or face, by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `item`: `edge` or `face`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_callout: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callout_position: Option<[f32; 2]>,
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
    /// A mass, in grams.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g: Option<f64>,
    /// A moment of inertia about an axis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g_mm2: Option<f64>,
    /// The numbers of a centre, an inertia, principal moments, radii of gyration or second moments
    /// of area, in the design's coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<MeasurementPart>>,
    /// A moment of inertia: what it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<MeasurementAbout>,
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
    /// What it is there: mm, degrees, mm², mm³, g or g·mm², as the row's own number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Of one with several numbers: each by its name in expressions (`Balance.x`). A centre and an
    /// inertia are in the coordinates of the component measured, where its features are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<MeasurementParameterValue>>,
    /// Why it has no value, or can't be a parameter. What uses it stops with this reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One number of a kept measurement as a read-only parameter.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeasurementParameterValue {
    pub name: String,
    pub value: f64,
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
