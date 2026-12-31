//! Contract and reply types for `inspect.machinability` in `cmd/machinability.rs` (#24119).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

use super::types::{Direction3, StringList};

/// The kind of milling machine the check judges for: `3axis`, three axes from one side, the
/// cutter coming down along +Z (the default setup is `[0, 0, 1]`); `3plus2`, three axes after
/// indexing the part to the six cardinal directions (±X, ±Y, ±Z); `5axis`, five axes, whose reach
/// stage 1 approximates with the same six cardinal directions as `3plus2` (a face no cardinal
/// direction reaches is reported). (No doc on the variants: they would make the schema a `oneOf`
/// of constants instead of a plain `enum`.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum Machine {
    #[default]
    #[serde(rename = "3axis")]
    ThreeAxis,
    #[serde(rename = "3plus2")]
    ThreePlusTwo,
    #[serde(rename = "5axis")]
    FiveAxis,
}

/// A number above 0 and at most 1e6 (null as left out): what `max_ld_ratio` takes.
fn above_zero_to_a_million(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": 1000000.0})
}

/// `inspect.machinability`: check whether bodies can be milled, and which cutters their inside
/// corners ask for.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachinabilityParams {
    /// One body to check (default: every visible solid body).
    #[serde(default)]
    pub body: Option<String>,
    /// Bodies to check, by name (default: every visible solid body).
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// The machine: `3axis` (default), `3plus2` or `5axis`. It only chooses the default
    /// `setups`.
    #[serde(default)]
    pub machine: Option<Machine>,
    /// The directions the cutter comes from, `[[dx, dy, dz], …]`, one to 64, each not zero.
    /// Default: `[[0, 0, 1]]` for `3axis`; the six cardinal directions (+X, -X, +Y, -Y, +Z, -Z)
    /// for `3plus2` and `5axis`. Stage 1 approximates a five-axis machine's reach with those six
    /// directions.
    #[serde(default)]
    pub setups: Option<Vec<Direction3>>,
    /// The smallest inside radius a cutter leaves, in mm from 0 to 1e6 (default 1.5): a
    /// concave round under it, and a sharp inside corner (radius 0), are reported. Only
    /// corners whose axis runs along a setup count.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 1000000.0))]
    pub min_internal_radius_mm: Option<f64>,
    /// The largest cutter reach over diameter, depth / (2 × radius), above 0 and at most 1e6
    /// (default 5): a deeper round is reported.
    #[serde(default)]
    #[schemars(schema_with = "above_zero_to_a_million")]
    pub max_ld_ratio: Option<f64>,
    /// The thinnest wall, in mm from 0 to 1e6 (default 1.5). Judged between two opposite parallel
    /// planar faces with material between them, and behind the point of a pointed hole along the
    /// hole's axis: not the least wall in every direction.
    #[serde(default)]
    #[schemars(range(min = 0.0, max = 1000000.0))]
    pub min_wall_mm: Option<f64>,
    /// The shop's cutter diameters in mm, at most 256, each above 0 (default none): each
    /// inside radius R is matched to the largest cutter of at most 2 R, and the radii that
    /// alone force a smaller cutter than the rest are reported.
    #[serde(default)]
    pub tool_diameters_mm: Option<Vec<f64>>,
}

/// What a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// An inside corner with no radius along a setup: no round cutter cuts it.
    SharpInternalCorner,
    /// An inside radius under the limit.
    SmallInternalRadius,
    /// An inside radius deeper than the cutter's reach over diameter allows.
    HighLdRatio,
    /// A face no setup reaches.
    Undercut,
    /// A wall thinner than the limit.
    ThinWall,
    /// Two planar walls facing each other along a setup, closer than the cutter diameter.
    NarrowGap,
    /// An inside radius smaller than half the smallest shop cutter.
    NoMatchingTool,
}

/// How a thin wall was measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WallCheck {
    /// Between two opposite parallel planar faces, square to them.
    ParallelFaces,
    /// From the tip of a pointed hole along the hole's axis to the next boundary of the body. The
    /// wall may be thinner in another direction.
    Axial,
}

/// How much a finding matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The part cannot be milled as it is.
    Error,
    /// The part can be milled, at a cost.
    Warning,
}

/// A face of a body, by its record index (the index `body_topology` and the picks use).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct FaceRef {
    /// The body's name.
    pub body: String,
    /// The face's index in the body.
    pub face: usize,
}

/// A face the undercut test did not judge: only planes and cylinders are judged, so a face on
/// any other surface is neither reached nor an undercut.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnjudgedFace {
    /// The body's name.
    pub body: String,
    /// The face's index in the body.
    pub face: usize,
    /// The kind of its surface: `cone`, `sphere`, `torus`, `spline`, `revolution`, `blend` or
    /// `sweep` (`plane` or `cylinder` for one with no shell side or boundary to read).
    pub surface: String,
    /// A point on the face's boundary, near its middle (left out for a face with no boundary).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<[f64; 3]>,
}

/// A drill point whose wall along the hole's axis could not be established: neither thick enough
/// nor a finding.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UncheckedWall {
    /// The body's name.
    pub body: String,
    /// The hole's conical face, by its index in the body. Left out when no drill point of the body
    /// could be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// The tip, left out with `face`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<[f64; 3]>,
}

/// One finding.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Issue {
    /// What it is.
    pub kind: IssueKind,
    /// How much it matters.
    pub severity: Severity,
    /// The body's name.
    pub body: String,
    /// The face, for a finding about a face.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// Both faces, for a finding between two faces (a thin wall or a narrow gap). For a wall behind
    /// a drill point, the hole's conical face and the face its axis meets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<[usize; 2]>,
    /// The edge, for a sharp corner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<usize>,
    /// A point on the face or edge, or in the middle of a thin wall or gap.
    pub location: [f64; 3],
    /// For a thin wall, where it was measured: a point on each of `faces`, in their order (a drill
    /// point's tip first).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locations: Option<[[f64; 3]; 2]>,
    /// For a thin wall, how it was measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall_check: Option<WallCheck>,
    /// The measured size in mm: the radius, the depth for a high ratio, the wall's thickness,
    /// the gap's width, 0 for a sharp corner, the largest cutter the radius allows for a missing
    /// tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured_mm: Option<f64>,
    /// Depth over diameter, for a high ratio.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// The limit it was held to: in mm, or the ratio for a high ratio, or the smallest shop
    /// cutter for a missing tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// The setup the corner runs along, by its index in `setups_used`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_index: Option<usize>,
    /// What it means, in words.
    pub message: String,
}

/// The inside radii of one size.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RadiusGroup {
    /// The radius in mm, to a thousandth.
    pub radius_mm: f64,
    /// How many rounds have it.
    pub count: usize,
    /// The deepest of them along their axes, in mm.
    pub max_depth_mm: f64,
    /// The deepest one's depth over diameter.
    pub max_ld_ratio: f64,
    /// The largest cutter diameter this radius allows, 2 × the radius, in mm: a cutter of this
    /// diameter or smaller fits.
    pub min_tool_diameter_mm: f64,
    /// The largest shop cutter that fits, when `tool_diameters_mm` was given and one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_tool_mm: Option<f64>,
    /// The rounds.
    pub faces: Vec<FaceRef>,
}

/// A radius that alone forces the smallest cutter.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OrphanRadius {
    /// The radius in mm.
    pub radius_mm: f64,
    /// How many rounds have it.
    pub count: usize,
    /// The cutter its radius forces, in mm.
    pub forced_tool_mm: f64,
    /// The next larger cutter in the shop's list, in mm.
    pub next_larger_tool_mm: f64,
    /// The radius that lets the next larger cutter in: half its diameter, in mm.
    pub suggested_radius_mm: f64,
    /// The rounds.
    pub faces: Vec<FaceRef>,
}

/// The cutters the radii ask for.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolRationalization {
    /// The distinct shop cutters the radii are matched to, smallest first.
    pub required_tools_mm: Vec<f64>,
    /// The radii that alone force the smallest cutter. A radius is an orphan when the cutters
    /// the radii ask for are two or more, the smallest is asked for by at most two rounds and by
    /// fewer rounds than each other cutter: its rounds are the ones to open up.
    pub orphan_radii: Vec<OrphanRadius>,
}

/// The findings counted.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Summary {
    /// All findings.
    pub total_issues: usize,
    /// The errors among them.
    pub errors: usize,
    /// The warnings among them.
    pub warnings: usize,
    /// `sharp_internal_corner` findings.
    pub sharp_internal_corners: usize,
    /// `small_internal_radius` findings.
    pub small_radii: usize,
    /// `high_ld_ratio` findings.
    pub high_ld: usize,
    /// `undercut` findings.
    pub undercuts: usize,
    /// `thin_wall` findings.
    pub thin_walls: usize,
    /// `narrow_gap` findings.
    pub narrow_gaps: usize,
    /// `no_matching_tool` findings.
    pub no_matching_tools: usize,
    /// Whether every judged face is reached from at least one setup (no undercut). Only planes
    /// and cylinders are judged: see `unjudged_faces`.
    pub machinable_in_setups: bool,
    /// The faces not judged for undercuts (the length of `unjudged_faces`).
    pub unjudged_faces: usize,
}

/// `inspect.machinability`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Machinability {
    /// The machine judged for.
    pub machine: Machine,
    /// The setups used, as unit directions the cutter comes from.
    pub setups_used: Vec<[f64; 3]>,
    /// The bodies checked.
    pub bodies_checked: Vec<String>,
    /// Whether faces were tested for shadows by their setups. False for a body with too many
    /// faces, or one with a face a ray cannot be tested against (a blend round, a torus, a
    /// spline): faces are then judged by orientation alone, and an extra setup clears no
    /// inside corner or radius.
    pub shadows_checked: bool,
    /// Whether the thin-wall pass between parallel planar faces ran to the end (false: too many
    /// planar faces, none of its walls reported).
    pub thin_walls_checked: bool,
    /// Whether the wall behind every drill point was established (false: see `unchecked_walls`).
    pub drill_point_walls_checked: bool,
    /// The drill points whose wall was not established, bodies in order.
    pub unchecked_walls: Vec<UncheckedWall>,
    /// Whether the narrow-gap pass ran to the end (false: too many planar faces, none reported).
    pub narrow_gaps_checked: bool,
    /// The findings, bodies in order, each body's sharp corners, then its rounds, undercuts,
    /// thin walls (between parallel faces, then behind drill points) and narrow gaps.
    pub issues: Vec<Issue>,
    /// The inside radii by size, smallest first.
    pub internal_radii: Vec<RadiusGroup>,
    /// The cutters the radii ask for.
    pub tool_rationalization: ToolRationalization,
    /// The faces the undercut test did not judge, bodies in order: only planes and cylinders are
    /// judged, so a cone, sphere, torus or spline face is listed here and never reported as an
    /// undercut, whatever `summary.machinable_in_setups` says.
    pub unjudged_faces: Vec<UnjudgedFace>,
    /// Cautions about what the check could not see. With no body named, one line names the shown
    /// mesh and surface bodies it left out (the first ten, then a count). One line when
    /// `unjudged_faces` is not empty.
    pub warnings: Vec<String>,
    /// The findings counted.
    pub summary: Summary,
}
