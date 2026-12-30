//! The I/O schemas of the saved connector ports (`port.*`) and routing clips (`route.clip.*`)
//! (#32651). A route's anchor names one by its `port` or `clip` (`schema/route_check.rs`).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::ports::{ClipKind, PortKind};

use super::motion::require;
use super::motion_trace::{point_schema, some_occurrence, some_point};
use super::route_check::{anchor_occurrence_schema, id_or_name};
use super::routes::RouteAnchorBroken;
use super::types::present;

pub(super) fn port_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    id_or_name(d, "port")
}

pub(super) fn port_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "A saved connector port, by id (a number) or name (its reference designator).", "type": ["number", "string"]})
}

pub(super) fn clip_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    id_or_name(d, "clip")
}

pub(super) fn clip_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "A saved routing clip, by id (a number) or name.", "type": ["number", "string"]})
}

fn port_required(schema: &mut Schema) {
    require(schema, "port");
}

fn clip_required(schema: &mut Schema) {
    require(schema, "clip");
}

fn port_place_and_kind_required(schema: &mut Schema) {
    ["occurrence", "point", "exit_dir"].into_iter().for_each(|key| require(schema, key));
    schema.insert("anyOf".into(), json!([{"required": ["kind"]}, {"required": ["catalog"]}]));
}

fn clip_place_and_size_required(schema: &mut Schema) {
    ["occurrence", "point", "axis", "kind", "bore_id_mm"].into_iter().for_each(|key| require(schema, key));
}

fn both_ports_required(schema: &mut Schema) {
    require(schema, "a");
    require(schema, "b");
}

/// What a port is: `socket` takes a plug or a pin (a receptacle, a header, a screw terminal),
/// `plug` goes into a socket, `pin` is a bare contact or a wire's end, `pad` is a flat place a lug
/// or a pin is fastened to, and `lug` is a ring, fork or tab terminal.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PortKindName {
    Socket,
    Plug,
    Pin,
    Pad,
    Lug,
}

/// What a clip is: `p_clamp` is a cushioned band with an ear and a screw hole, `printed_saddle` a
/// block with an open cradle and a tunnel for a cable tie, `fir_tree` a loop on a barbed stem
/// pushed into a panel's hole, `grommet` a flanged ring in a panel's hole, and `cable_tie` a strap
/// with its locking head.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipKindName {
    PClamp,
    PrintedSaddle,
    FirTree,
    Grommet,
    CableTie,
}

/// What a port has, each optional: `port.create` takes them over a library connector's, and
/// `port.edit` over the port's own.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PortFields {
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "anchor_occurrence_schema")]
    pub occurrence: Option<Value>,
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    /// The world direction `[x, y, z]` a cable leaves the port in, any length above 0. It turns
    /// with the part.
    #[serde(default)]
    pub exit_dir: Option<[f64; 3]>,
    #[serde(default)]
    #[schemars(with = "Option<PortKindName>")]
    pub kind: Option<PortKind>,
    /// How far behind `point`, against `exit_dir`, the plane lies that meets the connector it is
    /// mated with, in mm (0 or more). `null` clears it: the plane is at the point.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub depth_mm: Option<Option<f64>>,
    /// How far a cable runs straight out of the port before it can bend, in mm (0 or more). 8 mm
    /// where it is not given; `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub stub_length_mm: Option<Option<f64>>,
    /// How many pins it has (1 to 1000). `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<u32>")]
    pub pin_count: Option<Option<u32>>,
    /// From one pin to the next along the row, in mm (above 0). `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub pin_pitch_mm: Option<Option<f64>>,
    /// The world direction its pin row runs in from pin 1, not along `exit_dir`; the part of it
    /// square to `exit_dir` is kept, and turns with the part. `port.mate` turns two connectors
    /// until their rows agree. `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[f64; 3]>")]
    pub pin_row_dir: Option<Option<[f64; 3]>>,
    /// The world normal of the face a pad or a lug lies on, away from it, not along `exit_dir`;
    /// the part of it square to `exit_dir` is kept, and turns with the part. `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[f64; 3]>")]
    pub pad_normal: Option<Option<[f64; 3]>>,
    /// The contacts' plating (`tin`, `gold`). `null` or blank text clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub plating: Option<Option<String>>,
    /// The connector family it mates in: two ports that both name one mate only in the same.
    /// `null` or blank text clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub mate_group: Option<Option<String>>,
    /// The current one contact carries, in amperes (above 0). `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub current_rating_a: Option<Option<f64>>,
    /// The voltage it is rated for, in volts (above 0). `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub voltage_rating_v: Option<Option<f64>>,
    /// The thickest wire one contact takes, over its insulation, in mm (above 0). `null` clears it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub max_wire_od_mm: Option<Option<f64>>,
}

/// Save a connector port on a part: where a cable meets it and the way the cable leaves. One undo
/// step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = port_place_and_kind_required)]
pub struct PortCreateParams {
    /// A connector of the library (`port.library`), by its id, whose kind, pins, sizes and ratings
    /// the port starts with. What the call gives itself wins, and `null` leaves a value out.
    /// Default: none, and `kind` is needed.
    #[serde(default)]
    pub catalog: Option<String>,
    /// The port's reference designator, which no other port has. Default: "J" and the first number
    /// no port's name has.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(flatten, deserialize_with = "super::types::flattened")]
    pub fields: PortFields,
}

/// Change a saved port. The routes on it follow. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = port_required)]
pub struct PortEditParams {
    #[serde(default, deserialize_with = "port_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "port_schema")]
    pub port: Option<Value>,
    /// The port's new name; blank text keeps the name.
    #[serde(default)]
    pub name: Option<String>,
    /// What changes; what is left out stays. Giving `occurrence` or `point` attaches the port
    /// again there, and what is not given then stays where it is shown in the world.
    #[serde(flatten, deserialize_with = "super::types::flattened")]
    pub fields: PortFields,
}

/// Delete a saved port. One undo step. Refused while a route has an anchor on it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = port_required)]
pub struct PortDeleteParams {
    #[serde(default, deserialize_with = "port_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "port_schema")]
    pub port: Option<Value>,
}

/// List the saved ports. Takes an empty object.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PortListParams {}

/// List the library's connectors, which `port.create` takes as `catalog`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PortLibraryParams {
    /// Only connectors of this kind. Default: every kind.
    #[serde(default)]
    #[schemars(with = "Option<PortKindName>")]
    pub kind: Option<PortKind>,
    /// Only connectors with every word of this text in their id, name or mate group, in upper or
    /// lower case. Default: all of them.
    #[serde(default)]
    pub search: Option<String>,
}

/// Seat two ports in each other with a rigid joint. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = both_ports_required)]
pub struct PortMateParams {
    #[serde(default, deserialize_with = "a_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "port_schema")]
    pub a: Option<Value>,
    #[serde(default, deserialize_with = "b_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "port_schema")]
    pub b: Option<Value>,
    /// The joint's name. Default: "Rigid Joint" and the first number no joint has.
    #[serde(default)]
    pub name: Option<String>,
}

fn a_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    id_or_name(d, "a")
}

fn b_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    id_or_name(d, "b")
}

/// What `port.create` and `port.edit` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortSaved {
    /// The port's id.
    pub port: u64,
    /// The port's name.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `port.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortDeleted {
    /// The deleted port's id.
    pub port: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A saved port or clip, as a reply names it, or a route on one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortOrClipRef {
    pub id: u64,
    /// Its name; empty when it is no longer in the design.
    pub name: String,
}

/// Where a port is now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortPlaced {
    /// The name of the occurrence it is on ("root" for the root).
    pub occurrence: String,
    /// The exact occurrence path (ids, root to leaf; empty for the root).
    pub path: Vec<u64>,
    /// Its world point, in mm, at the shown placement.
    pub at: [f64; 3],
    /// The way a cable leaves it, as a unit world direction at the shown placement.
    pub exit_dir: [f64; 3],
    /// The way its pin row runs from pin 1, as a unit world direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_row_dir: Option<[f64; 3]>,
    /// The normal of the face a pad or lug lies on, as a unit world direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_normal: Option<[f64; 3]>,
}

/// One saved port. What it does not state is left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortShown {
    /// The port's id.
    pub port: u64,
    /// Its reference designator.
    pub name: String,
    #[schemars(with = "PortKindName")]
    pub kind: PortKind,
    /// Where it is now. Left out where its part cannot be read (`broken`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<PortPlaced>,
    /// Why its part cannot be read. Left out for a port that is where it was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<RouteAnchorBroken>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub_length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_pitch_mm: Option<f64>,
    /// The library connector it was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plating: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mate_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_rating_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_rating_v: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wire_od_mm: Option<f64>,
    /// The saved routes with an anchor on it. Left out when none has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<PortOrClipRef>,
}

/// What `port.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortListed {
    /// Every saved port, in the order they were made.
    pub ports: Vec<PortShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One connector of the library. Its sizes and ratings are nominal values to route by, not its
/// datasheet.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LibraryConnector {
    /// What `port.create` takes as `catalog`.
    pub id: String,
    /// Its trade name.
    pub name: String,
    #[schemars(with = "PortKindName")]
    pub kind: PortKind,
    /// How far its mate seats into it, in mm. Left out for the half that goes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_mm: Option<f64>,
    /// How far a cable runs straight out of it before it can bend, in mm.
    pub stub_length_mm: f64,
    /// Left out for a family that comes in several: give `port.create` its `pin_count`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_pitch_mm: Option<f64>,
    pub plating: String,
    /// The family it mates in.
    pub mate_group: String,
    /// The current one contact carries, in amperes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_rating_a: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_rating_v: Option<f64>,
    /// The thickest wire one contact takes, over its insulation, in mm.
    pub max_wire_od_mm: f64,
}

/// What `port.library` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PortLibraryListed {
    /// The connectors asked for, sorted by id.
    pub connectors: Vec<LibraryConnector>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What a clip has, each optional: what `route.clip.create` leaves out has a default, and what
/// `route.clip.edit` leaves out stays.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ClipFields {
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "anchor_occurrence_schema")]
    pub occurrence: Option<Value>,
    /// The middle of the clip's bore, in world coordinates (mm) where the parts are placed now.
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    /// The world direction `[x, y, z]` a cable runs through it, either way, any length above 0. It
    /// turns with the part.
    #[serde(default)]
    pub axis: Option<[f64; 3]>,
    /// The world normal of the panel it stands on, from the panel towards the bore; not along
    /// `axis`. A grommet takes none: it sits in the panel's hole, round its bore. Default, and
    /// `null`: whichever of Z, Y and X is not along the axis.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<[f64; 3]>")]
    pub mount_normal: Option<Option<[f64; 3]>>,
    #[serde(default)]
    #[schemars(with = "Option<ClipKindName>")]
    pub kind: Option<ClipKind>,
    /// The bore's diameter, in mm (0.5 to 1000).
    #[serde(default)]
    pub bore_id_mm: Option<f64>,
    /// How far the bore runs along the axis, in mm. Default for a new clip: its kind's usual width.
    #[serde(default)]
    pub width_mm: Option<f64>,
    /// From the middle of the bore to the panel, in mm (a P-clamp's C dimension). A grommet takes
    /// none. Default, and `null`: what the kind stands at.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub catalog_c_mm: Option<Option<f64>>,
    /// Whether it takes the cable's pull, so the connector after it does not. Default for a new
    /// clip: false.
    #[serde(default)]
    pub is_strain_relief: Option<bool>,
    /// Whether the cable slides through it, so length moves between the spans on either side; else
    /// it grips the cable. Default for a new clip: false.
    #[serde(default)]
    pub slides: Option<bool>,
}

/// Save a routing clip on a part: a bore that a cable passes through. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = clip_place_and_size_required)]
pub struct RouteClipCreateParams {
    /// The clip's name, which no other clip has. Default: "CL_" and the first number no clip's
    /// name has.
    #[serde(default)]
    pub name: Option<String>,
    /// Make its body too, as `route.clip.body` does, named after it. Default: false.
    #[serde(default)]
    pub body: bool,
    #[serde(flatten, deserialize_with = "super::types::flattened")]
    pub fields: ClipFields,
}

/// Change a saved clip. Its body and the routes through it follow. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = clip_required)]
pub struct RouteClipEditParams {
    #[serde(default, deserialize_with = "clip_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "clip_schema")]
    pub clip: Option<Value>,
    /// The clip's new name; blank text keeps the name.
    #[serde(default)]
    pub name: Option<String>,
    /// What changes; what is left out stays. Giving `occurrence` or `point` attaches the clip
    /// again there, and what is not given then stays where it is shown in the world.
    #[serde(flatten, deserialize_with = "super::types::flattened")]
    pub fields: ClipFields,
}

/// Delete a saved clip. One undo step. Refused while a route has an anchor on it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = clip_required)]
pub struct RouteClipDeleteParams {
    #[serde(default, deserialize_with = "clip_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "clip_schema")]
    pub clip: Option<Value>,
}

/// List the saved clips. Takes an empty object.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteClipListParams {}

/// Make a saved clip's body: a Clip feature in the top assembly's timeline, built where its part
/// is placed and built again as the part or the clip moves. Only in the top assembly.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = clip_required)]
pub struct RouteClipBodyParams {
    #[serde(default, deserialize_with = "clip_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "clip_schema")]
    pub clip: Option<Value>,
    #[serde(flatten, deserialize_with = "super::types::feature_common")]
    pub common: super::types::FeatureCommon,
}

/// What `route.clip.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClipCreated {
    /// The new clip's id.
    pub clip: u64,
    /// The new clip's name.
    pub name: String,
    /// The Clip feature made with it. Left out without `body: true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<super::features::FeatureResult>")]
    pub body: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.clip.edit` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClipEdited {
    /// The clip's id (unchanged).
    pub clip: u64,
    /// The clip's name.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `route.clip.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClipDeleted {
    /// The deleted clip's id.
    pub clip: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Where a clip is now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClipPlaced {
    /// The name of the occurrence it is on ("root" for the root).
    pub occurrence: String,
    /// The exact occurrence path (ids, root to leaf; empty for the root).
    pub path: Vec<u64>,
    /// The middle of its bore, in world mm, at the shown placement.
    pub at: [f64; 3],
    /// The way its bore runs, as a unit world direction at the shown placement.
    pub axis: [f64; 3],
    /// The normal of the panel it stands on, as a unit world direction. Left out where none was
    /// given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_normal: Option<[f64; 3]>,
}

/// One saved clip.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClipShown {
    /// The clip's id.
    pub clip: u64,
    /// Its name.
    pub name: String,
    #[schemars(with = "ClipKindName")]
    pub kind: ClipKind,
    /// Where it is now. Left out where its part cannot be read (`broken`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<RouteClipPlaced>,
    /// Why its part cannot be read. Left out for a clip that is where it was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<RouteAnchorBroken>,
    pub bore_id_mm: f64,
    pub width_mm: f64,
    /// From the middle of its bore to the panel. Left out where none was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_c_mm: Option<f64>,
    pub is_strain_relief: bool,
    pub slides: bool,
    /// The Clip features that build its body, by id. Left out when none does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<u64>,
    /// The saved routes with an anchor on it. Left out when none has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<PortOrClipRef>,
}

/// What `route.clip.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteClipListed {
    /// Every saved clip, in the order they were made.
    pub clips: Vec<RouteClipShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
