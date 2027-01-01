//! Contracts for the commands in `cmd/mesh.rs`. Convert Mesh replies with the plain feature
//! reply, [`super::features::FeatureResult`]; Section Stack with [`MeshSectionStackResult`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::sketch_session::SketchPlane;
use super::types::{LengthExpr, StringList};

/// How Convert Mesh finds the mesh's faces.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeshConvertMethodParam {
    /// Planes and cylinders where the kernel can certify them (straight-extrusion parts and
    /// planar shoulders), else the faceted solid the triangles describe.
    Standard,
    /// Paint the mesh into face groups, fit each a plane, cylinder, cone, sphere or torus within
    /// `tolerance` (kept between 1e-5 and 1e-2 of the mesh's diagonal), and rebuild the solid on
    /// those surfaces; a face no primitive holds stays planar facets. One closed body only.
    Reconstruct,
}

/// What the triangles of a face group become.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeshGroupAsParam {
    /// One face on the surface that holds them: the one they were on, else the simplest that does.
    Fit,
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    /// The mesh's own planar facets, one face a triangle.
    Facets,
}

/// Triangles put in a group of their own, taken from the groups that held them: part of a group
/// splits it, several groups together join them.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshGroupEditParam {
    /// Triangle numbers, counted from 0, as runs of `[first, last]`. For one face they must hang
    /// together over edges.
    #[schemars(length(min = 1))]
    #[serde(rename = "triangles")]
    pub runs: Vec<[u32; 2]>,
    /// What they become. One face on a surface that is farther than the tolerance from their corners
    /// is refused, with how far off the nearest is and the sharpest angle between them.
    #[serde(rename = "as")]
    pub wanted: MeshGroupAsParam,
}

/// Face groups changed by hand, and the mesh their triangle numbers are of.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshGroupsParam {
    /// In the order they are made: a later one takes triangles from an earlier one.
    #[schemars(length(max = 1000))]
    pub edits: Vec<MeshGroupEditParam>,
    /// The mesh the triangle numbers are of, as `mesh.groups` gave it. When given, edits of a mesh
    /// that has changed since are refused; a moved one is the same mesh. Default: the mesh as it is now.
    #[serde(default)]
    pub mesh: Option<MeshIdentityItem>,
}

/// Which mesh triangle numbers are of, wherever it stands: to be given back as it is.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshIdentityItem {
    /// Digest of its triangles by their corners' numbers.
    pub digest: String,
    /// Its shape in numbers a move or a turn of it keeps.
    pub shape: [f64; 6],
}

/// How a selection of triangles grows from those given.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeshGrow {
    /// Every triangle they hang together with over edges.
    Connected,
    /// Over edges where the triangles turn by less than `angle`.
    Angle,
    /// Over triangles within `distance` of the surface of the group each given triangle is in.
    Tolerance,
    /// The whole group each is in.
    Group,
}

/// Triangles to select and how far the selection grows from them.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshSelectParam {
    /// Triangle numbers, counted from 0, as runs of `[first, last]`.
    #[schemars(length(min = 1))]
    #[serde(rename = "triangles")]
    pub runs: Vec<[u32; 2]>,
    /// Default: not at all.
    #[serde(default)]
    pub grow: Option<MeshGrow>,
    /// For `grow: angle`, in degrees. Default: 10.
    #[serde(default)]
    pub angle: Option<f64>,
    /// For `grow: tolerance`, a length. Default: the tolerance of the fit.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
}

/// List the face groups Convert Mesh's Reconstruct makes of a mesh body: the triangles behind each
/// face, its surface and how far the mesh is from it. One fit gives the groups and the solid, so
/// they are those `mesh.convert` builds with the same values. Changes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshGroupsParams {
    /// The mesh body, by name. Default: the one selected body.
    #[serde(default)]
    pub body: Option<String>,
    /// A Convert Mesh feature by its Reconstruct method, by id: its mesh as it was before the
    /// conversion, and its tolerance, repair and groups for those not given here. Instead of `body`.
    #[serde(default)]
    pub feature: Option<u64>,
    /// As `mesh.convert`'s. Default: 0.05 mm.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// As `mesh.convert`'s: the groups are then of the repaired mesh, as its triangles are numbered.
    #[serde(default)]
    pub repair: Option<bool>,
    /// As `mesh.convert`'s: the groups after these changes.
    #[serde(default)]
    pub groups: Option<MeshGroupsParam>,
    /// Triangles to select, for the `triangles` of an edit.
    #[serde(default)]
    pub select: Option<MeshSelectParam>,
}

/// What became of a face group.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeshGroupState {
    /// Its faces are on its surface.
    Fitted,
    /// Left as facets by hand.
    Faceted,
    /// Facets, as no surface holds it or its neighbours' surfaces do not meet it near the mesh.
    Unresolved,
}

/// The surface of a face group, in the mesh body's own coordinates (mm).
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MeshGroupSurface {
    Plane { point: [f64; 3], normal: [f64; 3] },
    Cylinder { point: [f64; 3], axis: [f64; 3], radius: f64 },
    Cone { apex: [f64; 3], axis: [f64; 3], half_angle_deg: f64 },
    Sphere { center: [f64; 3], radius: f64 },
    Torus { center: [f64; 3], axis: [f64; 3], major_radius: f64, minor_radius: f64 },
}

/// How far a group's mesh is from its surface (mm).
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshGroupDeviation {
    /// The farthest corner.
    pub max: f64,
    pub rms: f64,
    /// The triangle with the farthest corner, and that corner in the mesh body's own coordinates.
    pub triangle: u32,
    pub at: [f64; 3],
    /// The farthest middle of a triangle's side: what a coarse mesh of a round leaves open.
    pub middles: f64,
}

/// Where a group touches another.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshGroupBorder {
    /// The other group's index in `groups`.
    pub group: usize,
    /// The edges they share.
    pub edges: usize,
    /// The sharpest turn over one of them, in degrees.
    pub sharpest_deg: f64,
}

/// One face group.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshGroupItem {
    /// Its triangles, as runs of `[first, last]`.
    pub triangles: Vec<[u32; 2]>,
    pub triangle_count: usize,
    pub state: MeshGroupState,
    /// Whether an edit made it.
    pub edited: bool,
    /// Of its triangles, in mm².
    pub area: f64,
    /// None for facets.
    pub surface: Option<MeshGroupSurface>,
    pub deviation: Option<MeshGroupDeviation>,
    pub borders: Vec<MeshGroupBorder>,
}

/// The triangles `select` found.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshSelected {
    /// As runs of `[first, last]`.
    pub triangles: Vec<[u32; 2]>,
    pub triangle_count: usize,
    /// The groups they are in, by index.
    pub groups: Vec<usize>,
}

/// The reply of `mesh.groups`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshGroupsResult {
    /// The mesh body.
    pub body: String,
    /// The triangles of the mesh fitted: the repaired one with `repair`.
    pub triangles: usize,
    /// Which mesh that is, for `groups.mesh` of `mesh.convert`.
    pub mesh: MeshIdentityItem,
    /// Its area, in mm².
    pub area: f64,
    /// The tolerance used (mm): the one asked for, kept within the fitter's limits.
    pub tolerance: f64,
    /// Ordered by their first triangle.
    pub groups: Vec<MeshGroupItem>,
    /// The index of the group with the largest deviation.
    pub worst: Option<usize>,
    /// Triangles without area, which no face is made of, as runs.
    pub excluded: Vec<[u32; 2]>,
    /// Triangles in no group, which become facets, as runs.
    pub unassigned: Vec<[u32; 2]>,
    /// Why no solid can be built of these groups, which `mesh.convert` would refuse with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<MeshSelected>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rebuild a closed mesh body as an editable solid, with a parametric feature in the timeline.
/// The solid keeps the mesh body's name and colour.
///
/// Whether the body exists and is a mesh, and whether the active component may edit it, stay the
/// handler's to check. The kernel checks the tolerance's range when the feature evaluates, so an
/// expression is taken here whatever its value.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshConvertParams {
    /// The mesh body, by name. Default: the one selected body. A blank name also means the
    /// selected body, as the handler reads it.
    #[serde(default)]
    pub body: Option<String>,
    /// How far the rebuilt faces may stray from the mesh's triangles: a run of facets within it of
    /// an arc becomes a cylinder. From 0.000001 mm to 1 mm. Default: 0.05 mm.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// How the faces are found. Default: `standard`.
    #[serde(default)]
    pub method: Option<MeshConvertMethodParam>,
    /// Repair the mesh first, without moving it: corners a hair apart made one, doubled facets and
    /// fins taken out, faces that meet part way along an edge split there, edges of more than two
    /// triangles left with two, every sheet turned outward, holes filled over their own corners,
    /// loose debris taken out. A mesh the repair cannot close is refused, with the edges left. By
    /// the standard method, a repaired mesh refused for open edges gives way to the mesh as
    /// given, and the feature says so. Default: false, the mesh as it is.
    #[serde(default)]
    pub repair: Option<bool>,
    /// Face groups changed by hand before the solid is built, with `method: reconstruct`: which
    /// triangles make one face, on which surface, or stay facets. `mesh.groups` lists the groups
    /// found and takes the same edits, so a change can be looked at first. Default: the groups found.
    #[serde(default)]
    pub groups: Option<MeshGroupsParam>,
    /// The solid takes the mesh body's place and name. False keeps the mesh and adds the solid
    /// beside it, as `<mesh> Solid`. Default: true.
    #[serde(default)]
    pub replace_source: Option<bool>,
    // Not `FeatureCommon`: the solid keeps the mesh body's name, so `body_name` and `body_names`
    // would do nothing. `participants` stays because `timeline.redefine` passes a feature's own
    // back.
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A
    /// conversion changes only `body`, whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
}

/// Cut a mesh body with a row of parallel planes and put one sketch on each plane, holding the
/// lines, arcs and circles fitted to the mesh's section there (as Fit Curves to Mesh Section
/// fits one). Optionally extrude each section to the next plane, each slab a body of its own,
/// so the stack of slabs stands in for the mesh. One undo step; the sketches and extrudes go into
/// one timeline folder. A plane that misses the mesh makes no sketch.
///
/// The planes run along the normal of `plane`, from `from` to `to` every `spacing`, always
/// including `to`; a last plane closer than 0.01 mm (or a tenth of the spacing) to `to` moves
/// onto it. Both ends are kept 0.001 mm inside the body's reach along the normal, so no plane
/// lies exactly on a flat end face. Whether the body exists and is a mesh, and the numbers'
/// ranges, stay the handler's to check.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshSectionStackParams {
    /// The mesh body, by name. Default: the one selected body. A blank name also means the
    /// selected body. It is a body of the active component, or, with the design's top level
    /// active, of any component in it placed once (where Insert Mesh puts a scan): that body is
    /// cut where it is placed.
    #[serde(default)]
    pub body: Option<String>,
    /// The first plane, as `sketch.create` takes it: XY, XZ or YZ (also Top, Front, Right), a
    /// construction plane's name or id, a picked planar face `{face: [x, y, z], body?, index?,
    /// path?, fixed?}`, or an explicit plane `{origin?, x_dir, y_dir}` in mm. The stack runs
    /// along its normal.
    pub plane: SketchPlane,
    /// The first section's distance from `plane` along its normal. Default: where the body
    /// starts along the normal.
    #[serde(default)]
    pub from: Option<LengthExpr>,
    /// The last section's distance from `plane` along its normal. Default: where the body ends
    /// along the normal. `from` and `to` may be given either way round; a range wholly outside
    /// the body is refused.
    #[serde(default)]
    pub to: Option<LengthExpr>,
    /// The distance between sections, more than 0.
    pub spacing: LengthExpr,
    /// The most sections the stack may make, from 1 to 1000. Default: 100. A stack that needs
    /// more is refused, naming the spacing that fits.
    #[serde(default)]
    pub max_sections: Option<u32>,
    /// Extrude each section's material (its outlines, not the holes in them) to the next
    /// plane, whether or not that plane met the mesh, the last one a spacing on but never past
    /// the body, each slab a new body named after the mesh body (`<body> slab 1`, …). They are
    /// not joined: neighbouring slabs meet on outlines fitted section by section, which a boolean
    /// would have to merge. A slab that cannot be built is listed in `skipped`, with why, and
    /// the rest stand. Default: false.
    #[serde(default)]
    pub extrude: Option<bool>,
    /// The start of the sketches' names, at most 100 characters. Default: `Section`. When a
    /// sketch of the stack would take a name already in the design, the stack starts its names
    /// with the first of `<name> 2`, `<name> 3`… that is free.
    #[serde(default)]
    pub name: Option<String>,
}

/// A section that made a sketch but no slab, and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SkippedSection {
    /// The sketch's id.
    pub sketch: u64,
    /// Why it made no slab.
    pub reason: String,
}

/// What `mesh.section_stack` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshSectionStackResult {
    /// The sketches made, one for each plane that met the mesh, in order along the normal.
    pub sketches: Vec<u64>,
    /// How many planes the stack cut.
    pub planes: usize,
    /// How many planes missed the mesh, so made no sketch.
    pub empty: usize,
    /// The extrude features made, in order.
    pub slabs: Vec<u64>,
    /// The bodies the slabs make, one each (empty without `extrude`).
    pub bodies: Vec<String>,
    /// Sections that made no slab, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedSection>,
    /// The timeline folder holding the stack's features.
    pub group: Option<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Create a reduced mesh in the source body's component, leaving the source unchanged.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MeshReduceParams {
    /// Mesh body name; omitted or blank uses the selected body.
    #[serde(default)]
    pub body: Option<String>,
    /// Desired positive triangle count. Specify this or `percentage`, not both.
    #[serde(default)]
    pub triangle_count: Option<usize>,
    /// Percentage of triangles to retain, strictly between 0 and 100.
    #[serde(default)]
    pub percentage: Option<f64>,
    /// The reduced mesh takes the source body's place and name, the source left in the timeline only.
    /// Default: false, a separate copy beside the source.
    #[serde(default)]
    pub replace_source: Option<bool>,
    /// Timeline feature name.
    #[serde(default)]
    pub name: Option<String>,
    /// Existing participating bodies.
    #[serde(default)]
    pub participants: Option<StringList>,
}

/// Feature result with the requested and actual triangle counts.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MeshReduceResult {
    #[serde(flatten)]
    pub feature: super::features::FeatureResult,
    pub original_triangles: usize,
    pub target_triangles: usize,
    pub achieved_triangles: usize,
}
