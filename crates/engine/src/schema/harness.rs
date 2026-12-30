//! Typed I/O contracts for wire-harness commands:
//! - `route.netlist.set`, `route.netlist.get`
//! - `route.auto`, `route.relax`
//! - `route.bom`
//! - `route.wireviz.import`, `route.wireviz.sync`
//! - `route.nailboard.export`
//! - `route.guide.export`

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::route_check::{RouteAnchorParam, route_key, route_schema};
use super::routes::{RouteLayParam, RouteSheathParam, RouteWireParam};

/// An axis-aligned 3D keepout box or bounding envelope (`[x, y, z]` min/max in mm).
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct KeepoutZoneParam {
    /// Optional human-readable zone name.
    #[serde(default)]
    pub name: Option<String>,
    /// Minimum corner `[x, y, z]` in world mm.
    pub min: [f64; 3],
    /// Maximum corner `[x, y, z]` in world mm.
    pub max: [f64; 3],
    /// Optional reason nothing may enter this zone.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Contact plating for Tin↔Gold galvanic parity checks.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContactPlatingParam {
    Tin,
    Gold,
    Silver,
    Nickel,
}

/// Document-level harness metadata (synced with WireViz `metadata`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HarnessMetadataParam {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub pn: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub notes: String,
}

/// Logical connector entry in the harness netlist.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetlistConnectorParam {
    #[serde(default)]
    pub connector_type: String,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub manufacturer: String,
    #[serde(default)]
    pub mpn: String,
    #[serde(default)]
    pub terminal_mpn: Option<String>,
    #[serde(default)]
    pub pincount: u32,
    #[serde(default)]
    pub pinlabels: Vec<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub plating: Option<ContactPlatingParam>,
    #[serde(default)]
    pub notes: String,
}

/// One conductor inside a logical netlist cable.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetlistWireParam {
    /// 1-based wire index within the cable.
    pub index: u32,
    /// IEC 60757 color code (e.g. `"RD"`).
    #[serde(default)]
    pub color: String,
    /// Optional per-wire gauge override (e.g. `"20 AWG"`).
    #[serde(default)]
    pub gauge: Option<String>,
    /// Optional insulation class override.
    #[serde(default)]
    pub insulation: Option<String>,
    /// Optional jacket outer diameter override, in mm.
    #[serde(default)]
    pub od_override_mm: Option<f64>,
    #[serde(default)]
    pub shielded: bool,
}

/// Logical cable entry in the harness netlist.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetlistCableParam {
    /// Nominal conductor gauge (e.g. `"20 AWG"`, `"0.75 mm2"`).
    pub gauge: String,
    /// Optional insulation class (`silicone`, `ptfe`, `ul1007`, `txl`, `cat6a`, `coax`).
    #[serde(default)]
    pub insulation: Option<String>,
    /// Optional declared length in metres.
    #[serde(default)]
    pub declared_length_m: Option<f64>,
    /// Number of conductors in the cable.
    #[serde(default)]
    pub wirecount: u32,
    /// Optional per-wire definitions (colours, gauges, overrides).
    #[serde(default)]
    pub wires: Vec<NetlistWireParam>,
    /// Optional shorthand list of IEC 60757 colours when `wires` is omitted.
    #[serde(default)]
    pub colors: Vec<String>,
    #[serde(default)]
    pub shield: bool,
    #[serde(default)]
    pub cable_type: String,
    #[serde(default)]
    pub mpn: String,
    #[serde(default)]
    pub notes: String,
}

/// Pin-to-pin wired connection in the harness netlist.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetlistConnectionParam {
    pub from_refdes: String,
    pub from_pin: u32,
    pub cable_id: String,
    pub wire_index: u32,
    pub to_refdes: String,
    pub to_pin: u32,
}

/// Direct connector-to-connector mate (`===`) in the harness netlist.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct NetlistMateParam {
    pub a_refdes: String,
    #[serde(default)]
    pub a_pins: Vec<u32>,
    pub b_refdes: String,
    #[serde(default)]
    pub b_pins: Vec<u32>,
}

/// Set, merge or clear the design's saved wire-harness netlist. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteNetlistSetParams {
    /// When `true`, replace any existing netlist instead of merging into it. Default: `false`.
    #[serde(default)]
    pub replace: bool,
    /// When `true`, clear the saved netlist completely. Default: `false`.
    #[serde(default)]
    pub clear: bool,
    #[serde(default)]
    pub metadata: Option<HarnessMetadataParam>,
    #[serde(default)]
    pub connectors: BTreeMap<String, NetlistConnectorParam>,
    #[serde(default)]
    pub cables: BTreeMap<String, NetlistCableParam>,
    #[serde(default)]
    pub connections: Vec<NetlistConnectionParam>,
    #[serde(default)]
    pub mates: Vec<NetlistMateParam>,
}

/// Summary returned by `route.netlist.set`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteNetlistSummary {
    pub connectors: usize,
    pub cables: usize,
    pub connections: usize,
    pub mates: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Read the design's saved wire-harness netlist. Takes an empty object.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteNetlistGetParams {}

/// Saved netlist returned by `route.netlist.get`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteNetlistGot {
    pub metadata: HarnessMetadataParam,
    pub connectors: BTreeMap<String, NetlistConnectorParam>,
    pub cables: BTreeMap<String, NetlistCableParam>,
    pub connections: Vec<NetlistConnectionParam>,
    pub mates: Vec<NetlistMateParam>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Obstacle-aware auto-routing between two ports/points through optional clips. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteAutoParams {
    /// Start anchor (`{port}` or `{occurrence, point, direction?}`).
    pub from: RouteAnchorParam,
    /// End anchor (`{port}` or `{occurrence, point, direction?}`).
    pub to: RouteAnchorParam,
    /// Optional ordered list of saved clip ids or names the route must pass through.
    #[serde(default)]
    pub clips: Vec<Value>,
    /// Optional existing route id or name to lay again instead of creating a new route. It keeps
    /// its name, wires, lay, sheath, diameter and bend factor where this call leaves them out. A
    /// flat cable, a route with set lengths, a branch, or a trunk whose branches the new way
    /// would leave without a start is refused.
    #[serde(default, deserialize_with = "route_key", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "route_schema")]
    pub route: Option<Value>,
    /// Optional name for a newly created route.
    #[serde(default)]
    pub name: Option<String>,
    /// Bundle outer diameter in mm (above 0), before the sheath's wall. When omitted, auto-sized from `wires` or netlist
    /// conductors between `from` and `to`, or defaults to 6.0 mm.
    #[serde(default)]
    pub od: Option<f64>,
    /// Optional explicit conductors carried by the route.
    #[serde(default)]
    pub wires: Option<Vec<RouteWireParam>>,
    /// Optional bundle lay mode (`auto`, `parallel`, `twisted`, `braided`).
    #[serde(default)]
    pub lay: Option<RouteLayParam>,
    /// Optional peelable outer sheath/sleeving specification.
    #[serde(default)]
    pub sheath: Option<RouteSheathParam>,
    /// Mark this route as flexing across a moving joint.
    #[serde(default)]
    pub is_dynamic: Option<bool>,
    /// Minimum surface clearance from obstacles in mm (default: `3.0`).
    #[serde(default)]
    pub clearance_mm: Option<f64>,
    /// Minimum bend radius factor in bundle outer diameters (default: `4.0`, or `6.0` for a
    /// dynamic route; more where the sheath needs it).
    #[serde(default)]
    pub min_bend_factor: Option<f64>,
    /// Optional explicit keepout boxes in world mm.
    #[serde(default)]
    pub keepout_zones: Vec<KeepoutZoneParam>,
    /// Optional bounding box the route must stay inside.
    #[serde(default)]
    pub bounds: Option<KeepoutZoneParam>,
    /// World body names to ignore as obstacles (in addition to cable bodies and referenced clips).
    #[serde(default)]
    pub ignore_bodies: Vec<String>,
    /// Wall-hugging preference weight (0 disables wall-hugging; default: `0.45`).
    #[serde(default)]
    pub wall_weight: Option<f64>,
    /// Optional explicit search grid step in mm (default: auto 8…18 mm).
    #[serde(default)]
    pub grid_step_mm: Option<f64>,
    /// When `true`, also create a `CableBody` feature in the top assembly. Default: `false`.
    #[serde(default)]
    pub body: bool,
}

/// What `route.auto` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteAutoResult {
    pub route: u64,
    pub name: String,
    pub anchors: usize,
    pub od_mm: f64,
    pub length_mm: f64,
    pub least_bend_radius_mm: f64,
    pub required_bend_radius_mm: f64,
    pub clearance_mm: f64,
    pub wall_hugged_fraction: f64,
    pub grid_step_mm: f64,
    pub expanded_nodes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Relax one or more routes around obstacles, neighbouring bundles and bend limits. Ports, clips
/// and the points branches start from stay where they are. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteRelaxParams {
    /// Route ids or names to relax. When omitted or empty, relaxes every saved route in the design
    /// but flat cables and routes with set lengths, which are refused when named.
    #[serde(default)]
    pub routes: Vec<Value>,
    /// Target surface clearance from obstacles in mm (default: `2.0`).
    #[serde(default)]
    pub clearance_mm: Option<f64>,
    /// Maximum displacement of any free waypoint or junction in mm (default: `18.0`).
    #[serde(default)]
    pub max_shift_mm: Option<f64>,
    /// Maximum relaxation iterations (default: `25`, at most `200`).
    #[serde(default)]
    pub max_iterations: Option<usize>,
    /// Rotate ring-lug port exits on their pad plane toward their wires (default: `true`).
    #[serde(default)]
    pub clock_lugs: Option<bool>,
    /// Optional EMI clearance (mm) to keep the relaxed routes away from the power routes (12 AWG
    /// or thicker) that are not among `routes`.
    #[serde(default)]
    pub emi_separation_mm: Option<f64>,
    /// Optional extra keepout boxes in world mm.
    #[serde(default)]
    pub keepout_zones: Vec<KeepoutZoneParam>,
    /// Optional keep-inside bounding box in world mm.
    #[serde(default)]
    pub bounds: Option<KeepoutZoneParam>,
    /// World body names to ignore as obstacles.
    #[serde(default)]
    pub ignore_bodies: Vec<String>,
}

/// A ring-lug port whose exit direction was rotated by `route.relax`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RelaxedLugInfo {
    pub port: u64,
    pub name: String,
    pub turned_deg: f64,
}

/// Per-route summary from `route.relax`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RelaxedRouteSummary {
    pub route: u64,
    pub name: String,
    pub tight_corners_before: usize,
    pub tight_corners_after: usize,
    pub least_radius_before_mm: Option<f64>,
    pub least_radius_after_mm: Option<f64>,
    pub clearance_before_mm: f64,
    pub clearance_after_mm: f64,
}

/// What `route.relax` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteRelaxResult {
    pub routes_relaxed: usize,
    pub tight_corners_before: usize,
    pub tight_corners_after: usize,
    pub nodes_moved: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lugs_turned: Vec<RelaxedLugInfo>,
    pub segments: Vec<RelaxedRouteSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Compute a structured wire-harness BOM & From-To cut list, optionally writing a CSV file.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteBomParams {
    /// Optional list of route ids or names to include (default: all saved routes).
    #[serde(default)]
    pub routes: Vec<Value>,
    /// Optional harness title override for the BOM header.
    #[serde(default)]
    pub name: Option<String>,
    /// Extra cutting slack fraction (default: `0.05` = 5%).
    #[serde(default)]
    pub slack_fraction: Option<f64>,
    /// Cut-length rounding increment in mm (default: `5.0`).
    #[serde(default)]
    pub round_mm: Option<f64>,
    /// Optional path to write the From-To wire cut list as CSV (via SolidCraft VFS).
    #[serde(default)]
    pub path: Option<String>,
}

/// One From-To wire row in `route.bom`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomWireRowOut {
    pub wire_id: String,
    pub cable_id: String,
    pub from_refdes: String,
    pub from_pin: u32,
    pub from_pin_label: String,
    pub from_terminal_mpn: String,
    pub to_refdes: String,
    pub to_pin: u32,
    pub to_pin_label: String,
    pub to_terminal_mpn: String,
    pub gauge: String,
    pub color: String,
    pub ul_style: String,
    pub measured_3d_mm: f64,
    pub cut_length_mm: f64,
    pub strip_a_mm: f64,
    pub strip_b_mm: f64,
    pub shielded: bool,
    pub label_text: String,
}

/// Aggregated wire spool purchase row in `route.bom`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomSpoolRowOut {
    pub gauge: String,
    pub color: String,
    pub color_name: String,
    pub ul_style: String,
    pub wire_count: usize,
    pub total_cut_length_mm: f64,
    pub purchase_length_m: f64,
}

/// Connector row in `route.bom`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomConnectorRowOut {
    pub refdes: String,
    pub connector_type: String,
    pub manufacturer: String,
    pub mpn: String,
    pub terminal_mpn: String,
    pub pincount: u32,
    pub populated_pins: u32,
    pub plating: String,
}

/// Sleeving / covering row in `route.bom`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BomCoveringRowOut {
    pub segment_id: String,
    pub covering_kind: String,
    pub color: String,
    pub mpn: String,
    pub nominal_id_mm: f64,
    pub cut_length_mm: f64,
}

/// What `route.bom` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteBomResult {
    pub harness_name: String,
    pub wires: Vec<BomWireRowOut>,
    pub wire_spools: Vec<BomSpoolRowOut>,
    pub connectors: Vec<BomConnectorRowOut>,
    pub coverings: Vec<BomCoveringRowOut>,
    pub cable_cut_lengths_m: BTreeMap<String, f64>,
    pub cable_measured_3d_m: BTreeMap<String, f64>,
    pub total_copper_mass_g: f64,
    pub total_harness_mass_g: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Import a WireViz YAML harness netlist from a file path or inline YAML text. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteWirevizImportParams {
    /// Path to a WireViz `.yml`/`.yaml` file (read via SolidCraft VFS). Give `path` or `yaml`, not both.
    #[serde(default)]
    pub path: Option<String>,
    /// Inline WireViz YAML text. Give `path` or `yaml`, not both.
    #[serde(default)]
    pub yaml: Option<String>,
    /// When `true`, replace the existing netlist instead of merging into it. Default: `false`.
    #[serde(default)]
    pub replace: bool,
}

/// A non-fatal warning emitted while parsing WireViz YAML.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WirevizWarningOut {
    pub line: usize,
    pub reason: String,
}

/// What `route.wireviz.import` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteWirevizImportResult {
    pub connectors: usize,
    pub cables: usize,
    pub connections: usize,
    pub mates: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<WirevizWarningOut>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Sync measured 3D / cut lengths from the design's routes back into a WireViz YAML file in-place.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteWirevizSyncParams {
    /// Path to the WireViz YAML file to read (and write when `dry_run` is false). Give `path` or `yaml`, not both.
    #[serde(default)]
    pub path: Option<String>,
    /// Inline WireViz YAML text (returns updated YAML in `yaml`). Give `path` or `yaml`, not both.
    #[serde(default)]
    pub yaml: Option<String>,
    /// Optional list of route ids or names to include (default: all saved routes).
    #[serde(default)]
    pub routes: Vec<Value>,
    /// Extra cutting slack fraction (default: `0.05`).
    #[serde(default)]
    pub slack_fraction: Option<f64>,
    /// Cut-length rounding increment in mm (default: `5.0`).
    #[serde(default)]
    pub round_mm: Option<f64>,
    /// When `true`, compute diffs without modifying the file on disk. Default: `false`.
    #[serde(default)]
    pub dry_run: bool,
}

/// One cable length update performed by `route.wireviz.sync`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WirevizSyncDiffOut {
    pub cable: String,
    pub old_length_m: Option<f64>,
    pub measured_3d_m: f64,
    pub cut_length_m: f64,
    pub delta_mm: f64,
}

/// What `route.wireviz.sync` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteWirevizSyncResult {
    pub diffs: Vec<WirevizSyncDiffOut>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_written: Vec<String>,
    pub written: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaml: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Nailboard export format.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NailboardFormat {
    Svg,
    Pdf,
}

/// Nailboard sheet size preset.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NailboardSheetSize {
    Auto,
    A3,
    A2,
    A1,
    A0,
}

/// Export a 1:1 flattened wire-harness nailboard to SVG or PDF.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteNailboardExportParams {
    /// Optional output path (`.svg` or `.pdf`). Omit to return SVG text inline.
    #[serde(default)]
    pub path: Option<String>,
    /// Output format (`svg` or `pdf`). Default: inferred from `path` extension, else `svg`.
    #[serde(default)]
    pub format: Option<NailboardFormat>,
    /// Optional list of route ids or names to include (default: all saved routes).
    #[serde(default)]
    pub routes: Vec<Value>,
    /// Drawing scale (default: `1.0` = 1:1 full size).
    #[serde(default)]
    pub scale: Option<f64>,
    /// Sheet size preset (`auto`, `a3`, `a2`, `a1`, `a0`; default: `auto`).
    #[serde(default)]
    pub sheet_size: Option<NailboardSheetSize>,
    /// Optional fold width in mm to wrap very long trunks onto printable sheets.
    #[serde(default)]
    pub fold_width_mm: Option<f64>,
    /// Optional branch separation margin in mm (default: `28.0`).
    #[serde(default)]
    pub branch_margin_mm: Option<f64>,
    /// Include From-To wire table on the sheet (default: `true`).
    #[serde(default)]
    pub wire_table: Option<bool>,
    /// Include connector table on the sheet (default: `true`).
    #[serde(default)]
    pub connector_table: Option<bool>,
    /// Include IPC/WHMA-A-620 workmanship notes (default: `true`).
    #[serde(default)]
    pub shop_notes: Option<bool>,
}

/// What `route.nailboard.export` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteNailboardExportResult {
    pub format: NailboardFormat,
    pub width_mm: f64,
    pub height_mm: f64,
    pub segments: usize,
    pub loops_cut: usize,
    pub folded: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Assembly build guide export format.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BuildGuideFormat {
    Markdown,
    Html,
}

/// Export a step-by-step wire-harness assembly, test & installation build guide to Markdown or HTML.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RouteGuideExportParams {
    /// Optional output path (`.md` or `.html`). Omit to return the guide text inline.
    #[serde(default)]
    pub path: Option<String>,
    /// Output format (`markdown` or `html`). Default: inferred from `path` extension, else `markdown`.
    #[serde(default)]
    pub format: Option<BuildGuideFormat>,
    /// Optional list of route ids or names to include (default: all saved routes).
    #[serde(default)]
    pub routes: Vec<Value>,
    /// Optional nailboard filename to reference in Step 1.
    #[serde(default)]
    pub nailboard_file: Option<String>,
    /// Optional extra assembly/installation callout notes.
    #[serde(default)]
    pub extra_notes: Vec<String>,
}

/// What `route.guide.export` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RouteGuideExportResult {
    pub format: BuildGuideFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
