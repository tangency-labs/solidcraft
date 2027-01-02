//! Inspection: measure bodies, describe the document, sketches and model topology.

use solidcraft_geom::prelude::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::expr;
use solidcraft_kernel::{FaceSurface, FaceSurfaceKind};
use solidcraft_sketch::CurveKind;

use super::CommandSpec;
use crate::params::{bad, bool_, str_, string_list, vec3};
use crate::schema::appearance::{IdentificationColorParams, IdentificationColorResult};
use crate::schema::inspect::{
    BodiesDetail, BodyDistance, ClassifiedPoint, ClassifyPointsParams, ClassifyPointsReply, ClassifyPointsResult, DistanceToBodyParams,
    DistanceToBodyResult, DocumentBodies, GeometryDefect, HistoryStep, MEASURE_BODY_AND_BODIES, MEASURE_ITEMS_NO_PAGING, TimelineDetail,
    TimelineFolder, TimelineRow, measure_body_not_a_name, read_limit, read_offset,
};
use crate::schema::inspect::{
    BodyCount, BodyFailure, BodyFeaturesParams, BodyFigures, BodyListParams, BodyMeasurement, BodyName, BodyNames, BodyOutcome, BoundingBox,
    ColoredComponentsParams, ColoredComponentsResult, CommandEntry, CommandsParams, CurveShape, DiskStamp, DocInfoParams, DocInfoResult,
    DocumentBody, DocumentBodyDetail, DocumentInspectParams, DocumentInspectResult, DocumentParam, DocumentRevisionParams, DocumentSketch, FaceCone,
    FaceCylinder, FaceKernelInfo, FaceKernelInfoParams, FaceSphere, FaceTorus, KernelBlendKind, KernelCounts, KernelCurveKind, KernelEdgeCurves,
    KernelFaceKind, KernelFeatureTime, KernelSplineNet, ListedMaterial, MaterialAssignParams, MaterialAssignResult, MaterialListParams,
    MaterialListResult, MeasureParams, MeasureResult, MeasureTotal, Measured, MeasuredBodies, MeasuredBody, MeasuredSummary, ModelBodyFeatures,
    ModelEdge, ModelEdges, ModelFace, ModelFaces, ModelThread, ModelThreads, ModelThreadsParams, PointClassRow, PointClassesResult, PointFixedBy,
    ProfilePiece, RevisionResult, SketchConstraint, SketchCurve, SketchInspectParams, SketchInspected, SketchPoint, SketchProfile, SketchWire,
    SplineTangentHandle, SummaryBody, SummaryBodyFailure, SummaryBodyFigures, SummaryBodyOutcome, SummaryTotal, SurfaceCurvature, SurfaceType,
    SurfaceTypesParams, SurfaceTypesResult, SurfaceValue, TimelineEntry, TimelineSummary, ValueAtParams, ValueAtResult, WireArcInfo, WireControlInfo,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CLASSIFY_POINTS_CONTRACT: TypedContract<ClassifyPointsParams> = TypedContract::new();
const DISTANCE_TO_BODY_CONTRACT: TypedContract<DistanceToBodyParams> = TypedContract::new();
const IDENTIFICATION_COLOR_CONTRACT: TypedContract<IdentificationColorParams> = TypedContract::new();
const VALUE_AT_CONTRACT: TypedContract<ValueAtParams> = TypedContract::new();
const COLORED_COMPONENTS_CONTRACT: TypedContract<ColoredComponentsParams> = TypedContract::new();
const SURFACE_TYPES_CONTRACT: TypedContract<SurfaceTypesParams> = TypedContract::new();
const FACE_KERNEL_INFO_CONTRACT: TypedContract<FaceKernelInfoParams> = TypedContract::new();
const BODY_LIST_CONTRACT: TypedContract<BodyListParams> = TypedContract::new();
const THREADS_CONTRACT: TypedContract<ModelThreadsParams> = TypedContract::new();
const BODY_FEATURES_CONTRACT: TypedContract<BodyFeaturesParams> = TypedContract::new();
const MEASURE_CONTRACT: TypedContract<MeasureParams> = TypedContract::new();
const DOCUMENT_INSPECT_CONTRACT: TypedContract<DocumentInspectParams> = TypedContract::new();
const DOCUMENT_REVISION_CONTRACT: TypedContract<DocumentRevisionParams> = TypedContract::new();
const DOC_INFO_CONTRACT: TypedContract<DocInfoParams> = TypedContract::new();
const SKETCH_INSPECT_CONTRACT: TypedContract<SketchInspectParams> = TypedContract::new();
const MATERIAL_ASSIGN_CONTRACT: TypedContract<MaterialAssignParams> = TypedContract::new();
const MATERIAL_LIST_CONTRACT: TypedContract<MaterialListParams> = TypedContract::new();
const COMMANDS_CONTRACT: TypedContract<CommandsParams> = TypedContract::new();
const SYMMETRY_CONTRACT: TypedContract<crate::schema::inspect::InspectSymmetryParams> = TypedContract::new();
const GROUND_CLEARANCE_CONTRACT: TypedContract<crate::schema::inspect::InspectGroundClearanceParams> = TypedContract::new();

#[path = "appearance_chain.rs"]
mod appearance_chain;

#[path = "appearance_gestures.rs"]
pub(super) mod appearance_gestures;

#[path = "body_features.rs"]
mod body_features;

mod body_page;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.classify_points", "Classify Points", crate::checked!("inspect.classify_points", classify_points))
        .icon("inspect")
        .noundo().read_only()
        .contract(&CLASSIFY_POINTS_CONTRACT)
        .output(output_schema_for::<ClassifyPointsReply>)
        .params(
            "body: name; points: 1–256 world-space [x,y,z] in mm; face?: face name or point on a face; classes_only?: true gives the class of each point \
             alone (not with face) → results in input order: \
             {class: inside|outside|on}. Boundary results include face (persistent name) and normal (outward unit vector). Exact trimmed geometry. \
             In a face interior the gap may reach the sum of the body and face tolerances (0.00002 mm if each is 0.00001 mm). \
             At a vertex the sum of the body and vertex tolerances applies per axis. At shared edges/vertices, face selects the normal, \
             otherwise the first containing face in model.faces order. With classes_only there is no face and no normal, so the tip of a cone, \
             which has no single normal and is refused otherwise, is on; class can then be undecided, where the kernel cannot tell a region's \
             material. Mesh bodies refused",
        ),
    CommandSpec::new("inspect.distance_to_body", "Distance to Body", crate::checked!("inspect.distance_to_body", distance_to_body))
        .icon("inspect")
        .noundo().read_only()
        .contract(&DISTANCE_TO_BODY_CONTRACT)
        .output(output_schema_for::<DistanceToBodyResult>)
        .params(
            "body: name of a closed exact body; points: 1–256 world-space [x,y,z] in mm → results in input order: \
             {distance_mm (negative inside material, zero on the boundary at modelling tolerance, positive outside), \
             closest (world-space point on the trimmed surface), face (persistent name from model.faces)}",
        ),
    CommandSpec::new("inspect.value_at", "Value at Point", crate::checked!("inspect.value_at", value_at))
        .icon("inspect")
        .noundo().read_only()
        .contract(&VALUE_AT_CONTRACT)
        .output(output_schema_for::<ValueAtResult>)
        .params(
            "body: name; at: [x,y,z] a world-space point on the body in mm (it may lie on the display mesh: it is moved to the nearest \
             point of the exact faces; one farther off than 1 mm, or than 0.3 % of a large body's size, is refused); values: [draft, curvature, thickness, overhang] \
             (at least one); pull?: X, Y, Z or [x,y,z] direction for draft (default +Z); thickness: method? (ray or ball), edge_margin? (length); \
             overhang: direction? (build axis), angle?, angle_tolerance_deg? (0…90). Defaults from the active analysis or ray, 0, +Z, 45, 0 \
             → face (model.faces index), at (the point on the exact \
             face), normal (outward), draft_deg? (90° less the angle between normal and pull: positive where the face looks along the pull), \
             curvature? {max_per_mm, min_per_mm (positive round the material), min_radius_mm (null: flat)}, thickness_mm?, overhang_deg? (positive downward), \
             overhang? (past the limit and off the plate), on_build_plate?, exact, note? (why a value asked for \
             is left out: the tip of a cone has no normal). Mesh bodies refused",
        ),
    CommandSpec::new("inspect.face_kernel_info", "Face Kernel Info", crate::checked!("inspect.face_kernel_info", face_kernel_info))
        .icon("inspect")
        .noundo().read_only()
        .contract(&FACE_KERNEL_INFO_CONTRACT)
        .output(output_schema_for::<FaceKernelInfo>)
        .params(
            "body: name; face: model.faces index → kind (plane|plane_through|cylinder|cone|sphere|ball_patch|torus|spline|nurbs|revolution|\
             blend|sweep|mesh|other: the label the kernel stores), blend?, profile?, nurbs_form, net? ({degree, points, knots, rational}), forward, \
             loops, edges, seam_edges, vertices, edge_curves [{curve, count}], domain, tolerance, area, cylinder?/cone?/sphere?/torus?, made_by and \
             body_built_by ({id, name, ms}: the feature's build time; the kernel keeps none per face)",
        ),
    CommandSpec::new("inspect.colored_components", "Component Colors", crate::checked!("inspect.colored_components", colored_components))
        .at("SOLID", "INSPECT")
        .icon("colored_components")
        .noundo()
        .contract(&COLORED_COMPONENTS_CONTRACT)
        .output(output_schema_for::<ColoredComponentsResult>)
        .params("enabled?: bool (omitted: toggle); temporary component colours, without changing appearances"),
    CommandSpec::new("inspect.surface_types", "Surface Types", crate::checked!("inspect.surface_types", surface_types))
        .at("SOLID", "INSPECT")
        .icon("inspect")
        .noundo()
        .contract(&SURFACE_TYPES_CONTRACT)
        .output(output_schema_for::<SurfaceTypesResult>)
        .params(
            "enabled?: bool (omitted: toggle); colours every face by the surface label the kernel stores it on (plane, cylinder, ..., \
             B-spline, NURBS), in the component colours' palette, without changing appearances",
        ),
    CommandSpec::new("inspect.measure", "Measure", crate::checked!("inspect.measure", measure))
        .for_viewing()
        .at("SOLID", "INSPECT")
        .icon("measure")
        .key("I")
        .noundo().read_only()
        .contract(&MEASURE_CONTRACT)
        .output(output_schema_for::<MeasureResult>)
        .params("bodies?: [names] (default all), or body?: name for one; within?: {min:[x,y,z], max:[x,y,z]} (world mm); mode?: intersects|inside (default intersects, includes touching); names_only?: bool (each world body's name and its definition's, nothing measured); count_only?: bool (only body_count of matching bodies, nothing listed or measured); summary?: bool (per body only name, volume_mm3, bbox, faces and closed, plus total.volume_mm3 and total.bbox); limit?: integer (>=1, page the bodies list, adding offset and truncated while body_count keeps the total matching count and total sums the page); offset?: integer (>=0, skip this many matching bodies first) → closed per body; volume_mm3, center_of_mass, density_g_cm3 and mass_g only for closed, consistently oriented bodies (mass_g 0 for a body left out of the mass, body.mass); area, bbox and counts for all; total.bbox is the union of measured body boxes in the page (omitted when none); total.open_bodies_skipped counts bodies excluded from volume/mass totals; unmeasured_bodies?: [{body, reason}] and warnings? name bodies that could not be measured at all (left out of every total); unfiltered count_only and names_only with limit can include placements beyond the geometry walk; large name pages can be shortened to limit memory use (advance offset by the returned length); warnings? also says when the geometry walk can leave bodies out of measurements, or the count itself is incomplete; or items: [1-2 selections, or 3-64 round edges or cylinder faces with parallel axes] (face/edge: type, body, and point on it or index from model.faces/model.edges, or both) → length/area/volume; a face's perimeter_mm, with outer_perimeter_mm and inner_perimeter_mm on a flat face with holes; area_moments of a flat face {centroid, x_axis, y_axis, ixx_mm4, iyy_mm4, ixy_mm4} about its centroid, with a straight edge along the face as the second item the X axis runs along that edge; diameter, radius, circumference or arc_length/angle_deg of circles, arcs and cylinders, diameter and radius of a flat face bounded by one circle; slot sizes; min (distance_mm, from, to), max, center_distance (centre to centre, or from an axis) and angle; part_offsets for two faces on one placed part (path, name and signed delta, max_delta or center_delta in its axes, mm); three or more round items (a row of holes, a bolt circle): spacing {pattern: line|circle|none, order, gaps (centre to centre, in order along the row or round the circle), span, even, pitch, odd_gaps, and for a circle pcd, pcd_center, angle_deg}"),
    CommandSpec::new("inspect.symmetry", "Check Symmetry", crate::checked!("inspect.symmetry", symmetry))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&SYMMETRY_CONTRACT)
        .output(output_schema_for::<crate::schema::inspect::InspectSymmetryResult>)
        .params("plane?: XY|XZ|YZ (default XZ); offset?: mm (default 0); pairs?: [[bodyA, bodyB]]; tolerance?: mm (default 0.01) → symmetric, max_volume_diff_mm3, max_centroid_offset_mm, max_bbox_mirror_error_mm, pairs: [{a, b, symmetric, volume_diff_mm3, volume_diff_pct, centroid_offset_mm, bbox_mirror_error_mm}]"),
    CommandSpec::new("inspect.ground_clearance", "Ground Clearance", crate::checked!("inspect.ground_clearance", ground_clearance))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&GROUND_CLEARANCE_CONTRACT)
        .output(output_schema_for::<crate::schema::inspect::InspectGroundClearanceResult>)
        .params("contacts: [2+ body names resting on ground]; check: [1+ body names to check]; up?: [x,y,z] (default [0,0,1]); forward?: [x,y,z] (default [1,0,0]) → plane_origin, plane_normal, deck_angle_deg, all_clear, min_clearance_mm, bodies: [{body, clearance_mm, clears}]"),
    CommandSpec::new("document.inspect", "Inspect Design", crate::checked!("document.inspect", inspect))
        .icon("inspect")
        .noundo().read_only()
        .contract(&DOCUMENT_INSPECT_CONTRACT)
        .output(output_schema_for::<DocumentInspectResult>)
        .params(
            "measure?: bool (include body measurements); sketch_counts?: bool (each sketch also gives its plane and its number of points and constraints); \
             history?: bool (also undo_history and redo_history: the labels of the steps edit.undo and edit.redo would take, next first, with how many commands each takes back; nothing is undone); \
             timeline?: true (default) | \"summary\" (each feature as id, name, type, with error, warning, suppressed and rolled_back only when set) | false (left out); \
             bodies?: true (default; each body with visible, false when it is hidden itself, by a placement above it, by its Browser folder or by an Isolate) | \
             \"names\" (only the body names, nothing measured) | false (left out); \
             limit?: integer (>=1, at most this many entries in bodies and in timeline; adds bodies_total, bodies_truncated, timeline_total, timeline_truncated, offset and truncated); \
             offset?: integer (>=0, skip this many entries first in bodies and in timeline)",
        ),
    CommandSpec::new("document.revision", "Design Revision", crate::checked!("document.revision", revision))
        .icon("inspect")
        .noundo()
        .contract(&DOCUMENT_REVISION_CONTRACT)
        .output(output_schema_for::<RevisionResult>)
        .params(
        "→ document_id (the open design's identity, new on opening or starting a design), \
         revision (moves whenever the design, what is hidden or a component's uncaptured position changes, \
         never on a selection or a view; from one counter for the whole run, so it never repeats). Read-only",
    ),
    CommandSpec::new("doc.info", "Design File Info", crate::checked!("doc.info", design_file_info))
        .any_part()
        .doc_only()
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&DOC_INFO_CONTRACT)
        .output(output_schema_for::<DocInfoResult>)
        .params(
            "→ path (the design's file; null until it is first saved), read_only (a save to its own file is refused), \
             unsaved (changes its file does not hold, as document.inspect's dirty), disk ({len, modified_ns}: size in bytes and \
             modification time in nanoseconds since the Unix epoch as a decimal string, when it was opened or last saved; \
             null without a file, in the browser, or when they could not be read), \
             document_id (as document.revision), version (the SolidCraft version that answers this, \
             from its running build). In a plugin run: the design the run started on, as it was before the run. Read-only",
        ),
    CommandSpec::new("sketch.inspect", "Inspect Sketch", crate::checked!("sketch.inspect", sketch_inspect))
        .at("SKETCH", "INSPECT")
        .icon("inspect")
        .noundo().read_only()
        .contract(&SKETCH_INSPECT_CONTRACT)
        .output(output_schema_for::<SketchInspected>)
        .params("sketch?: id|name (default active)"),
    CommandSpec::new("model.edges", "List Edges", crate::checked!("model.edges", model_edges))
        .icon("inspect")
        .noundo().read_only()
        .contract(&BODY_LIST_CONTRACT)
        .output(output_schema_for::<ModelEdges>)
        .params("body: name, at?: feature id|name (the body as it was right after that feature, without moving the history marker; not past the marker)"),
    CommandSpec::new("model.faces", "List Faces", crate::checked!("model.faces", model_faces))
        .icon("inspect")
        .noundo().read_only()
        .contract(&BODY_LIST_CONTRACT)
        .output(output_schema_for::<ModelFaces>)
        .params(
        "body: name, at?: feature id|name (as model.edges' at) → per face: index, name (what face.delete, sheet.convert `face`, solid.shell … take in place of a point), exact, area, centroid (not always on the face), \
         plane_normal, point (a point on the face that picks it), cylinder? ({origin, axis, radius} of a cylindrical face), \
         surface_type (plane|cylinder|cone|sphere|torus|spline|other), cone? ({apex, axis, half_angle_deg}), sphere? ({center, radius}), \
         torus? ({center, axis, major, minor})",
    ),
    CommandSpec::new("model.threads", "List Threads", crate::checked!("model.threads", model_threads))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&THREADS_CONTRACT)
        .output(output_schema_for::<ModelThreads>)
        .params(
            "no parameters → threads: [{feature, body, designation, major_diameter, radius, pitch, internal, series, class?, hand, starts, axis_point, axis, start, end}] \
             (mm), the threads of the design as built, cosmetic and modelled, in timeline order: none from a suppressed feature or one past the history marker. Read-only",
        ),
    CommandSpec::new("model.body_features", "List Body Features", crate::checked!("model.body_features", body_features::model_body_features))
        .icon("inspect")
        .noundo()
        .contract(&BODY_FEATURES_CONTRACT)
        .output(output_schema_for::<ModelBodyFeatures>)
        .params(
            "body?: name (a placed copy's name means the body it shows; default every body) → bodies: [{body, features: [{id, name}]}], \
             in timeline order the feature that created each body, every later one that changed it, and those of bodies consumed into it. Read-only",
        ),
    CommandSpec::new("material.assign", "Physical Material", crate::checked!("material.assign", physical_material))
        .at("SOLID", "MODIFY")
        .icon("material")
        .contract(&MATERIAL_ASSIGN_CONTRACT)
        .output(output_schema_for::<MaterialAssignResult>)
        .params("bodies: [names]; material: name (Steel, Aluminum, ABS Plastic, …, or one made with material.create; `material.list`) | entry: a library entry's id (library.entry.list), copied into the design with its receipt in the same undo step (an old built-in material is named, not copied) | follow: true (take the bodies' own material away, so each has the one of the Frame Member, Endplate Connector or copied body it comes from again; refused for a body that comes from none) → material (the first body's with follow), entry?, reused?"),
    CommandSpec::new("appearance.identification_color", "Identification Color", crate::checked!("appearance.identification_color", set_identification_color))
        .icon("colored_components")
        .contract(&IDENTIFICATION_COLOR_CONTRACT)
        .output(output_schema_for::<IdentificationColorResult>)
        .params("One of body: name, feature: id or component: id (0 for the design). color?: #rrggbb or [r,g,b], omitted to clear. Setting a colour turns Component Colors on. uniform?: true covers local colours on a body or component without removing them."),
    CommandSpec::new("appearance.assign", "Appearance", crate::checked!("appearance.assign", appearance))
        .at("SOLID", "MODIFY")
        .icon("appearance")
        .key("A")
        .contract(&ASSIGN_CONTRACT)
        .output(crate::schema::output_schema_for::<AppearanceAssignResult>)
        .params(
        "bodies?: [names]; faces?: [[x,y,z] on faces] (body?: which body, default the nearest); components?: [names or ids, or occurrence names]; \
             appearance?: library name or stable starter.* ID (appearance.library), or in the app a look's name or entry ID in the kept local library (a name several looks share is refused) | color: \"#rrggbb\" or [r, g, b] (0–255), opacity? (0–1, default 1); \
             entry?: a library appearance entry's id (library.entry.list), in place of the look keys: its look, copied with its receipt (library.entry.status); \
             name?: inert copied look label (requires color, mutually exclusive with appearance); pbr?: {metallic:0..1, roughness:0.045..1, dielectric_ior:1..3} (all three required; requires color/appearance and opacity 1); a starter ID or registered starter name resolves its recipe before color overrides; omitted pbr retains that response and pbr: null explicitly clears it. Unavailable glass recipes refuse through either selector. Other custom labels with an explicit color retain legacy scalar behavior. emissive?: {color, strength: 0 (off) to 10000} (requires color/appearance): the glow of a lit surface such as an LED, saved with the look and written to GLB; the views do not draw it yet; left out, the look has no glow. Neither appearance nor color (or color: null): clear, so the face follows its body, the body its component, the component its material; a clear at the exact point a face look is stored at (appearance.list) takes it away even where a rebuild left that point on no face",
    ),
    CommandSpec::new("appearance.copy", "Copy Look", crate::checked!("appearance.copy", appearance_gestures::copy)).icon("copy").noundo().key("Ctrl+Alt+C")
        .contract(&COPY_CONTRACT).output(crate::schema::output_schema_for::<AppearanceCopyResult>)
        .params("target: appearance.chain target. Copies its resolved look to a transient session clipboard. No document change or dialogs."),
    CommandSpec::new("appearance.paste", "Paste Look", crate::checked!("appearance.paste", appearance_gestures::paste)).icon("paste").key("Ctrl+Alt+V")
        .contract(&PASTE_CONTRACT).output(crate::schema::output_schema_for::<AppearanceAssignResult>)
        .params(
            "bodies/faces/components: appearance.assign targets, and no look keys: the look is the one appearance.copy put in the clipboard. \
             Applies it atomically in one undo step; no dialogs.",
        ),
    CommandSpec::new("appearance.favorite", "Favorite Look", crate::checked!("appearance.favorite", appearance_gestures::favorite)).icon("favorite_look").noundo().doc_only()
        .contract(&FAVORITE_CONTRACT).output(crate::schema::output_schema_for::<AppearanceFavoriteResult>)
        .params("look: appearance.assign look keys (appearance, or color/name/opacity/pbr); favorite: true to mark, false to unmark → the validated look and the preference; UI library preference only, no document change or dialogs."),
    CommandSpec::new("appearance.chain", "Appearance Chain", crate::checked!("appearance.chain", appearance_chain::chain)).icon("inspect").noundo()
        .contract(&CHAIN_CONTRACT).output(crate::schema::output_schema_for::<AppearanceChainResult>)
        .params(
            "target: {body: name} | {body: name, face: zero-based model.faces index} | {component: name or id}; a placed copy's name (`KB (K:2)`, `K:2`) means the body or component it shows. Returns steps [{step: face|body|component|material, look: {name,color,opacity,pbr?} or null}] in precedence order and active (step or null). Component material is the common default look of its directly owned bodies, null if mixed/empty. Imported paint is a display fallback outside the four steps. Read-only; no dialogs",
        ),
    CommandSpec::new("appearance.replace", "Replace Appearance", crate::checked!("appearance.replace", appearance_chain::replace))
        .icon("appearance")
        .contract(&REPLACE_CONTRACT)
        .output(crate::schema::output_schema_for::<AppearanceReplaceResult>)
        .params(
            "from: library name | saved look {name,color,opacity,pbr?} (copy appearance.list in_design); to: library name | assignment look {appearance? | color, name?, opacity?, pbr?} (appearance.assign rules; no clear). Matches the full look including name and PBR. scope?: {bodies?: [names], components?: [names or ids]} (a placed copy's name means the body or component it shows), at most 10000 targets; body scope includes face overrides, component scope selects only the component override. Omitted scope means all overrides, including hidden/suppressed ones; physical defaults are unchanged. Duplicate targets count once. Returns count of rewritten overrides; zero adds no history. One undo step, atomic; no dialogs. Designs above 100000 overrides refuse",
        ),
    CommandSpec::new("appearance.library", "Appearance Library", crate::checked!("appearance.library", appearance_library))
        .icon("library")
        .noundo()
        .contract(&LIBRARY_CONTRACT)
        .output(crate::schema::output_schema_for::<AppearanceLibraryResult>)
        .params("→ 20 legacy scalar appearances, six opaque PBR finishes and 40 starter recipes with IDs, categories, provenance, requirements and availability; six starter glass recipes are unavailable"),
    CommandSpec::new("appearance.list", "List Appearances", crate::checked!("appearance.list", appearance_list))
        .icon("list")
        .noundo()
        .contract(&LIST_CONTRACT)
        .output(crate::schema::output_schema_for::<AppearanceListResult>)
        .params(
            "body?: name (or a placed copy's, `KB (K:2)`: the body it shows); active_only?: bool (default false; true omits overrides whose body or component is not in the active model) → assigned appearances (inactive_bodies lists body overrides absent from the active model); in_design: every look the design shows, with sources (assigned|material|imported), the bodies, faces and components it is given to, material_bodies, imported_bodies and imported_faces [{body, face}]; with body, its resolved look and its faces' (face index, look)",
        ),
    CommandSpec::new("material.list", "List Materials", crate::checked!("material.list", material_list))
        .icon("list")
        .noundo()
        .doc_only()
        .contract(&MATERIAL_LIST_CONTRACT)
        .output(output_schema_for::<MaterialListResult>)
        .params("→ built-in and design-owned materials (user: true, look, optional physical_card/physical_validation/density_comparison). Read-only; candidate engineering records do not certify sources or supply a solver"),
    CommandSpec::new("engine.commands", "List Commands", crate::checked!("engine.commands", commands))
        .any_part()
        .icon("list")
        .noundo()
        .contract(&COMMANDS_CONTRACT)
        .output(output_schema_for::<Vec<CommandEntry>>)
        .params(
            "no parameters → [{id, label, tab, panel, icon, shortcut, params, enabled, state: {checked, pressed}, disabled_reason, planned?}]: every command in toolbar order, \
             then the runtime entries of the installed plugins. params is the command's description as prose; enabled says whether it can run now, \
             and disabled_reason why not (null when it can). engine.describe gives one command's schemas",
        ),
    CommandSpec::new("engine.script_types", "Script Types", crate::checked!("engine.script_types", script_types)).any_part()
        .icon("list")
        .noundo()
        .doc_only()
        .contract(&SCRIPT_TYPES_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::inspect::ScriptTypesResult>)
        .params("commands?: [ids or families, e.g. \"solid.box\", \"sketch\"]. Returns {declarations, commands}: the TypeScript declarations (.d.ts) of what a run_script script can call, generated from the command registry: each command as a function taking its parameters as one object (its input schema as the type) and returning its result (its output schema), plus check, expect and cmd. Left out, every command (over a megabyte); give the families you use. Read-only."),
    CommandSpec::new("engine.describe", "Describe Command", crate::checked!("engine.describe", describe)).any_part()
        .icon("list")
        .noundo()
        .doc_only()
        .contract(&DESCRIBE_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::inspect::DescribeResult>)
        .params("command: a command id. Returns {id, label, params, input, output} (and param_warnings in the warn parameter-check mode): the command's parameter documentation and, once the command has a typed contract, the JSON Schemas (2020-12) of its parameters and of a successful result (null otherwise). Read-only."),
];

/// Does `body` enclose a volume? A B-rep body does when every shell is closed and consistently
/// oriented (not a surface body), a mesh body when every triangle side is shared by exactly two
/// triangles. Only that is asked: other findings of a full validity check (faces that don't
/// mesh, tolerance gaps of an imported solid) don't take a closed body's volume away, and the
/// check stays cheap for designs with many bodies.
pub(crate) fn encloses_volume(body: &solidcraft_kernel::Body) -> bool {
    if body.is_mesh() { body.is_closed_mesh() } else { !body.is_surface() }
}

pub fn measure_json(b: &solidcraft_doc::ModelBody) -> Value {
    serde_json::to_value(measure_sheet(b, None)).unwrap_or_default()
}

pub(super) fn measure_body(
    b: &solidcraft_doc::ModelBody,
    definitions: Option<&solidcraft_doc::ModelState>,
) -> Result<solidcraft_kernel::BodyMeasure> {
    let mut measured = b.measure()?;
    // A sheet's perforation fields (#732): their holes, which the body does not have, come off
    // what it measures.
    if let Some(state) = definitions
        && let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty())
    {
        let definition = state.body(b.definition_name()).ok_or_else(|| EngineError::Other(format!("missing sheet body `{}`", sheet.body)))?;
        // A body transfer moves the geometry and sheet metadata together. Apply only
        // the placement relative to the current definition, so holes move once.
        let inverse = solidcraft_doc::mat_inverse(&definition.source_transform)
            .ok_or_else(|| EngineError::Other(format!("invalid sheet placement for `{}`", sheet.body)))?;
        let placement = solidcraft_doc::mat_mul(&b.source_transform, &inverse);
        sheet.correct_perforation_properties(&mut measured, &placement)?;
    }
    Ok(measured)
}

pub(crate) fn measure_sheet(b: &solidcraft_doc::ModelBody, definitions: Option<&solidcraft_doc::ModelState>) -> BodyMeasurement {
    let name = b.name.clone();
    match measure_body(b, definitions) {
        Ok(m) => {
            let closed = b.is_closed();
            let outcome = BodyOutcome::Measured(BodyFigures {
                closed,
                volume_mm3: closed.then_some(m.volume),
                area_mm2: m.area,
                center_of_mass: closed.then(|| m.centroid.into()),
                bbox: BoundingBox { min: m.bbox.min.into(), max: m.bbox.max.into() },
                faces: count(m.merged.faces),
                edges: count(m.merged.edges),
                vertices: count(m.merged.vertices),
                face_types: m.merged.face_types,
                kernel: KernelCounts { faces: m.faces, edges: m.edges, vertices: m.vertices, shells: m.shells },
                measured_by: m.measured_by.to_string(),
                notes: m.notes,
            });
            BodyMeasurement { name, outcome }
        }
        Err(e) => measure_failed(name, e.to_string()),
    }
}

fn measure_failed(name: String, error: String) -> BodyMeasurement {
    BodyMeasurement { name, outcome: BodyOutcome::Failed(BodyFailure { error, faces: None, edges: None, vertices: None }) }
}

/// A topology count as the replies give it.
fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(0)
}

/// A reply as JSON: the commands build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn typed_reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

impl BodyMeasurement {
    /// The volume, when the body has one that is a number.
    fn volume(&self) -> Option<f64> {
        match &self.outcome {
            BodyOutcome::Measured(f) => f.volume_mm3.filter(|v| v.is_finite()),
            BodyOutcome::Failed(_) => None,
        }
    }
}

/// Parse the region before any measurement; a malformed box must never become an unfiltered query.
pub(super) fn measure_region(p: &Value, cmd: &str) -> Result<Option<(solidcraft_geom::Aabb3, bool)>> {
    let Some(region) = p.get("within") else {
        if p.get("mode").is_some() {
            return Err(bad(cmd, "`mode` requires `within`"));
        }
        return Ok(None);
    };
    let min = region.get("min").and_then(vec3).ok_or_else(|| bad(cmd, "`within.min` must be a point [x, y, z]"))?;
    let max = region.get("max").and_then(vec3).ok_or_else(|| bad(cmd, "`within.max` must be a point [x, y, z]"))?;
    let bounds = solidcraft_geom::Aabb3 { min, max };
    if bounds.is_empty() {
        return Err(bad(cmd, "`within.min` must not exceed `within.max`"));
    }
    let inside = match p.get("mode") {
        None => false,
        Some(Value::String(mode)) if mode == "intersects" => false,
        Some(Value::String(mode)) if mode == "inside" => true,
        _ => return Err(bad(cmd, "`mode` must be intersects or inside")),
    };
    Ok(Some((bounds, inside)))
}

/// The feature that failed to build the body `name`, and its error: (feature name, error). The
/// name may be the body's own or, for a component placed more than once, its name in a placement
/// (`Box (Part:2)`), which the design gives it as it gives the bodies that are built (#30248).
pub(super) fn unbuilt_body<'a>(s: &'a Session, name: &str) -> Option<(&'a str, &'a str)> {
    let definitions = s.model.state();
    let placements = s.doc.placements();
    let names = |f: &solidcraft_doc::Feature| {
        f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).any(|own| {
            own == name || placements.iter().any(|(c, path, _)| *c == f.component && s.doc.world_body_name(&definitions, own, *c, path) == name)
        })
    };
    s.doc.features.iter().filter(|f| !f.suppressed && names(f)).find_map(|f| Some((f.name.as_str(), s.model.result(f.id)?.error.as_deref()?)))
}

/// The bodies `inspect.measure` is asked for: `bodies`, or `body` for one, as the MCP `measure`
/// tool names it. None named means every body.
fn measured_names(p: &Value, cmd: &str) -> Result<Vec<String>> {
    match p.get("body") {
        None | Some(Value::Null) => string_list(cmd, p, "bodies"),
        Some(_) if p.get("bodies").is_some_and(|v| !v.is_null()) => Err(bad(cmd, MEASURE_BODY_AND_BODIES)),
        Some(Value::String(name)) => Ok(vec![name.clone()]),
        Some(v) => Err(bad(cmd, measure_body_not_a_name(v))),
    }
}

fn measure(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.measure";
    if let Some(items) = p.get("items") {
        if p.get("within").is_some() || p.get("mode").is_some() {
            return Err(bad(cmd, "`within` and `mode` cannot be combined with `items`"));
        }
        if ["count_only", "limit", "offset"].iter().any(|k| p.get(k).is_some()) {
            return Err(bad(cmd, MEASURE_ITEMS_NO_PAGING));
        }
        return super::measure_sel::measure_selections(s, items);
    }
    let region = measure_region(p, cmd)?;
    let limit = read_limit(p.get("limit")).map_err(|e| bad(cmd, e))?;
    let offset = read_offset(p.get("offset")).map_err(|e| bad(cmd, e))?;
    let want = measured_names(p, cmd)?;
    let count_only = bool_(p, "count_only").unwrap_or(false);
    let names_only = bool_(p, "names_only").unwrap_or(false);
    // The number and names of placed bodies need neither transformed geometry nor a full list
    // of placements. A box or a specific world name still needs the world we can measure.
    if !s.doc.occurrences.is_empty() && want.is_empty() && region.is_none() && (count_only || (names_only && limit.is_some())) {
        let measured = body_page::measure(&s.doc, &s.model.state(), if count_only { None } else { limit }, offset.unwrap_or(0));
        return typed_reply(cmd, MeasureResult { measured, param_warnings: Vec::new() });
    }
    // The world has the bodies of the placements the walk reaches: in a design placing more than
    // it walks (#34440), all of them, or all within a box, are not every body the design has.
    // Said, so that the count and totals are not taken for the whole design's. Bodies named one
    // by one are all there or refused below.
    let walk_warnings = if want.is_empty() && !s.doc.placements_complete() { vec![placements_left_out()] } else { Vec::new() };
    let definitions = s.model.state();
    let st = s.world_state()?;
    let mut selected: Vec<_> = st.bodies.iter().filter(|b| want.is_empty() || want.contains(&b.name)).collect();
    // A name given twice is one body, as in the other body lists: only a name no body has is refused.
    if want.iter().any(|name| !selected.iter().any(|b| &b.name == name)) {
        // A body its feature failed to build is named by the feature's error, not as unknown
        // (a Cable body at a pose its sweep failed at, #30248).
        let missing_names: Vec<&String> = want.iter().filter(|name| !selected.iter().any(|b| &b.name == *name)).collect();
        let failed = missing_names.iter().copied().find_map(|name| {
            unbuilt_body(s, name).map(|(feature, error)| format!("body `{name}` is not built: feature `{feature}` failed: {error}"))
        });
        let unknown = missing_names.first().map(|name| format!("unknown body name `{name}`")).unwrap_or_else(|| "unknown body name".into());
        return Err(bad(cmd, failed.unwrap_or(unknown)));
    }
    if let Some((region, inside)) = region {
        let bounds_list: Vec<solidcraft_kernel::Result<solidcraft_geom::Aabb3>> = if selected.len() > 1 {
            solidcraft_kernel::map_on_threads(&selected, 16, |b| b.body.exact_bounds())
                .into_iter()
                .map(|r| r.unwrap_or_else(|| Err(solidcraft_kernel::KernelError::Internal("bounding this body failed".into()))))
                .collect()
        } else {
            selected.iter().map(|b| b.body.exact_bounds()).collect()
        };
        let mut matches = Vec::new();
        for (body, bounds) in selected.into_iter().zip(bounds_list) {
            let bounds = bounds.map_err(|e| bad(cmd, format!("could not bound `{}`: {e}", body.name)))?;
            let matches_region = if inside { region.contains(bounds.min) && region.contains(bounds.max) } else { region.meets(&bounds) };
            if !bounds.is_empty() && matches_region {
                matches.push(body);
            }
        }
        selected = matches;
    }
    if count_only {
        return typed_reply(
            cmd,
            MeasureResult {
                measured: Measured::Count(BodyCount { body_count: selected.len(), warnings: walk_warnings }),
                param_warnings: Vec::new(),
            },
        );
    }
    let total_bodies = selected.len();
    let paged = limit.is_some() || offset.is_some();
    let req_offset = offset.unwrap_or(0);
    let start = req_offset.min(total_bodies);
    let end = match limit {
        Some(n) => start.saturating_add(n).min(total_bodies),
        None => total_bodies,
    };
    let page = &selected[start..end];
    let page_offset = paged.then_some(req_offset);
    let truncated = paged.then_some(end < total_bodies);
    if names_only {
        let bodies: Vec<_> = page.iter().map(|b| BodyName { name: b.name.clone(), definition: b.definition_name().to_string() }).collect();
        let measured = Measured::Names(BodyNames { body_count: total_bodies, bodies, offset: page_offset, truncated, warnings: walk_warnings });
        return typed_reply(cmd, MeasureResult { measured, param_warnings: Vec::new() });
    }
    // Each body is measured on its own: on all cores, in body order.
    let measurements: Vec<BodyMeasurement> = solidcraft_kernel::map_on_threads(page, 16, |b| measure_sheet(b, Some(&definitions)))
        .into_iter()
        .zip(page)
        .map(|(m, b)| m.unwrap_or_else(|| measure_failed(b.name.clone(), "measuring this body failed".into())))
        .collect();
    // Mass from each body's material.
    let mut bodies: Vec<MeasuredBody> = Vec::with_capacity(measurements.len());
    for (measurement, body) in measurements.into_iter().zip(page.iter().copied()) {
        let source = body.definition_name();
        // Every body's material, measured or not: naming it takes no measuring.
        let mut b = MeasuredBody { measurement, material: s.doc.body_material(source), density_g_cm3: None, mass_g: None, sheet_metal: None };
        if let Some(v) = b.measurement.volume() {
            let rho = s.doc.density(source);
            b.density_g_cm3 = Some(rho);
            // A body left out of the mass (`body.mass`) keeps its material and weighs nothing.
            // A body given a mass weighs that.
            b.mass_g = Some(if s.doc.adds_mass(source) { s.doc.body_mass(source).map_or(v * rho / 1000.0, |kg| kg * 1000.0) } else { 0.0 });
        }
        // A sheet made from surfaces (#6748) is sheet metal: its perforation fields' holes are
        // taken off its volume, area and centre where each body is measured (`measure_body`);
        // its counts are its stored B-rep's, which has no such holes (see `BodyFigures::faces`).
        if definitions.surface_sheets.iter().any(|sk| sk.body == source) {
            b.sheet_metal = Some(true);
        }
        bodies.push(b);
    }
    fn figures(b: &MeasuredBody) -> Option<&BodyFigures> {
        match &b.measurement.outcome {
            BodyOutcome::Measured(f) => Some(f),
            BodyOutcome::Failed(_) => None,
        }
    }
    let counted = |n: Option<i64>| n.and_then(|n| u64::try_from(n).ok());
    let faces = |b: &MeasuredBody| match &b.measurement.outcome {
        BodyOutcome::Measured(f) => (counted(Some(f.faces)), counted(Some(f.edges)), counted(Some(f.vertices))),
        BodyOutcome::Failed(x) => (counted(x.faces), counted(x.edges), counted(x.vertices)),
    };
    let mut total_bbox: Option<BoundingBox> = None;
    for b in &bodies {
        if let Some(f) = figures(b)
            && f.bbox.min.iter().all(|v| v.is_finite())
            && f.bbox.max.iter().all(|v| v.is_finite())
        {
            match &mut total_bbox {
                Some(acc) => {
                    for i in 0..3 {
                        acc.min[i] = acc.min[i].min(f.bbox.min[i]);
                        acc.max[i] = acc.max[i].max(f.bbox.max[i]);
                    }
                }
                None => total_bbox = Some(f.bbox.clone()),
            }
        }
    }
    let total_volume = bodies.iter().filter_map(|b| b.measurement.volume()).sum::<f64>() + 0.0;
    let is_summary = bool_(p, "summary").unwrap_or(false);
    // A body with no figures is in none of the totals above, and is not an open body either:
    // say which it is and why, rather than leave it out unseen.
    let (unmeasured_bodies, unmeasured_warnings) = unmeasured_report(&bodies, is_summary);
    let warnings: Vec<String> = walk_warnings.into_iter().chain(unmeasured_warnings).collect();
    if is_summary {
        let summary_bodies = bodies
            .into_iter()
            .map(|b| {
                let outcome = match b.measurement.outcome {
                    BodyOutcome::Measured(f) => {
                        SummaryBodyOutcome::Measured(SummaryBodyFigures { closed: f.closed, volume_mm3: f.volume_mm3, bbox: f.bbox, faces: f.faces })
                    }
                    BodyOutcome::Failed(x) => SummaryBodyOutcome::Failed(SummaryBodyFailure { error: x.error }),
                };
                SummaryBody { name: b.measurement.name, outcome }
            })
            .collect();
        return typed_reply(
            cmd,
            MeasureResult {
                measured: Measured::Summary(MeasuredSummary {
                    body_count: total_bodies,
                    bodies: summary_bodies,
                    offset: page_offset,
                    truncated,
                    total: SummaryTotal { volume_mm3: total_volume, bbox: total_bbox },
                    warnings,
                }),
                param_warnings: Vec::new(),
            },
        );
    }
    let total = MeasureTotal {
        open_bodies_skipped: bodies.iter().filter(|b| figures(b).is_some_and(|f| !f.closed)).count(),
        volume_mm3: total_volume,
        area_mm2: bodies.iter().filter_map(|b| figures(b)).map(|f| f.area_mm2).filter(|a| a.is_finite()).sum::<f64>() + 0.0,
        mass_g: bodies.iter().filter_map(|b| b.mass_g).filter(|m| m.is_finite()).sum::<f64>() + 0.0,
        faces: bodies.iter().filter_map(|b| faces(b).0).sum(),
        edges: bodies.iter().filter_map(|b| faces(b).1).sum(),
        vertices: bodies.iter().filter_map(|b| faces(b).2).sum(),
        bbox: total_bbox,
    };
    typed_reply(
        cmd,
        MeasureResult {
            measured: Measured::Bodies(MeasuredBodies {
                body_count: total_bodies,
                bodies,
                offset: page_offset,
                truncated,
                total,
                unmeasured_bodies,
                warnings,
            }),
            param_warnings: Vec::new(),
        },
    )
}

/// What `inspect.measure` says of a design whose placement walk stops before every placement
/// (#34440): the bodies it never placed are in no count or total.
fn placements_left_out() -> String {
    format!(
        "the assembly is deeper than {} levels or has more than {} placements: the bodies of the placements past that are left out of body_count and the totals",
        solidcraft_doc::MAX_PLACEMENT_DEPTH,
        solidcraft_doc::MAX_PLACEMENTS
    )
}

/// The bodies of a measure reply that have no figures at all, each with why, and the warning that
/// says they are left out of the totals. Both empty when every body measured, so such a reply is
/// unchanged.
fn unmeasured_report(bodies: &[MeasuredBody], is_summary: bool) -> (Vec<crate::schema::inspect::UnmeasuredBody>, Vec<String>) {
    let unmeasured: Vec<crate::schema::inspect::UnmeasuredBody> = bodies
        .iter()
        .filter_map(|b| match &b.measurement.outcome {
            BodyOutcome::Failed(x) => Some(crate::schema::inspect::UnmeasuredBody {
                body: b.measurement.name.clone(),
                reason: if x.error.trim().is_empty() { "no reason given".to_string() } else { x.error.clone() },
            }),
            BodyOutcome::Measured(_) => None,
        })
        .collect();
    if unmeasured.is_empty() {
        return (unmeasured, Vec::new());
    }
    let names: Vec<&str> = unmeasured.iter().map(|u| u.body.as_str()).collect();
    let suffix = if is_summary { "" } else { " (see unmeasured_bodies for why)" };
    let warning =
        format!("{} of {} bodies could not be measured and are left out of the totals: {}{suffix}", unmeasured.len(), bodies.len(), names.join(", "));
    (unmeasured, vec![warning])
}

/// A 2D position as the replies give it.
fn at2(p: cad_values::Vec2) -> [f64; 2] {
    [p.x, p.y]
}

/// Sketch `id`, placed where the placed model `world` has it (its component's placement).
fn sketch_json(s: &Session, world: &solidcraft_doc::ModelState, id: u64) -> Option<SketchInspected> {
    let state = s.model.state();
    let ss = state.sketch(id)?;
    let plane = world.sketch(id).map(|w| w.plane).unwrap_or(ss.plane);
    let sk = &ss.sketch;
    let curves: Vec<SketchCurve> = sk
        .curves
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let det = ss.report.curve_determined.get(i).copied().unwrap_or(false);
            let pid = |k: usize| sk.points.get(k).map(|p| p.id.clone()).unwrap_or_default();
            let at = |k: usize| sk.point(k).map(at2);
            let shape = match c.kind {
                CurveKind::Line { a, b } => CurveShape::Line { start: pid(a), end: pid(b), start_at: at(a), end_at: at(b) },
                CurveKind::Circle { c: cc, r } => CurveShape::Circle { center: pid(cc), center_at: at(cc), radius: r },
                CurveKind::Arc { c: cc, a, b } => CurveShape::Arc {
                    center: pid(cc),
                    start: pid(a),
                    end: pid(b),
                    center_at: at(cc),
                    start_at: at(a),
                    end_at: at(b),
                    radius: sk.radius(i),
                },
                CurveKind::Ellipse { c: cc, m, r } => {
                    CurveShape::Ellipse { center: pid(cc), major: pid(m), center_at: at(cc), major_at: at(m), minor_radius: r }
                }
                CurveKind::Spline { ref pts, control, degree, periodic, ref nurbs, ref handles } => CurveShape::Spline {
                    points: pts.iter().map(|q| pid(*q)).collect(),
                    points_at: pts.iter().map(|q| at(*q)).collect(),
                    control,
                    degree,
                    periodic,
                    tangent_handles: handles
                        .iter()
                        .map(|&point| SplineTangentHandle {
                            point: pid(point),
                            at: at(point),
                            curve: sk
                                .curves
                                .iter()
                                .find(|candidate| {
                                    candidate.spline_handle_of.as_deref() == Some(c.id.as_str())
                                        && matches!(candidate.kind, CurveKind::Line { a, b } if a == point || b == point)
                                })
                                .map(|candidate| candidate.id.clone()),
                        })
                        .collect(),
                    // A control spline with its own knots (a projected free-form edge) says them.
                    knots: nurbs.as_ref().map(|n| n.knots.clone()),
                    weights: nurbs.as_ref().filter(|n| !n.weights.is_empty()).map(|n| n.weights.clone()),
                },
                CurveKind::Conic { a, b, apex, rho } => {
                    CurveShape::Conic { start: pid(a), end: pid(b), apex: pid(apex), start_at: at(a), end_at: at(b), apex_at: at(apex), rho }
                }
            };
            SketchCurve {
                id: c.id.clone(),
                shape,
                construction: c.construction,
                fixed: sk.curve_locked(i),
                fully_constrained: det,
                link: c.link.clone(),
            }
        })
        .collect();
    // Fixed in the sketch, not what a group open for editing its contents holds still.
    let locked = sk.fixed_points();
    let points: Vec<SketchPoint> = sk
        .points
        .iter()
        .enumerate()
        .map(|(i, p)| SketchPoint {
            id: p.id.clone(),
            at: at2(p.pos),
            world: plane.to_world(p.pos).into(),
            fixed: locked.get(i).copied().unwrap_or(false),
            link: p.link.clone(),
            fixed_by: p.exprs.as_deref().map(|e| PointFixedBy { x: e.x.clone(), y: e.y.clone() }),
            fully_constrained: ss.report.point_determined.get(i).copied().unwrap_or(false),
        })
        .collect();
    let constraints: Vec<SketchConstraint> = sk
        .constraints
        .iter()
        .map(|c| {
            let mut kind = match serde_json::to_value(&c.kind) {
                Ok(Value::Object(kind)) => kind,
                _ => Default::default(),
            };
            // The constraint's own keys win over any of the kind's.
            for key in ["id", "name", "param", "expression"] {
                kind.remove(key);
            }
            SketchConstraint {
                id: c.id.clone(),
                name: c.kind.name().to_string(),
                param: c.param.clone(),
                expression: c.param.as_ref().map(|p| s.doc.param(p).map(|x| x.expr.clone())),
                kind,
            }
        })
        .collect();
    let piece_reply = |piece: solidcraft_sketch::ProfilePiece| ProfilePiece {
        curve: piece.curve,
        start: at2(piece.start),
        end: at2(piece.end),
        params: piece.params,
    };
    let profiles: Vec<SketchProfile> = ss
        .profiles
        .iter()
        .enumerate()
        // A loop records one entry per piece it walks, and a conic or spline is walked as many
        // short pieces: each loop names a curve once, in loop order.
        .map(|(i, p)| SketchProfile {
            index: i,
            area_mm2: p.area,
            centroid_sketch: at2(p.centroid),
            curves: solidcraft_sketch::distinct_curves(&p.outer_curves),
            holes: p.hole_curves.iter().map(|h| solidcraft_sketch::distinct_curves(h)).collect(),
            outer_pieces: p.outer_pieces(sk).unwrap_or_default().into_iter().map(piece_reply).collect(),
            hole_pieces: p.hole_pieces(sk).unwrap_or_default().into_iter().map(|h| h.into_iter().map(piece_reply).collect()).collect(),
        })
        .collect();
    // Planar loops the 3D sketch curves close in planes of their own (#741): the plane is given
    // as an origin and a unit normal, and the centroid is in the same frame as the sketch plane.
    // Then the closed loops that lie in no plane (#34059), which only a Patch fills: no plane,
    // area or centroid, `planar: false`.
    let profiles_3d: Vec<Value> = ss
        .closed_3d_loops()
        .iter()
        .enumerate()
        .map(|(i, l)| match l {
            solidcraft_sketch::ClosedLoop3D::Planar(p) => json!({
                "index": i,
                "area_mm2": p.area,
                "plane": { "origin": p.plane.origin, "normal": p.plane.normal() },
                "centroid": p.centroid,
                "curves": p.outer_curves,
                "holes": p.hole_curves,
            }),
            solidcraft_sketch::ClosedLoop3D::Spatial(l) => json!({ "index": i, "planar": false, "curves": l.curves, "holes": [] }),
        })
        .collect();
    let wires = sk
        .wires
        .iter()
        .map(|w| SketchWire {
            id: w.id.clone(),
            points: w.pts.len(),
            start: w.pts.first().map(|&p| p.into()),
            end: w.pts.last().map(|&p| p.into()),
            ink_diameter: w.ink_diameter,
            ink_color: w.ink_color,
            link: w.link.clone(),
            arc: w.arc.map(|a| WireArcInfo {
                center: a.center.into(),
                radius: a.radius,
                start: a.start.into(),
                end: a.end.into(),
                sweep_deg: solidcraft_sketch::arc_sweep(&a).to_degrees(),
            }),
            control: w.control.map(|c| WireControlInfo { degree: c.degree, points: w.fit.iter().map(|&p| p.into()).collect() }),
        })
        .collect();
    Some(SketchInspected {
        id,
        name: ss.name.clone(),
        plane: ss.plane.into(),
        world_plane: plane.into(),
        status: ss.report.status.into(),
        dof: ss.report.shown_dof(),
        fully_constrained: ss.report.shown_dof() == 0,
        planar_dof: ss.report.dof,
        failing: ss.report.failing.clone(),
        // The 3D constraints' solve (#10608): its freedoms are in `dof`, its failures here.
        wires_solve: serde_json::to_value(&ss.report.wires).unwrap_or_default(),
        // As the planar constraints are listed: a dimension's parameter expression, and an angle in
        // degrees beside the stored radians.
        wire_constraints: Value::Array(
            sk.wire_constraints
                .iter()
                .map(|c| {
                    let mut v = serde_json::to_value(c).unwrap_or_default();
                    if let Some(o) = v.as_object_mut() {
                        if let Some(p) = &c.param {
                            o.insert("expression".into(), json!(s.doc.param(p).map(|x| x.expr.clone())));
                        }
                        if let (true, Some(value)) = (c.kind.is_angle(), c.kind.value()) {
                            o.insert("degrees".into(), json!(value.to_degrees()));
                        }
                    }
                    v
                })
                .collect(),
        ),
        curves,
        points,
        constraints,
        profiles,
        profiles_3d,
        links: serde_json::to_value(&sk.links).unwrap_or_default(),
        wires,
        visible: crate::view::sketch_shown(s, id),
        param_warnings: Vec::new(),
    })
}

fn sketch_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = super::sketch_store::target(s, p, "sketch.inspect")?;
    let inspected = sketch_json(s, &*s.world_state()?, id)
        .ok_or_else(|| EngineError::Other("that sketch is not evaluated (rolled back or not a sketch)".into()))?;
    typed_reply("sketch.inspect", inspected)
}

/// The design as `document.revision` last saw it, which its revision names.
#[derive(Clone)]
pub(crate) struct Followed {
    /// Held weakly: a design something holds weakly is never changed in place (`Arc::make_mut`
    /// moves it), and its address can't go to another design meanwhile.
    doc: Weak<solidcraft_doc::Document>,
    /// The same design at another address, which the revision names too: the copy a command works
    /// on after only its id counter was raised (#35773). The design at `doc` keeps the revision
    /// whether the command keeps the copy or puts it back.
    alias: Weak<solidcraft_doc::Document>,
    visibility: crate::Visibility,
    pending_moves: BTreeMap<u64, solidcraft_doc::Mat>,
    revision: u64,
}

impl Session {
    /// The revision of what the design holds now (`document.revision`), a new one when it changed
    /// since last asked. Changes between two asks that end where they began (an edit undone) need
    /// no new one: the design is the one that revision named.
    pub fn design_revision(&mut self) -> u64 {
        let seen = |f: &Followed| {
            let at = Arc::as_ptr(&self.doc);
            (std::ptr::eq(f.doc.as_ptr(), at) || std::ptr::eq(f.alias.as_ptr(), at))
                && f.visibility == self.visibility
                && f.pending_moves == self.pending_moves
        };
        match self.followed.as_ref().filter(|f| seen(f)) {
            Some(f) => f.revision,
            None => {
                let revision = solidcraft_doc::ids::next_design_revision();
                let (doc, visibility, pending_moves) = (Arc::downgrade(&self.doc), self.visibility.clone(), self.pending_moves.clone());
                self.followed = Some(Followed { doc, alias: Weak::new(), visibility, pending_moves, revision });
                revision
            }
        }
    }

    /// Give the document held now, the same design as the one at `from` at another address, the
    /// revision `from` has. Nothing to share when the revision last given names another document.
    pub(crate) fn share_design_revision(&mut self, from: *const solidcraft_doc::Document) {
        if let Some(followed) = self.followed.as_mut().filter(|f| std::ptr::eq(f.doc.as_ptr(), from)) {
            followed.alias = Arc::downgrade(&self.doc);
        }
    }
}

/// `document.revision`: the design's id and [`Session::design_revision`].
fn revision(s: &mut Session, _p: &Value) -> Result<Value> {
    let revision = s.design_revision();
    reply("document.revision", RevisionResult { document_id: s.document_id.clone(), revision, param_warnings: Vec::new() })
}

/// What imports and partial repairs found wrong with the bodies and components they made
/// (`solidcraft_doc::import_defects`): each body's notes, then each component's parts that were
/// not imported.
fn geometry_defects(s: &Session) -> Vec<GeometryDefect> {
    use solidcraft_doc::import_defects;
    let kind = |k: solidcraft_doc::kernel::IssueKind| serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let st = s.model.state();
    let mut out: Vec<GeometryDefect> = st
        .bodies
        .iter()
        .flat_map(|b| {
            import_defects::body_issues(&s.model, b).into_iter().map(|i| GeometryDefect {
                body: Some(b.name.clone()),
                component: None,
                kind: kind(i.kind),
                detail: i.detail.clone(),
            })
        })
        .collect();
    for (component, issues) in import_defects::component_import_issues(&s.doc, &s.model) {
        out.extend(issues.into_iter().map(|i| GeometryDefect {
            body: None,
            component: Some(component),
            kind: kind(i.kind),
            detail: i.detail.clone(),
        }));
    }
    out
}

impl Session {
    /// What `doc.info` says of this session's own design (a scratch copy names its source's file).
    #[doc(hidden)]
    pub fn doc_info(&self) -> DocInfoResult {
        DocInfoResult {
            path: self.path.clone().or_else(|| self.source_path.clone()),
            read_only: self.read_only,
            unsaved: self.is_dirty(),
            disk: self.disk.map(|d| DiskStamp { len: d.len, modified_ns: d.modified_ns.map(|ns| ns.to_string()) }),
            document_id: self.document_id.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            param_warnings: Vec::new(),
        }
    }
}

/// `doc.info`: in a plugin run, the design the run started on as it was before the run
/// (`AppState::caller_design`); a design the run opened itself, or any other session, answers for itself.
fn design_file_info(s: &mut Session, _p: &Value) -> Result<Value> {
    let info = s.plugin_state.caller_design.clone().filter(|c| c.document_id == s.document_id).unwrap_or_else(|| {
        // Read-only only because of its file: say what the file says now (#42728).
        s.recheck_read_only();
        s.doc_info()
    });
    reply("doc.info", info)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let timeline_detail = TimelineDetail::read(p.get("timeline")).map_err(|e| bad("document.inspect", e))?;
    let bodies_detail = BodiesDetail::read(p.get("bodies")).map_err(|e| bad("document.inspect", e))?;
    let limit = read_limit(p.get("limit")).map_err(|e| bad("document.inspect", e))?;
    let offset = read_offset(p.get("offset")).map_err(|e| bad("document.inspect", e))?;
    let paged = limit.is_some() || offset.is_some();
    let req_offset = offset.unwrap_or(0);
    let history = bool_(p, "history").unwrap_or(false);
    let st = s.model.state();
    let (vals, perr) = s.doc.param_values();
    // A parameter's own unit is that of the first parameter of its name, as
    // `param_display_value` finds it, looked up without a search of the list per row.
    let mut units: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for p in &s.doc.params {
        units.entry(p.name.as_str()).or_insert(p.unit.as_str());
    }
    let params: Vec<DocumentParam> = s
        .doc
        .params
        .iter()
        .map(|p| DocumentParam {
            name: p.name.clone(),
            expression: p.expr.clone(),
            unit: p.unit.clone(),
            value: vals.get(&p.name).map(|v| expr::round_reported(expr::reported_value(*v))),
            display_value: vals.get(&p.name).map(|v| {
                let unit = units.get(p.name.as_str()).copied().unwrap_or(p.unit.as_str());
                expr::round_reported(expr::value_in_unit(*v, unit))
            }),
            model: p.model,
            comment: p.comment.clone(),
            error: perr.get(&p.name).cloned(),
        })
        .collect();
    let marker = s.doc.marker.unwrap_or(s.doc.features.len());
    let (timeline, timeline_total, timeline_truncated) = if timeline_detail == TimelineDetail::Left {
        (None, None, None)
    } else {
        let total = s.doc.features.len();
        let start = req_offset.min(total);
        let end = match limit {
            Some(n) => start.saturating_add(n).min(total),
            None => total,
        };
        let rows: Vec<TimelineRow> = s
            .doc
            .features
            .iter()
            .enumerate()
            .skip(start)
            .take(end - start)
            .map(|(i, f)| {
                let r = s.model.result(f.id);
                let (error, warning) = (r.and_then(|r| r.error.clone()), r.and_then(|r| r.warning.clone()));
                let error_code = r.and_then(|r| r.error_code.as_ref()).map(Into::into);
                let note = r.and_then(|r| r.info_note(&s.doc));
                let notice = super::features::kept_separate_notice(s, f.id);
                if timeline_detail == TimelineDetail::Summary {
                    return TimelineRow::Summary(TimelineSummary {
                        id: f.id,
                        name: f.name.clone(),
                        kind: f.kind.type_name().to_string(),
                        error,
                        error_code,
                        warning,
                        note,
                        notice,
                        suppressed: f.suppressed.then_some(true),
                        rolled_back: (i >= marker).then_some(true),
                    });
                }
                TimelineRow::Full(TimelineEntry {
                    id: f.id,
                    name: f.name.clone(),
                    kind: f.kind.type_name().to_string(),
                    suppressed: f.suppressed,
                    rolled_back: i >= marker,
                    error,
                    error_code,
                    warning,
                    note,
                    notice,
                    ms: r.and_then(solidcraft_doc::FeatureResult::time_ms),
                })
            })
            .collect();
        (Some(rows), paged.then_some(total), paged.then_some(end < total))
    };
    let timeline_folders = timeline.as_ref().map(|_| {
        s.doc
            .timeline_groups
            .iter()
            .map(|folder| TimelineFolder {
                id: folder.id,
                name: folder.name.clone(),
                parent: folder.parent,
                features: folder.features.clone(),
                joints: folder.joints.clone(),
            })
            .collect()
    });
    let with_counts = bool_(p, "sketch_counts").unwrap_or(false);
    let (bodies, bodies_total, bodies_truncated) = if bodies_detail == BodiesDetail::Left {
        (None, None, None)
    } else {
        // Body names and measurements describe every placement in the world, as inspect.measure
        // does. Sketches and timeline entries below still describe their definitions once.
        let world = s.world_state()?;
        let total = world.bodies.len();
        let start = req_offset.min(total);
        let end = match limit {
            Some(n) => start.saturating_add(n).min(total),
            None => total,
        };
        let page = &world.bodies[start..end];
        // Sheet perforations belong to the definition and are placed by measure_sheet.
        let definitions = s.model.state();
        // Only bodies given in full are measured; names alone never need their geometry measured.
        let with_measure = bool_(p, "measure").unwrap_or(false) && bodies_detail == BodiesDetail::Full;
        let mut measured =
            if with_measure { solidcraft_kernel::map_on_threads(page.as_slice(), 16, |b| measure_sheet(b, Some(&definitions))) } else { Vec::new() }
                .into_iter();
        let list = match bodies_detail {
            BodiesDetail::Full => {
                let bodies: Vec<DocumentBody> = page
                    .iter()
                    .map(|b| {
                        let detail = match measured.next() {
                            Some(m) => DocumentBodyDetail::Measured(Box::new(
                                m.unwrap_or_else(|| measure_failed(b.name.clone(), "measuring this body failed".into())),
                            )),
                            None => DocumentBodyDetail::Listed { name: b.name.clone(), feature: b.feature },
                        };
                        // A rolled-back removal and visibility both use the placed body's world name.
                        DocumentBody { detail, visible: s.body_visible(&b.name), removed_later: s.body_removed_later(&b.name).then_some(true) }
                    })
                    .collect();
                Some(DocumentBodies::Full(bodies))
            }
            BodiesDetail::Names => Some(DocumentBodies::Names(page.iter().map(|b| b.name.clone()).collect())),
            BodiesDetail::Left => None,
        };
        (list, paged.then_some(total), paged.then_some(end < total))
    };
    let any_list = timeline.is_some() || bodies.is_some();
    let page_offset = (paged && any_list).then_some(req_offset);
    let truncated = (paged && any_list).then_some(timeline_truncated == Some(true) || bodies_truncated == Some(true));
    let sketches: Vec<DocumentSketch> = st
        .sketches
        .iter()
        .map(|ss| {
            let mut v = DocumentSketch {
                id: ss.feature,
                name: ss.name.clone(),
                dof: ss.report.shown_dof(),
                status: ss.report.status.into(),
                wires_ok: ss.report.wires_ok(),
                curves: ss.sketch.curves.len(),
                profiles: ss.profiles.len(),
                visible: crate::view::sketch_shown(s, ss.feature),
                plane: None,
                points: None,
                constraints: None,
            };
            // A summary that stands in for the sketch's contents (the compact MCP inspect_design).
            if with_counts {
                v.plane = Some(serde_json::to_value(ss.plane).unwrap_or_default());
                v.points = Some(ss.sketch.points.len());
                v.constraints = Some(ss.sketch.constraints.len());
            }
            v
        })
        .collect();
    typed_reply(
        "document.inspect",
        DocumentInspectResult {
            name: s.doc.name.clone(),
            units: s.doc.units.clone(),
            metadata: s.doc.metadata.0.clone(),
            path: s.path.clone(),
            dirty: s.is_dirty(),
            revision: s.revision,
            active_sketch: s.active_sketch,
            marker,
            params,
            timeline,
            timeline_total,
            timeline_truncated,
            timeline_folders,
            bodies,
            bodies_total,
            bodies_truncated,
            offset: page_offset,
            truncated,
            sketches,
            defects: geometry_defects(s),
            selection: serde_json::to_value(&s.selection).unwrap_or_default(),
            undo: s.undo.len(),
            redo: s.redo.len(),
            undo_history: if history { history_steps(&s.undo, s.history_part()) } else { Vec::new() },
            redo_history: if history { history_steps(&s.redo, s.history_part()) } else { Vec::new() },
            hidden_origin: s.visibility.hidden_origin.clone(),
            param_warnings: Vec::new(),
        },
    )
}

/// The labels of the `steps` that `edit.undo` or `edit.redo` takes in `part` (the open drawing,
/// else the model), the next one first: those it would reach, as it reaches them.
fn history_steps(steps: &[crate::Snapshot], part: Option<u64>) -> Vec<HistoryStep> {
    steps.iter().rev().filter(|step| step.part == part).map(|step| HistoryStep { label: step.label.clone(), steps: step.steps }).collect()
}

fn body_of<'a>(st: &'a solidcraft_doc::ModelState, p: &Value, cmd: &str) -> Result<&'a solidcraft_doc::ModelBody> {
    let n = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?;
    st.body(n).ok_or_else(|| bad(cmd, format!("no body `{n}`")))
}

/// The model `model.edges` and `model.faces` list a body of: the one at the history marker, or
/// with `at` the one the history holds right after that feature. A body missing there is refused
/// with the feature's name.
fn listed_body<'a>(s: &Session, st: &'a mut Option<Arc<solidcraft_doc::ModelState>>, p: &Value, cmd: &str) -> Result<&'a solidcraft_doc::ModelBody> {
    let at = match p.get("at") {
        None | Some(Value::Null) => None,
        Some(v @ (Value::Number(_) | Value::String(_))) => Some(v),
        Some(_) => return Err(bad(cmd, "`at` must be a feature id or name")),
    };
    let Some(at) = at else {
        return body_of(st.insert(s.world_state()?), p, cmd);
    };
    let id = super::edit::feature_id(s, Some(at), cmd)?;
    let index = s.doc.feature_index(id).ok_or_else(|| bad(cmd, format!("no feature `{at}`")))?;
    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    if s.doc.marker.is_some_and(|m| index >= m) {
        return Err(bad(cmd, format!("{name} is past the history marker, so the history holds no model after it; roll the history forward past it")));
    }
    // A feature that was not built (suppressed) leaves the model of the last one before it.
    let held = s.doc.features.get(..=index).unwrap_or_default().iter().rev().find_map(|f| s.model.result(f.id).filter(|r| !r.skipped));
    let held = held.map(|r| r.state.clone()).unwrap_or_default();
    let placed =
        if s.doc.occurrences.is_empty() { held } else { Arc::new(solidcraft_doc::world_state(&s.doc, &held).map_err(|e| bad(cmd, e.to_string()))?) };
    let n = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?;
    st.insert(placed).body(n).ok_or_else(|| bad(cmd, format!("no body `{n}` after {name}")))
}

fn model_edges(s: &mut Session, p: &Value) -> Result<Value> {
    let mut st = None;
    let b = listed_body(s, &mut st, p, "model.edges")?;
    let edges = edge_rows(b)?;
    reply("model.edges", ModelEdges { body: b.name.clone(), edges, param_warnings: Vec::new() })
}

/// Every edge of `b` as `model.edges` lists it; `model.select` reads the same rows.
pub(super) fn edge_rows(b: &solidcraft_doc::ModelBody) -> Result<Vec<ModelEdge>> {
    let tol = (b.body.size() * 2e-3).max(1e-3);
    let names = solidcraft_doc::naming::edge_names(b);
    // Measured once per geometry: an agent asks for the same body's edges again and again.
    Ok(b.edge_measures(tol)?
        .iter()
        .map(|e| ModelEdge {
            index: e.index,
            name: names.get(e.index).cloned(),
            mid: e.mid.into(),
            length: e.length,
            start: e.start.map(Into::into),
            end: e.end.map(Into::into),
        })
        .collect())
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// Read the existing exact classifier; face choice and normal evaluation also stay in the kernel.
fn classify_points(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::schema::FaceRef;
    use solidcraft_kernel::points::{ClassifiedPoint as KernelPoint, PointNormalFace};

    let cmd = "inspect.classify_points";
    let args: ClassifyPointsParams = crate::schema::read(cmd, p)?;
    if args.body.is_empty() || args.body.len() > 512 {
        return Err(bad(cmd, "`body` must be a name of 1 to 512 bytes"));
    }
    let st = s.world_state()?;
    let b = st.body(&args.body).ok_or_else(|| bad(cmd, format!("no body `{}`", args.body)))?;
    if b.body.is_mesh() {
        return Err(bad(cmd, "point classification requires an exact body; mesh bodies are not supported"));
    }
    let points: Vec<Vec3> = args.points.iter().map(|p| p.0).collect();
    let refusal = |e| match e {
        solidcraft_kernel::KernelError::Invalid(message) => bad(cmd, message),
        e => e.into(),
    };
    if args.classes_only {
        if args.face.is_some() {
            return Err(bad(cmd, "`face` picks the face of the normal, and `classes_only` gives none: leave one of them out"));
        }
        let found = b.body.locate_points(&points).map_err(refusal)?;
        let results = found.into_iter().map(|location| PointClassRow { class: location.into() }).collect();
        return reply(cmd, PointClassesResult { body: b.name.clone(), classes_only: true, results, param_warnings: Vec::new() });
    }
    let names = solidcraft_doc::naming::face_names(b);
    let selected = match args.face {
        Some(FaceRef::Name(name)) => {
            let index = names.iter().position(|n| *n == name).ok_or_else(|| bad(cmd, format!("no face `{name}` on `{}`", b.name)))?;
            Some(PointNormalFace::Index(index))
        }
        Some(FaceRef::Point(point)) => Some(PointNormalFace::Point(point.into())),
        None => None,
    };
    let classes = b.body.classify_points_with_normals(&points, selected).map_err(refusal)?;
    let results = classes
        .into_iter()
        .map(|class| match class {
            KernelPoint::Inside => Ok(ClassifiedPoint::Inside),
            KernelPoint::Outside => Ok(ClassifiedPoint::Outside),
            KernelPoint::On { face: index, normal } => {
                let face = names.get(index).filter(|n| !n.is_empty()).cloned().ok_or_else(|| bad(cmd, "the boundary face has no persistent name"))?;
                // `+ 0.0` turns a negative zero (the exact surface normal of a flat face) into a plain zero.
                Ok(ClassifiedPoint::On { face, normal: normal.value.map(|c| c + 0.0) })
            }
        })
        .collect::<Result<Vec<_>>>()?;
    reply(cmd, ClassifyPointsResult { body: b.name.clone(), results, param_warnings: Vec::new() })
}

fn distance_to_body(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_kernel::{Members, PointClass, point_closest};

    let cmd = "inspect.distance_to_body";
    let args: DistanceToBodyParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if args.body.is_empty() || args.body.len() > 512 {
        return Err(bad(cmd, "`body` must be a name of 1 to 512 bytes"));
    }
    let st = s.world_state()?;
    let b = st.body(&args.body).ok_or_else(|| bad(cmd, format!("no body `{}`", args.body)))?;
    let body = &b.body;
    if body.is_mesh() || !encloses_volume(body) || body.face_count() == 0 {
        return Err(bad(cmd, "signed distance requires a closed exact body with faces"));
    }
    let points: Vec<Vec3> = args.points.iter().map(|p| p.0).collect();
    let classes = body.classify_points(&points)?;
    if classes.len() != points.len() {
        return Err(EngineError::Other(format!("{cmd}: point classification gave the wrong number of answers")));
    }
    // Measure against the boundary even in material, where distance to the solid itself is zero.
    let faces: Vec<usize> = (0..body.face_count()).collect();
    let names = solidcraft_doc::naming::face_names(b);
    let mut results = Vec::with_capacity(points.len());
    for (point, class) in points.into_iter().zip(classes) {
        let hit = point_closest(point, body, Members::Faces(&faces))?
            .filter(|hit| hit.exact && hit.distance.is_finite() && hit.distance >= 0.0 && hit.to.is_finite())
            .ok_or_else(|| bad(cmd, "could not measure an exact distance to the body"))?;
        let face = body
            .face_at_point(hit.to)?
            .and_then(|index| names.get(index))
            .filter(|name| !name.is_empty())
            .cloned()
            .ok_or_else(|| bad(cmd, "could not identify a named face at the closest point"))?;
        let distance_mm = match class {
            PointClass::Inside => -hit.distance,
            PointClass::Outside => hit.distance,
            PointClass::OnBoundary => 0.0,
        };
        results.push(BodyDistance { distance_mm, closest: hit.to.into(), face });
    }
    reply(cmd, DistanceToBodyResult { body: b.name.clone(), results, param_warnings: Vec::new() })
}

/// How far from a body's faces a point is still read as one on them, at least (mm).
const VALUE_REACH: f64 = 1.0;

/// `inspect.value_at`: requested measurements at one point, from the
/// exact face nearest it.
fn value_at(s: &mut Session, p: &Value) -> Result<Value> {
    use super::surface_analysis::{edge_margin_mm, overhang_settings, thickness_at};
    use solidcraft_doc::display_quality::DisplayQuality;
    use solidcraft_feature_fabrication::overhang::read_point;
    use solidcraft_kernel::{KernelError, Members, angle_between_deg, point_closest};

    let cmd = "inspect.value_at";
    let args: ValueAtParams = crate::schema::read(cmd, p)?;
    if args.body.is_empty() || args.body.len() > 512 {
        return Err(bad(cmd, "`body` must be a name of 1 to 512 bytes"));
    }
    if args.values.is_empty() {
        return Err(bad(cmd, "`values` must name at least one of draft, curvature, thickness or overhang"));
    }
    let (method, margin) = s.thickness_settings();
    let edge_margin = edge_margin_mm(s, p, cmd, margin)?;
    let (direction, angle, tolerance) = match s.analysis {
        Some(crate::SurfaceAnalysis::Overhang { direction, angle, angle_tolerance_deg }) => {
            (Some(crate::schema::AxisDir(direction)), Some(angle), Some(angle_tolerance_deg))
        }
        _ => (None, None, None),
    };
    let settings = overhang_settings(cmd, args.direction.or(direction), args.angle.or(angle), args.angle_tolerance_deg.or(tolerance))?;
    let st = s.world_state()?;
    let b = st.body(&args.body).ok_or_else(|| bad(cmd, format!("no body `{}`", args.body)))?;
    let body = &b.body;
    if body.is_mesh() {
        return Err(bad(cmd, format!("`{}` is a mesh body: it has no exact faces to read a value from", b.name)));
    }
    let unread = || bad(cmd, format!("could not find the exact face of `{}` nearest the point", b.name));
    // A point of the display mesh lies within the mesh's chord of its face, at any display quality.
    let reach = DisplayQuality::Coarse.chord(body.size()).max(VALUE_REACH);
    let far = |distance: String| bad(cmd, format!("the point is {distance} mm from `{}`; give a point on it, at most {reach:.3} mm off", b.name));
    let Some((_, face)) = body.nearest_face(args.at.0) else {
        // The nearest face is looked for within 100 times the body's size: past it, its box tells.
        let gap = body.exact_bounds()?.distance_to(args.at.0);
        return Err(if gap > reach { far(format!("at least {gap:.0}")) } else { unread() });
    };
    let hit = point_closest(args.at.0, body, Members::Faces(&[face]))?;
    let hit = hit.filter(|hit| hit.to.is_finite() && hit.distance.is_finite()).ok_or_else(unread)?;
    if hit.distance > reach {
        return Err(far(format!("{:.3}", hit.distance)));
    }
    // Where the face has no direction (the tip of a cone) the kernel says so, and no value is made up.
    let (normal, mut note) = match body.face_normal_at(face, hit.to) {
        Ok(normal) => (Some(normal.ok_or_else(unread)?), None),
        Err(KernelError::Invalid(why)) => (None, Some(why)),
        Err(e) => return Err(e.into()),
    };
    let wants = |value| args.values.contains(&value);
    let pull = args.pull.map_or(Vec3::Z, |direction| direction.0);
    let draft_deg = normal.filter(|_| wants(SurfaceValue::Draft)).map(|n| 90.0 - angle_between_deg(n.into(), pull.into()));
    let curvature = if normal.is_some() && wants(SurfaceValue::Curvature) {
        let read = body.face_principal_curvatures_at(face, hit.to)?;
        if read.is_none() {
            note = Some("the face has no curvature at that point".into());
        }
        read
    } else {
        None
    };
    let curvature = curvature.map(|[max, min]| {
        let tightest = max.abs().max(min.abs());
        // `+ 0.0` turns a negative zero into a plain zero, here and in the normal.
        SurfaceCurvature { max_per_mm: max + 0.0, min_per_mm: min + 0.0, min_radius_mm: (tightest > 1e-12).then(|| 1.0 / tightest) }
    });
    let normal = normal.map(|n| <[f64; 3]>::from(n).map(|c| c + 0.0));
    let at = hit.to.into();
    let mut missing = |message: String| {
        if let Some(why) = &mut note {
            why.push_str(". ");
            why.push_str(&message);
        } else {
            note = Some(message);
        }
    };
    let thickness_mm = if normal.is_some() && wants(SurfaceValue::Thickness) {
        match thickness_at(b, face, hit.to, args.method.unwrap_or(method), edge_margin) {
            Ok(mm) => Some(mm),
            Err(reason) => {
                missing(format!("thickness not measured here: {reason}"));
                None
            }
        }
    } else {
        None
    };
    let reading = if let Some(n) = normal.filter(|_| wants(SurfaceValue::Overhang)) {
        if let Some(level) = s.overhang_plate_level(settings.direction) {
            Some(read_point(body, face, at, n, settings, level)?)
        } else {
            missing("overhang not measured here: no build plate level for the visible bodies".into());
            None
        }
    } else {
        None
    };
    reply(
        cmd,
        ValueAtResult {
            body: b.name.clone(),
            face,
            at,
            normal,
            draft_deg,
            curvature,
            thickness_mm,
            overhang_deg: reading.as_ref().map(|r| r.angle_deg),
            overhang: reading.as_ref().map(|r| r.overhang),
            on_build_plate: reading.map(|r| r.on_build_plate),
            exact: true,
            note,
            param_warnings: Vec::new(),
        },
    )
}

fn model_faces(s: &mut Session, p: &Value) -> Result<Value> {
    let mut st = None;
    let b = listed_body(s, &mut st, p, "model.faces")?;
    let faces = face_rows(b)?;
    reply("model.faces", ModelFaces { body: b.name.clone(), faces, param_warnings: Vec::new() })
}

/// Every face of `b` as `model.faces` lists it; `model.select` reads the same rows.
pub(super) fn face_rows(b: &solidcraft_doc::ModelBody) -> Result<Vec<ModelFace>> {
    let names = solidcraft_doc::naming::face_names(b);
    let tol = (b.body.size() * 2e-3).max(1e-3);
    let spots = solidcraft_doc::naming::face_spots(b);
    Ok(b.body
        .faces(tol)?
        .iter()
        .map(|f| {
            let spot = spots.get(f.index).copied().flatten();
            // The spot already asked the kernel for the face's analytic surface; when there
            // is no spot, ask here.
            let found = match spot {
                Some(x) => x.surface,
                None => solidcraft_kernel::face_surface(&b.body, f.index),
            };
            let SurfaceFields { surface_type, cylinder, cone, sphere, torus } =
                surface_fields(solidcraft_kernel::face_surface_kind_of_found(&b.body, f.index, found));
            ModelFace {
                index: f.index,
                name: names.get(f.index).cloned(),
                exact: solidcraft_doc::naming::face_name_exact(b, f.index),
                area: super::measure_exact::face_area(&b.body, f.index).unwrap_or(f.area),
                // A flat face's centroid is that of its exact area: the display polygon of a round
                // hole runs inside the circle and moves it. The display mesh's for a curved face,
                // a mesh body or a face the kernel cannot integrate.
                centroid: f
                    .plane_normal
                    .and_then(|_| b.body.face_centroid(f.index).ok().flatten())
                    .map(|(_, c)| c)
                    .filter(|c| c.is_finite())
                    .unwrap_or(f.centroid)
                    .into(),
                // `+ 0.0` turns a negative zero (a flat face's normal has two unused axes) into a plain zero.
                plane_normal: f.plane_normal.map(|n| <[f64; 3]>::from(n).map(|c| c + 0.0)),
                point: spot.map(|x| x.point.into()),
                cylinder,
                surface_type,
                cone,
                sphere,
                torus,
            }
        })
        .collect())
}

/// A face's surface type in `model.faces` and the data of its kind (a plane's is in
/// `plane_normal`). All come from one [`FaceSurfaceKind`], so a type and its data agree.
struct SurfaceFields {
    surface_type: SurfaceType,
    cylinder: Option<FaceCylinder>,
    cone: Option<FaceCone>,
    sphere: Option<FaceSphere>,
    torus: Option<FaceTorus>,
}

/// `model.faces`' surface type of a face of this kind, and the data it carries.
fn surface_fields(kind: FaceSurfaceKind) -> SurfaceFields {
    let only = |surface_type| SurfaceFields { surface_type, cylinder: None, cone: None, sphere: None, torus: None };
    match kind {
        FaceSurfaceKind::Analytic(FaceSurface::Plane { .. }) => only(SurfaceType::Plane),
        FaceSurfaceKind::Analytic(FaceSurface::Cylinder { origin, axis, radius }) => SurfaceFields {
            cylinder: Some(FaceCylinder { origin: origin.into(), axis: Vec3::from(axis).into(), radius }),
            ..only(SurfaceType::Cylinder)
        },
        FaceSurfaceKind::Analytic(FaceSurface::Cone { apex, axis, half_angle }) => SurfaceFields {
            cone: Some(FaceCone { apex: apex.into(), axis: Vec3::from(axis).into(), half_angle_deg: half_angle.to_degrees() }),
            ..only(SurfaceType::Cone)
        },
        FaceSurfaceKind::Analytic(FaceSurface::Sphere { center, radius }) => {
            SurfaceFields { sphere: Some(FaceSphere { center: center.into(), radius }), ..only(SurfaceType::Sphere) }
        }
        // A lemon's ring radius is negative in the kernel (#34092); the reply's is more than 0, its
        // tube then wider than its ring.
        FaceSurfaceKind::Analytic(FaceSurface::Torus { center, axis, major, minor }) => SurfaceFields {
            torus: Some(FaceTorus { center: center.into(), axis: Vec3::from(axis).into(), major: major.abs(), minor }),
            ..only(SurfaceType::Torus)
        },
        FaceSurfaceKind::Spline => only(SurfaceType::Spline),
        FaceSurfaceKind::Other => only(SurfaceType::Other),
    }
}

const SCRIPT_TYPES_CONTRACT: crate::schema::TypedContract<crate::schema::inspect::ScriptTypesParams> = crate::schema::TypedContract::new();

/// The `.d.ts` of a code-mode script's globals (`crate::script_api::declarations`).
fn script_types(_s: &mut Session, p: &Value) -> Result<Value> {
    let p: crate::schema::inspect::ScriptTypesParams = serde_json::from_value(p.clone()).map_err(|e| bad("engine.script_types", e.to_string()))?;
    let only: Vec<String> = p.commands.unwrap_or_default();
    for o in &only {
        if crate::script_api::selected(&[o.as_str()]).is_empty() {
            let o = o.trim_end_matches('.');
            return Err(bad("engine.script_types", format!("`{o}` is no command or command family a script can call{}", super::did_you_mean(o))));
        }
    }
    let only: Vec<&str> = only.iter().map(String::as_str).collect();
    let declarations = crate::script_api::declarations(&only);
    let commands = crate::script_api::selected(&only).len();
    typed_reply("engine.script_types", crate::schema::inspect::ScriptTypesResult { declarations, commands })
}

const DESCRIBE_CONTRACT: crate::schema::TypedContract<crate::schema::inspect::DescribeParams> = crate::schema::TypedContract::new();

/// A command's prose documentation and, for converted commands, its schemas.
fn describe(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p.get("command").and_then(Value::as_str).ok_or_else(|| crate::params::bad("engine.describe", "`command` must be a command id"))?;
    if let Some(mut entry) = crate::plugin::describe_entry(s, id)? {
        if let Some(fields) = entry.as_object_mut() {
            fields.insert("state".into(), json!(super::state::CommandState::default()));
        }
        return Ok(entry);
    }
    let spec = super::find_command(id).ok_or_else(|| crate::EngineError::UnknownCommand(id.to_string()))?;
    let reply = crate::schema::inspect::DescribeResult {
        id: spec.id.to_string(),
        label: spec.label.to_string(),
        state: super::state::command_state(s, &super::state::StateOverlay::default(), spec.id),
        params: spec.params.to_string(),
        input: spec.contract.map(|c| c.input_schema().to_value()),
        output: spec.output.map(|f| crate::schema::published_output_schema(spec.id, f)),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn commands(s: &mut Session, _p: &Value) -> Result<Value> {
    let mut list: Vec<CommandEntry> = crate::command_specs().iter().map(|c| c.info(s).into()).collect();
    for (package_id, path) in &s.plugin_state.packages {
        if let Ok(package) = crate::plugin::read_package(path)
            && let Some(runtime) = package.manifest.runtime
        {
            for entry in runtime.entries {
                list.push(CommandEntry {
                    id: format!("{package_id}.{}", entry.name),
                    label: entry.name,
                    tab: String::new(),
                    panel: String::new(),
                    ribbon: Vec::new(),
                    icon: "play".into(),
                    shortcut: None,
                    params: "approval, params: declared entry inputs (engine.describe)".into(),
                    enabled: !s.disabled_plugins.contains(package_id),
                    state: Default::default(),
                    disabled_reason: s.disabled_plugins.contains(package_id).then(|| "plugin is disabled".into()),
                    planned: None,
                });
            }
        }
    }
    typed_reply("engine.commands", list)
}

fn model_threads(s: &mut Session, _p: &Value) -> Result<Value> {
    let st = s.world_state()?;
    // Cosmetic and modelled threads, in timeline order: a modelled thread is the body's groove,
    // not a cosmetic marking, and it is listed here too (#26387).
    let mut threads: Vec<ModelThread> = st.threads.iter().map(ModelThread::from).collect();
    threads.extend(st.modelled_threads.values().flatten().map(ModelThread::from));
    // Timeline order is the feature's place in the design, not its id (a reordered feature keeps
    // its id): a feature's own rows keep their order.
    let order: std::collections::HashMap<u64, usize> = s.doc.features.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    threads.sort_by_key(|t| order.get(&t.feature).copied().unwrap_or(usize::MAX));
    reply("model.threads", ModelThreads { threads, param_warnings: Vec::new() })
}

/// `material.assign` with `follow`: takes away the bodies' own material, so each has the one of the
/// frame, connector or body it comes from again.
fn follow_material(s: &mut Session, cmd: &str, bodies: Vec<String>) -> Result<Value> {
    let st = s.model.state();
    if bodies.is_empty() || bodies.iter().any(|b| st.body(b).is_none()) {
        return Err(bad(cmd, "`bodies` must list existing bodies"));
    }
    let alone: Vec<String> = bodies.iter().filter(|b| !s.doc.follows_a_material(b)).take(10).map(|b| format!("`{b}`")).collect();
    if !alone.is_empty() {
        return Err(bad(cmd, format!("no frame, connector or copied body to follow: {}", alone.join(", "))));
    }
    if bodies.iter().any(|b| s.doc.materials.contains_key(b)) {
        let doc = s.doc_mut();
        for b in &bodies {
            doc.materials.remove(b);
        }
    }
    let material = bodies.first().map(|b| s.doc.body_material(b)).unwrap_or_default();
    typed_reply(cmd, MaterialAssignResult { bodies, material, entry: None, reused: None, param_warnings: Vec::new() })
}

fn physical_material(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.assign";
    let bodies = string_list(cmd, p, "bodies")?;
    let entry = super::library_copy::entry_param(cmd, p)?;
    let follow = match p.get("follow") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`follow` must be true or false"))?,
    };
    if follow {
        if str_(p, "material").is_some() || entry.is_some() {
            return Err(bad(cmd, "give `material`, `entry` or `follow`, not several"));
        }
        return follow_material(s, cmd, bodies);
    }
    let named = match (str_(p, "material"), entry) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `material` or `entry`, not both")),
        (None, None) => return Err(bad(cmd, "`material` must be a material name")),
        (Some(material), None) => {
            Some(s.doc.material_name(material).ok_or_else(|| bad(cmd, format!("unknown material `{material}` (see material.list)")))?)
        }
        (None, Some(_)) => None,
    };
    let st = s.model.state();
    if bodies.is_empty() || bodies.iter().any(|b| st.body(b).is_none()) {
        return Err(bad(cmd, "`bodies` must list existing bodies"));
    }
    // A library entry is copied in (or, an old built-in one, named) after the bodies are checked.
    let (canonical, reused) = match (named, entry) {
        (Some(name), _) => (name, None),
        (None, id) => super::library_copy::material(s, cmd, id.unwrap_or_default())?,
    };
    let doc = s.doc_mut();
    let assigned: std::collections::HashSet<&str> = bodies.iter().map(String::as_str).collect();
    let mut deferred_copies = Vec::new();
    for b in &bodies {
        if doc.copy_material_sources_covered_by(b, &assigned) {
            doc.materials.remove(b);
            deferred_copies.push(b.as_str());
        } else if canonical == solidcraft_doc::DEFAULT_MATERIAL && !doc.follows_a_material(b) {
            doc.materials.remove(b);
        } else {
            doc.materials.insert(b.clone(), canonical.clone());
        }
    }
    for b in deferred_copies {
        let resolved = doc.resolved_body_material(b).unwrap_or(solidcraft_doc::DEFAULT_MATERIAL);
        if !resolved.eq_ignore_ascii_case(&canonical) {
            doc.materials.insert(b.to_string(), canonical.clone());
        }
    }
    typed_reply(cmd, MaterialAssignResult { bodies, material: canonical, entry: entry.map(str::to_string), reused, param_warnings: Vec::new() })
}

/// A colour parameter: `"#rrggbb"` or `[r, g, b]` (0–255).
#[doc(hidden)]
pub fn color_param(v: &Value) -> Option<[u8; 3]> {
    if let Some(t) = v.as_str() {
        let h = t.trim().trim_start_matches('#');
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let byte = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok());
        return Some([byte(0)?, byte(2)?, byte(4)?]);
    }
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let c = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| x.is_finite() && (0.0..=255.0).contains(x)).map(|x| x.round() as u8);
    Some([c(0)?, c(1)?, c(2)?])
}

use crate::schema::appearance::{
    AppearanceAssignParams, AppearanceAssignResult, AppearanceChainParams, AppearanceChainResult, AppearanceCopyParams, AppearanceCopyResult,
    AppearanceFavoriteParams, AppearanceFavoriteResult, AppearanceLibraryParams, AppearanceLibraryResult, AppearanceListParams, AppearanceListResult,
    AppearancePasteParams, AppearanceReplaceParams, AppearanceReplaceResult, BodyLooks, ComponentLookReply, FaceIndexLook, FaceLookReply, FaceSpot,
    ImportedFace, LibraryAppearance, LookInDesign, LookReply, LookSourceReply, PbrReply, PlainAppearance, StarterAppearance,
};

const ASSIGN_CONTRACT: TypedContract<AppearanceAssignParams> = TypedContract::new();
const LIBRARY_CONTRACT: TypedContract<AppearanceLibraryParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<AppearanceListParams> = TypedContract::new();
const COPY_CONTRACT: TypedContract<AppearanceCopyParams> = TypedContract::new();
const CHAIN_CONTRACT: TypedContract<AppearanceChainParams> = TypedContract::new();
const PASTE_CONTRACT: TypedContract<AppearancePasteParams> = TypedContract::new();
const FAVORITE_CONTRACT: TypedContract<AppearanceFavoriteParams> = TypedContract::new();
const REPLACE_CONTRACT: TypedContract<AppearanceReplaceParams> = TypedContract::new();

/// An appearance command's reply, built from its schema's type so the two can't drift apart.
fn appearance_reply(cmd: &str, r: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))
}

pub(super) fn appearance(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::appearance::FaceLook;
    let cmd = "appearance.assign";
    let entry = super::library_copy::entry_param(cmd, p)?;
    let look = match entry {
        Some(entry) => Some(super::library_copy::look(s, cmd, entry, p)?),
        None => appearance_look_kept(cmd, p, s.appearance_library.as_deref())?,
    };
    let bodies = string_list(cmd, p, "bodies")?;
    let st = s.model.state();
    if bodies.iter().any(|b| st.body(b).is_none()) {
        return Err(bad(cmd, "`bodies` must list existing bodies"));
    }
    // Faces: a point on each, on the named body or the nearest one, or a face's name (#22984).
    let mut faces: Vec<(String, cad_values::Vec3)> = Vec::new();
    // The points given so far, to tell two picks at one point apart.
    let mut points: Vec<cad_values::Vec3> = Vec::new();
    // Each body's pick reach, worked out once for the call when a point names no body.
    let mut reach: Option<Vec<Option<solidcraft_geom::Aabb3>>> = None;
    if let Some(list) = p.get("faces") {
        let wrong = || bad(cmd, "`faces` must list points [x, y, z] or face names");
        let list = list.as_array().filter(|a| a.len() <= 10_000).ok_or_else(wrong)?;
        let body = str_(p, "body");
        let named = std::cell::OnceCell::new();
        for v in list {
            if let Some(name) = v.as_str() {
                crate::cmd::face_ref_form(v).map_err(|why| bad(cmd, why))?;
                let picks = named.get_or_init(|| {
                    let names: Vec<_> = list.iter().filter_map(|v| v.as_str().filter(|_| crate::cmd::face_ref_form(v).is_ok())).collect();
                    solidcraft_doc::naming::named_face_picks(&st, body, &names)
                });
                if let Some(pick) = picks.get(name) {
                    faces.push(pick.clone());
                    continue;
                }
                let hit = solidcraft_doc::naming::locate_one(&st, body, name).map_err(|why| bad(cmd, why))?;
                let on = st.bodies.get(hit.body).ok_or_else(wrong)?.name.clone();
                let pt = solidcraft_doc::naming::named_face_point(&st, Some(&on), name).map_err(|why| bad(cmd, why))?;
                faces.push((on, pt));
                continue;
            }
            let pt = crate::params::vec3(v).or_else(|| v.get("point").and_then(crate::params::vec3)).ok_or_else(wrong)?;
            // Two picks on parts placed apart can be one point in their own frames: each takes
            // the body under its own pick, not the first one's.
            let nth = points.iter().filter(|q| **q == pt).count();
            points.push(pt);
            let body = match v.get("body").and_then(Value::as_str).or_else(|| str_(p, "body")) {
                Some(n) => st.body(n).filter(|b| face_at(b, pt)).map(|b| b.name.clone()),
                // A pick on the placed model names the body under it: read in that body's frame,
                // the point can also lie on a body in another frame (#419).
                None => super::features::picked_bodies_nth(s, pt, nth)
                    .and_then(|under| under.into_iter().find(|n| st.body(n).is_some_and(|b| face_at(b, pt))))
                    .or_else(|| body_at(&st.bodies, reach.get_or_insert_with(|| pick_reach(&st.bodies)), pt)),
            };
            // A clear at the point a look is stored at takes that look away, face or no face: a
            // rebuild can leave the point on none, and its look could not be removed (#29206).
            let named = v.get("body").and_then(Value::as_str).or_else(|| str_(p, "body"));
            let stored = || {
                let a = &s.doc.appearances;
                a.faces.iter().find(|f| f.point.dist(pt) < 1e-9 && named.is_none_or(|n| f.body == n)).map(|f| f.body.clone())
            };
            let body = body.or_else(|| if look.is_none() { stored() } else { None });
            faces.push((body.ok_or_else(|| bad(cmd, format!("no face at {pt}")))?, pt));
        }
    }
    let mut comps: Vec<u64> = Vec::new();
    for c in string_list(cmd, p, "components")? {
        let id = s.component_or_placement(&c).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{c}`")))?;
        comps.push(id);
    }
    if bodies.is_empty() && faces.is_empty() && comps.is_empty() {
        return Err(bad(cmd, "give `bodies`, `faces` or `components`"));
    }
    // Persistent names of the picked faces: of a side made from several sketch lines, the line's
    // under the pick (#35622).
    let mut st_names: Vec<(String, cad_values::Vec3, Option<String>)> = Vec::with_capacity(faces.len());
    for (b, pt) in &faces {
        let face = st.body(b).and_then(|mb| solidcraft_doc::appearance::face_index_at(mb, *pt).map(|i| (mb, i)));
        st_names.push((b.clone(), *pt, face.and_then(|(mb, i)| mb.picked_face_name(i, *pt))));
    }
    // Faces that already show the look, by an entry of their own at that spot: left as they are,
    // so a repeat changes nothing. Any other assignment goes to the end, where it wins over an
    // earlier one on the same face.
    let shown: Vec<bool> = st_names
        .iter()
        .map(|(body, pt, name)| {
            look.as_ref().is_some_and(|l| {
                let entry = s.doc.appearances.faces.iter().any(|f| f.body == *body && f.point.dist(*pt) < 1e-9 && f.look == *l && f.name == *name);
                entry
                    && st.body(body).is_some_and(|mb| {
                        solidcraft_doc::appearance::face_index_at(mb, *pt)
                            .is_some_and(|i| s.doc.face_colors(mb).iter().any(|(face, seen)| *face == i && seen == l))
                    })
            })
        })
        .collect();
    let previous_body_looks: Vec<(String, Option<solidcraft_doc::appearance::Look>)> =
        bodies.iter().map(|b| (b.clone(), s.doc.appearances.bodies.get(b).cloned())).collect();
    let doc = s.doc_mut();
    for b in &bodies {
        match &look {
            Some(l) => doc.appearances.bodies.insert(b.clone(), l.clone()),
            None => doc.appearances.bodies.remove(b),
        };
        // A mesh body has one face, the whole body: a look on that face would hide every body
        // look from then on, so the body's look replaces it (#22573).
        if st.body(b).is_some_and(|mb| mb.body.is_mesh()) {
            doc.appearances.faces.retain(|f| f.body != *b);
        }
    }
    if !previous_body_looks.is_empty() {
        let changed: Vec<(&str, Option<solidcraft_doc::appearance::Look>)> =
            previous_body_looks.iter().map(|(b, old)| (b.as_str(), old.clone())).collect();
        for copy in doc.propagate_copy_appearances(&changed) {
            if st.body(&copy).is_some_and(|mb| mb.body.is_mesh()) {
                doc.appearances.faces.retain(|f| f.body != copy);
            }
        }
    }
    let a = &mut doc.appearances;
    for ((body, pt), shown) in faces.iter().zip(shown) {
        if shown {
            continue;
        }
        // One entry per face: a new one replaces any at the same spot.
        a.faces.retain(|f| !(f.body == *body && f.point.dist(*pt) < 1e-9));
        if let Some(l) = &look {
            if a.faces.len() >= 100_000 {
                return Err(bad(cmd, "too many face appearances"));
            }
            let name = st_names.iter().find(|(b, p, _)| b == body && p.dist(*pt) < 1e-12).and_then(|(_, _, n)| n.clone());
            a.faces.push(FaceLook { body: body.clone(), point: *pt, look: l.clone(), name, strict_name: false, certificate: None });
        }
    }
    for c in &comps {
        match &look {
            Some(l) => a.components.insert(*c, l.clone()),
            None => a.components.remove(c),
        };
    }
    // Clearing a face: drop every entry on that face, not just at the same point.
    if look.is_none() && !faces.is_empty() {
        let st = s.model.state();
        let doc = s.doc_mut();
        let picked: Vec<(String, Option<usize>, Option<String>)> = faces
            .iter()
            .map(|(b, pt)| {
                (
                    b.clone(),
                    st.body(b).and_then(|mb| solidcraft_doc::appearance::face_index_at(mb, *pt)),
                    st_names.iter().find(|(name, p, _)| name == b && p.dist(*pt) < 1e-12).and_then(|(_, _, name)| name.clone()),
                )
            })
            .collect();
        doc.appearances.faces.retain(|f| {
            let idx = st.body(&f.body).and_then(|mb| solidcraft_doc::appearance::face_index_at(mb, f.point));
            !picked.iter().any(|(b, i, name)| {
                *b == f.body
                    && (f
                        .name
                        .as_ref()
                        .zip(name.as_ref())
                        .is_some_and(|(a, b)| solidcraft_doc::naming::strip_piece(a) == solidcraft_doc::naming::strip_piece(b))
                        || (!f.strict_name && i.is_some() && *i == idx))
            })
        });
    }
    let faces = faces.iter().map(|(body, p)| FaceSpot { body: body.clone(), point: [p.x, p.y, p.z] }).collect();
    let appearance = look.as_ref().map(LookReply::from);
    let entry = entry.map(str::to_string);
    appearance_reply(cmd, AppearanceAssignResult { bodies, faces, components: comps, appearance, entry, param_warnings: Vec::new() })
}

/// Shared look parser for assignment and atomic replacement.
pub(super) fn appearance_look(cmd: &str, p: &Value) -> Result<Option<solidcraft_doc::appearance::Look>> {
    appearance_look_kept(cmd, p, None)
}

/// The look an `appearance` name gives in the local library at `path` (#23643): the one
/// appearance entry with that name, or with that qualified entry ID. A name several of its
/// looks share is refused rather than guessed. `Ok(None)`: the library has no such look.
fn kept_library_look(cmd: &str, path: &str, name: &str) -> Result<Option<solidcraft_doc::appearance::Look>> {
    use solidcraft_io::catalog::{Catalog, Definition};
    let catalog = Catalog::read(path)
        .map_err(|e| bad(cmd, format!("no appearance `{name}` in the library, and the kept local library could not be read: {e}")))?;
    let looks = || {
        catalog.entries.iter().filter_map(|entry| match &entry.definition {
            Definition::Appearance(look) => Some((entry, look)),
            Definition::Material(_) => None,
        })
    };
    if let Some((_, look)) = looks().find(|(entry, _)| entry.id == name) {
        return Ok(Some(look.to_look()));
    }
    let named: Vec<_> = looks().filter(|(_, look)| look.name == name).collect();
    match named.as_slice() {
        [] => Ok(None),
        [(_, look)] => Ok(Some(look.to_look())),
        several => {
            let ids = several.iter().map(|(entry, _)| format!("`{}`", entry.id)).collect::<Vec<_>>().join(", ");
            Err(bad(cmd, format!("{} looks in the kept local library are called `{name}` ({ids}); give one entry ID as `appearance`", several.len())))
        }
    }
}

/// [`appearance_look`], also finding a name in the local library at `kept`
/// ([`crate::Session::appearance_library`]) when the built-in library has none.
fn appearance_look_kept(cmd: &str, p: &Value, kept: Option<&str>) -> Result<Option<solidcraft_doc::appearance::Look>> {
    use solidcraft_doc::appearance::{Look, library};
    // A saved label is data, not a request to resolve a recipe. Keep the explicit
    // appearance selector separate so an owned look may have any recipe's ID as its name.
    let copied_name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if is_label(name) => Some(name),
        _ => return Err(bad(cmd, "`name` must be a nonempty label of at most 128 characters without controls")),
    };
    if copied_name.is_some() && (p.get("color").is_none_or(Value::is_null) || p.get("appearance").is_some_and(|value| !value.is_null())) {
        return Err(bad(cmd, "`name` requires an explicit color and cannot be combined with `appearance`"));
    }
    if let Some(value) = p.get("appearance")
        && !value.is_null()
        && !value.is_string()
    {
        return Err(bad(
            cmd,
            "`appearance` must be a preset name string, not an object; pass `color`, `opacity`, and `pbr` (`{\"metallic\": ..., \"roughness\": ..., \"dielectric_ior\": 1.5}`) as top-level keys",
        ));
    }
    // Both the stable ID and a registered display name explicitly select a recipe.
    // Copied labels use `name`, so color overrides cannot bypass unsupported optics.
    let preset = str_(p, "appearance").and_then(solidcraft_doc::appearance_pack::find);
    let mut look: Option<Look> = if let Some(preset) = preset {
        // Refuse unsupported optics before any color/PBR/opacity override.
        let mut look = preset.opaque_look().map_err(|e| bad(cmd, e.to_string()))?;
        if let Some(color) = p.get("color").filter(|v| !v.is_null()) {
            look.color = color_param(color).ok_or_else(|| bad(cmd, "invalid preset color override"))?;
        }
        if let Some(opacity) = p.get("opacity").and_then(Value::as_f64).filter(|x| x.is_finite()) {
            look.opacity = opacity.clamp(0.0, 1.0);
        }
        Some(look)
    } else {
        match (str_(p, "appearance"), p.get("color")) {
            // A colour with a name: that colour, called that (a name not in the library is fine).
            (Some(n), Some(v)) if !v.is_null() => {
                let c = color_param(v).ok_or_else(|| bad(cmd, "`color` must be \"#rrggbb\" or [r, g, b] with values 0–255"))?;
                let o = p.get("opacity").and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(1.0);
                let mut l = Look::custom(c, o);
                l.name = n.chars().take(128).collect();
                Some(l)
            }
            (Some(n), _) => {
                let mut l = if let Some(preset) = solidcraft_doc::appearance_pack::find(n) {
                    preset.opaque_look().map_err(|e| bad(cmd, e.to_string()))?
                } else if let Some(l) = library(n) {
                    l
                } else if let Some(path) = kept {
                    kept_library_look(cmd, path, n)?
                        .ok_or_else(|| bad(cmd, format!("no appearance `{n}` in the library (appearance.library) or the kept local library")))?
                } else {
                    return Err(bad(cmd, format!("no appearance `{n}` in the library (appearance.library)")));
                };
                if let Some(o) = p.get("opacity").and_then(Value::as_f64).filter(|x| x.is_finite()) {
                    l.opacity = o.clamp(0.0, 1.0);
                }
                Some(l)
            }
            (None, None | Some(Value::Null)) => None,
            (None, Some(v)) => {
                let c = color_param(v).ok_or_else(|| bad(cmd, "`color` must be \"#rrggbb\" or [r, g, b] with values 0–255"))?;
                let o = match p.get("opacity") {
                    Some(o) => o.as_f64().filter(|x| x.is_finite() && (0.0..=1.0).contains(x)).ok_or_else(|| bad(cmd, "`opacity` must be 0…1"))?,
                    None => 1.0,
                };
                Some(Look::custom(c, o))
            }
        }
    };
    if let Some(l) = &mut look {
        if let Some(name) = copied_name {
            l.name = name.clone();
        }
        attach_pbr(cmd, p, l)?;
        if let Some(value) = p.get("emissive") {
            l.emissive = if value.is_null() { None } else { emissive_param(value).map_err(|e| bad(cmd, e))? };
        }
    } else {
        for key in ["pbr", "emissive"] {
            if p.get(key).is_some_and(|v| !v.is_null()) {
                return Err(bad(cmd, format!("`{key}` requires a color or appearance")));
            }
        }
    }
    Ok(look)
}

// Bodies `appearance.assign` tests for a face at a picked point, to prove its cost in tests.
#[cfg(test)]
thread_local!(static FACE_TESTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

/// Whether `b` has a face at `p`, as a pick takes it.
fn face_at(b: &solidcraft_doc::ModelBody, p: cad_values::Vec3) -> bool {
    #[cfg(test)]
    FACE_TESTS.with(|n| n.set(n.get() + 1));
    solidcraft_doc::appearance::face_index_at(b, p).is_some()
}

/// Each body's exact box grown by twice its pick tolerance; `None` when the box is not known. The
/// reference mesh a pick reads lies on the body's faces, inside that box, so a point outside the
/// grown box is farther than the tolerance from every triangle (the second tolerance is margin).
fn pick_reach(bodies: &solidcraft_doc::BodySlice) -> Vec<Option<solidcraft_geom::Aabb3>> {
    bodies
        .iter()
        .map(|b| {
            let by = 2.0 * solidcraft_doc::appearance::pick_tolerance(b);
            let bb = b.body.exact_bounds().ok().filter(|bb| !bb.is_empty() && bb.min.is_finite() && bb.max.is_finite() && by.is_finite())?;
            Some(bb.inflated(by))
        })
        .collect()
}

/// The body with a face at `p` nearest to it, the first of them on a tie. Only a body whose
/// `reach` (from [`pick_reach`]) does not hold a finite `p` is left untested.
fn body_at(bodies: &solidcraft_doc::BodySlice, reach: &[Option<solidcraft_geom::Aabb3>], p: cad_values::Vec3) -> Option<String> {
    let near = |i: usize| !p.is_finite() || reach.get(i).copied().flatten().is_none_or(|bb| bb.contains(p));
    bodies
        .iter()
        .enumerate()
        .filter(|&(i, b)| near(i) && face_at(b, p))
        .map(|(_, b)| b)
        .min_by(|a, b| dist_to(a, p).total_cmp(&dist_to(b, p)))
        .map(|b| b.name.clone())
}

fn dist_to(b: &solidcraft_doc::ModelBody, p: cad_values::Vec3) -> f64 {
    let bb = b.body.exact_bounds().unwrap_or_else(|_| b.outline_bounds());
    let c = cad_values::Vec3::new(p.x.clamp(bb.min.x, bb.max.x), p.y.clamp(bb.min.y, bb.max.y), p.z.clamp(bb.min.z, bb.max.z));
    c.dist(p)
}

/// Whether `name` is a label `name` takes: nonempty, at most 128 characters, without controls.
fn is_label(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control)
}

/// The parameters that give a look a design holds (its [`look_json`]) again. Its name goes back as
/// `name`, unless the label rule refuses it: an `appearance` given with a `color` keeps any name
/// (an empty one, or one with a control character), so such a name goes back as that `appearance`,
/// as it was given.
pub(super) fn held_look_params(mut look: Value) -> Value {
    if let Some(fields) = look.as_object_mut()
        && fields.get("name").and_then(Value::as_str).is_some_and(|name| !is_label(name))
        && let Some(name) = fields.remove("name")
    {
        fields.insert("appearance".into(), name);
    }
    look
}

pub(super) fn look_json(l: &solidcraft_doc::appearance::Look) -> Value {
    let mut value = json!({"name": l.name, "color": l.hex(), "opacity": l.opacity});
    if let Some(pbr) = l.pbr {
        value["pbr"] = json!(pbr);
    }
    if let Some(glow) = l.emissive {
        value["emissive"] = json!({"color": solidcraft_color::hex::format(glow.color()), "strength": glow.strength()});
    }
    value
}

/// A glow as the appearance commands take it, exactly `color` and `strength`: `None` for strength 0.
pub(crate) fn emissive_param(value: &Value) -> std::result::Result<Option<solidcraft_doc::emissive::Emissive>, String> {
    let object = value
        .as_object()
        .filter(|o| o.len() == 2 && o.keys().all(|k| matches!(k.as_str(), "color" | "strength")))
        .ok_or("`emissive` requires exactly color and strength")?;
    let color = object.get("color").and_then(color_param).ok_or("`emissive.color` must be \"#rrggbb\" or [r, g, b] with values 0–255")?;
    let strength = object.get("strength").and_then(Value::as_f64).ok_or("`emissive.strength` must be a finite number")?;
    solidcraft_doc::emissive::Emissive::new(color, strength)
}

pub(super) fn attach_pbr(cmd: &str, params: &Value, look: &mut solidcraft_doc::appearance::Look) -> Result<()> {
    if let Some(value) = params.get("pbr") {
        look.pbr = if value.is_null() {
            None
        } else {
            let object = value
                .as_object()
                .filter(|o| o.len() == 3 && o.keys().all(|k| matches!(k.as_str(), "metallic" | "roughness" | "dielectric_ior")))
                .ok_or_else(|| bad(cmd, "`pbr` requires exactly metallic, roughness and dielectric_ior"))?;
            let number = |key: &str| object.get(key).and_then(Value::as_f64).ok_or_else(|| bad(cmd, format!("`pbr.{key}` must be a finite number")));
            Some(
                solidcraft_doc::pbr_appearance::PbrParameters::new(number("metallic")?, number("roughness")?, number("dielectric_ior")?)
                    .map_err(|e| bad(cmd, e.to_string()))?,
            )
        };
    }
    // Validate the final look, including a named preset's inherited response.
    // Both appearance assignments and physical-material defaults use this path.
    if look.pbr.is_some() {
        if let Some(opacity) = params.get("opacity")
            && opacity.as_f64().filter(|v| v.is_finite() && *v == 1.0).is_none()
        {
            return Err(bad(cmd, "opaque PBR requires numeric opacity 1"));
        }
        if look.opacity != 1.0 {
            return Err(bad(cmd, "opaque PBR requires opacity 1; refraction/transmission is not supported"));
        }
    }
    Ok(())
}

fn appearance_library(_s: &mut Session, _p: &Value) -> Result<Value> {
    let category = |name: &str| name.split(" - ").next().unwrap_or(name).to_string();
    let mut list: Vec<LibraryAppearance> = solidcraft_doc::appearance::LIBRARY
        .iter()
        .map(|(n, c, o)| {
            let look =
                LookReply { name: n.to_string(), color: format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]), opacity: *o, pbr: None, emissive: None };
            LibraryAppearance::Plain(PlainAppearance { look, category: category(n) })
        })
        .collect();
    list.extend(solidcraft_doc::appearance::OPAQUE_FINISHES.iter().filter_map(|(name, ..)| {
        let look = solidcraft_doc::appearance::library(name)?;
        Some(LibraryAppearance::Plain(PlainAppearance { look: LookReply::from(&look), category: category(name) }))
    }));
    for preset in solidcraft_doc::appearance_pack::STARTER_PACK {
        let c = preset.preview_color();
        list.push(LibraryAppearance::Starter(StarterAppearance {
            id: preset.id.to_string(),
            name: preset.name.to_string(),
            category: json!(preset.category),
            revision: preset.revision,
            color: format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]),
            opacity: 1.0,
            pbr: preset.opaque_look().ok().and_then(|look| look.pbr).map(PbrReply::from),
            available: preset.is_opaque(),
            requirements: json!(preset.requirements),
            provenance: json!(preset.provenance),
            recipe: json!(preset.recipe),
            preview_note: preset.preview_note.to_string(),
            future_texture_recipe: json!(preset.future_texture_recipe),
        }));
    }
    appearance_reply("appearance.library", AppearanceLibraryResult { appearances: list, param_warnings: Vec::new() })
}

fn appearance_list(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("active_only").is_some_and(|v| !v.is_boolean() && !v.is_null()) {
        return Err(bad("appearance.list", "`active_only` must be a boolean"));
    }
    let active_only = bool_(p, "active_only").unwrap_or(false);
    let st = s.model.state();
    let live_bodies: std::collections::BTreeSet<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
    let live_components: std::collections::BTreeSet<u64> = s.doc.components.iter().map(|c| c.id).collect();
    let a = &s.doc.appearances;
    let inactive_bodies: Vec<String> = a
        .bodies
        .keys()
        .chain(a.faces.iter().map(|f| &f.body))
        .filter(|name| !live_bodies.contains(name.as_str()))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let include_body = |name: &str| !active_only || live_bodies.contains(name);
    let include_component = |id: u64| !active_only || live_components.contains(&id);
    // "In this design": each look the design shows, with where and from what (#14856). One entry
    // per whole look (name, colour, opacity, PBR, glow), found through its colour: the dialog asks
    // for this list as it draws.
    #[derive(Default)]
    struct Used {
        looks: Vec<solidcraft_doc::appearance::Look>,
        entries: Vec<LookInDesign>,
        by_color: std::collections::HashMap<[u8; 3], Vec<usize>>,
    }
    impl Used {
        fn slot(&mut self, l: &solidcraft_doc::appearance::Look, source: LookSourceReply) -> Option<&mut LookInDesign> {
            let same = self.by_color.entry(l.color).or_default();
            let i = match same.iter().copied().find(|&i| self.looks.get(i) == Some(l)) {
                Some(i) => i,
                None => {
                    same.push(self.looks.len());
                    self.looks.push(l.clone());
                    self.entries.push(LookInDesign {
                        look: LookReply::from(l),
                        sources: Vec::new(),
                        bodies: Vec::new(),
                        faces: Vec::new(),
                        components: Vec::new(),
                        material_bodies: Vec::new(),
                        imported_bodies: Vec::new(),
                        imported_faces: Vec::new(),
                    });
                    self.entries.len() - 1
                }
            };
            let entry = self.entries.get_mut(i)?;
            if !entry.sources.contains(&source) {
                entry.sources.push(source);
                entry.sources.sort_by_key(|s| *s as u8);
            }
            Some(entry)
        }
    }
    let mut used = Used::default();
    for (b, l) in a.bodies.iter().filter(|&(b, _)| include_body(b)) {
        if let Some(u) = used.slot(l, LookSourceReply::Assigned) {
            u.bodies.push(b.clone());
        }
    }
    for f in a.faces.iter().filter(|f| include_body(&f.body)) {
        if let Some(u) = used.slot(&f.look, LookSourceReply::Assigned) {
            u.faces.push(FaceSpot { body: f.body.clone(), point: [f.point.x, f.point.y, f.point.z] });
        }
    }
    for (c, l) in a.components.iter().filter(|&(c, _)| include_component(*c)) {
        if let Some(u) = used.slot(l, LookSourceReply::Assigned) {
            u.components.push(*c);
        }
    }
    for shown in s.doc.shown_unassigned_looks(&st) {
        use solidcraft_doc::appearance::LookSource;
        let source = match shown.source {
            LookSource::Material => LookSourceReply::Material,
            LookSource::Imported => LookSourceReply::Imported,
        };
        let Some(u) = used.slot(&shown.look, source) else { continue };
        match (shown.source, shown.face) {
            (LookSource::Material, _) => u.material_bodies.push(shown.body),
            (LookSource::Imported, None) => u.imported_bodies.push(shown.body),
            (LookSource::Imported, Some(face)) => u.imported_faces.push(ImportedFace { body: shown.body, face }),
        }
    }
    let in_design = used.entries;
    let mut out = AppearanceListResult {
        in_design,
        bodies: a.bodies.iter().filter(|&(b, _)| include_body(b)).map(|(b, l)| (b.clone(), LookReply::from(l))).collect(),
        faces: a
            .faces
            .iter()
            .filter(|f| include_body(&f.body))
            .map(|f| FaceLookReply { body: f.body.clone(), point: [f.point.x, f.point.y, f.point.z], appearance: LookReply::from(&f.look) })
            .collect(),
        components: a
            .components
            .iter()
            .filter(|&(c, _)| include_component(*c))
            .map(|(c, l)| ComponentLookReply { component: *c, appearance: LookReply::from(l) })
            .collect(),
        inactive_bodies,
        body: None,
        param_warnings: Vec::new(),
    };
    if let Some(name) = str_(p, "body") {
        // A placed copy's name (`KB (K:2)`) means the body it shows, as appearance.assign takes
        // it (#9740): the reply names that body.
        let own = s.own_body_name(name);
        let b = own.as_deref().and_then(|n| st.body(n)).ok_or_else(|| bad("appearance.list", format!("no body `{name}`")))?;
        out.body = Some(BodyLooks {
            name: b.name.clone(),
            appearance: s.doc.model_body_look(b).as_ref().map(LookReply::from),
            color: s.doc.body_color(b),
            faces: s.doc.face_colors(b).iter().map(|(i, l)| FaceIndexLook { face: *i, appearance: LookReply::from(l) }).collect(),
        });
    }
    appearance_reply("appearance.list", out)
}

fn material_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let built_in = solidcraft_doc::MATERIALS.iter().map(|(n, d, _)| ListedMaterial::BuiltIn { name: n.to_string(), density_g_cm3: *d });
    let user = s
        .doc
        .user_materials
        .iter()
        .map(|m| {
            let mut out = super::materials::listed_material(m)?;
            out.appearance = s.doc.material_look(&m.name).as_ref().map(LookReply::from);
            Ok(ListedMaterial::Design(Box::new(out)))
        })
        .collect::<Result<Vec<_>>>()?;
    typed_reply("material.list", MaterialListResult { materials: built_in.chain(user).collect(), param_warnings: Vec::new() })
}

fn set_identification_color(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::component_color::Tint;
    const CMD: &str = "appearance.identification_color";
    let args: IdentificationColorParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let uniform = args.uniform;
    let color = args.color.map(|c| c.0);
    if uniform && (args.feature.is_some() || color.is_none()) {
        return Err(bad(CMD, "uniform needs a body or component and a color"));
    }
    let tint = color.map(|color| Tint { color, uniform });
    match (args.body, args.feature, args.component) {
        (Some(name), None, None) => {
            let state = s.world_state()?;
            let body = state.body(&name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
            let name = body.definition_name();
            let bodies = &mut s.doc_mut().identification.bodies;
            if let Some(tint) = tint {
                bodies.insert(name.to_string(), tint);
            } else {
                bodies.remove(name);
            }
        }
        (None, Some(id), None) => {
            if !s.doc.feature(id).is_some_and(|f| f.kind.can_supply_bodies()) {
                return Err(bad(CMD, "choose a feature that creates or changes a body"));
            }
            let features = &mut s.doc_mut().identification.features;
            if let Some(color) = color {
                features.insert(id, color);
            } else {
                features.remove(&id);
            }
        }
        (None, None, Some(0)) => s.doc_mut().identification.root = tint,
        (None, None, Some(id)) => {
            let doc = s.doc_mut();
            let component = doc.components.iter_mut().find(|c| c.id == id).ok_or_else(|| bad(CMD, "unknown component"))?;
            component.identification_color = color;
            let assemblies = &mut doc.identification.assemblies;
            if color.is_some() {
                assemblies.insert(id, uniform);
            } else {
                assemblies.remove(&id);
            }
        }
        _ => return Err(bad(CMD, "choose exactly one body, feature or component")),
    }
    if color.is_some() {
        s.colored_components = Some(());
    }
    typed_reply(CMD, IdentificationColorResult { color, uniform, enabled: s.colored_components.is_some(), param_warnings: Vec::new() })
}

fn colored_components(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("enabled").is_some_and(|v| !v.is_boolean()) {
        return Err(bad("inspect.colored_components", "enabled must be a boolean"));
    }
    let enabled = bool_(p, "enabled").unwrap_or(s.colored_components.is_none());
    if enabled && s.colored_components.is_none() {
        s.colored_components = Some(());
    } else if !enabled {
        s.colored_components = None;
    }
    typed_reply("inspect.colored_components", ColoredComponentsResult { enabled, param_warnings: Vec::new() })
}

fn surface_types(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("enabled").is_some_and(|v| !v.is_boolean()) {
        return Err(bad("inspect.surface_types", "enabled must be a boolean"));
    }
    let enabled = bool_(p, "enabled").unwrap_or(!s.surface_types);
    s.surface_types = enabled;
    typed_reply("inspect.surface_types", SurfaceTypesResult { enabled, param_warnings: Vec::new() })
}

fn face_kernel_info(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "inspect.face_kernel_info";
    let face = p.get("face").and_then(Value::as_u64).and_then(|f| usize::try_from(f).ok()).ok_or_else(|| bad(CMD, "`face` must be a face index"))?;
    let st = s.world_state()?;
    let b = body_of(&st, p, CMD)?;
    let d = solidcraft_kernel::face_debug(&b.body, face)
        .ok_or_else(|| bad(CMD, format!("`{}` has {} faces; there is no face {face}", b.name, b.body.face_count())))?;
    let name = solidcraft_doc::naming::face_names(b).get(face).cloned().filter(|n| !n.is_empty());
    let found = if b.body.is_mesh() { None } else { solidcraft_kernel::face_surface(&b.body, face) };
    let SurfaceFields { cylinder, cone, sphere, torus, .. } = surface_fields(solidcraft_kernel::face_surface_kind_of_found(&b.body, face, found));
    let feature_time = |id: u64| {
        let name = s.doc.feature(id)?.name.clone();
        Some(KernelFeatureTime { id, name, ms: s.model.result(id).and_then(solidcraft_doc::FeatureResult::time_ms) })
    };
    let made_by = name.as_deref().and_then(made_by_feature).and_then(feature_time);
    let body_built_by = feature_time(b.feature);
    let info = FaceKernelInfo {
        body: b.name.clone(),
        face,
        exact: solidcraft_doc::naming::face_name_exact(b, face),
        name,
        kind: kernel_face_kind(d.kind),
        blend: d.blend.map(kernel_blend_kind),
        profile: d.profile.map(kernel_curve_kind),
        nurbs_form: d.nurbs_form,
        net: d.net.map(|n| KernelSplineNet { degree: n.degree, points: n.points, knots: n.knots, rational: n.rational }),
        forward: d.forward,
        loops: d.loops,
        edges: d.edges,
        seam_edges: d.seam_edges,
        vertices: d.vertices,
        edge_curves: d.edge_curves.iter().map(|(c, count)| KernelEdgeCurves { curve: kernel_curve_kind(*c), count: *count }).collect(),
        domain: d.domain,
        tolerance: d.tolerance,
        area: if b.body.is_mesh() { None } else { super::measure_exact::face_area(&b.body, face) },
        cylinder,
        cone,
        sphere,
        torus,
        made_by,
        body_built_by,
        param_warnings: Vec::new(),
    };
    typed_reply(CMD, info)
}

/// The feature a face's name says made it: the id in its leading `F<id>:`.
fn made_by_feature(name: &str) -> Option<u64> {
    let rest = name.strip_prefix('F')?;
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    if digits.is_empty() || !rest[digits.len()..].starts_with(':') {
        return None;
    }
    digits.parse().ok()
}

fn kernel_face_kind(k: solidcraft_kernel::FaceKind) -> KernelFaceKind {
    use solidcraft_kernel::FaceKind as K;
    match k {
        K::Plane => KernelFaceKind::Plane,
        K::PlaneThrough => KernelFaceKind::PlaneThrough,
        K::Cylinder => KernelFaceKind::Cylinder,
        K::Cone => KernelFaceKind::Cone,
        K::Sphere => KernelFaceKind::Sphere,
        K::BallPatch => KernelFaceKind::BallPatch,
        K::Torus => KernelFaceKind::Torus,
        K::Spline => KernelFaceKind::Spline,
        K::Nurbs => KernelFaceKind::Nurbs,
        K::Revolution => KernelFaceKind::Revolution,
        K::Blend => KernelFaceKind::Blend,
        K::Sweep => KernelFaceKind::Sweep,
        K::Mesh => KernelFaceKind::Mesh,
        K::Other => KernelFaceKind::Other,
    }
}

fn kernel_blend_kind(k: solidcraft_kernel::BlendKind) -> KernelBlendKind {
    use solidcraft_kernel::BlendKind as K;
    match k {
        K::Procedural => KernelBlendKind::Procedural,
        K::ExactRound => KernelBlendKind::ExactRound,
        K::Offset => KernelBlendKind::Offset,
        K::BlendOffset => KernelBlendKind::BlendOffset,
    }
}

fn kernel_curve_kind(k: solidcraft_kernel::CurveKind) -> KernelCurveKind {
    use solidcraft_kernel::CurveKind as K;
    match k {
        K::Line => KernelCurveKind::Line,
        K::Circle => KernelCurveKind::Circle,
        K::Ellipse => KernelCurveKind::Ellipse,
        K::Polyline => KernelCurveKind::Polyline,
        K::Spline => KernelCurveKind::Spline,
        K::Nurbs => KernelCurveKind::Nurbs,
        K::Intersection => KernelCurveKind::Intersection,
    }
}

fn symmetry(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.symmetry";
    let params: crate::schema::inspect::InspectSymmetryParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let plane_raw = params.plane.as_deref().unwrap_or("XZ").trim().to_ascii_uppercase();
    let axis: usize = match plane_raw.as_str() {
        "YZ" => 0,
        "XZ" => 1,
        "XY" => 2,
        _ => return Err(bad(cmd, "`plane` must be \"XY\", \"XZ\", or \"YZ\"")),
    };
    let offset = params.offset.unwrap_or(0.0);
    if !offset.is_finite() {
        return Err(bad(cmd, "`offset` must be a finite number"));
    }
    let tol = params.tolerance.unwrap_or(0.01);
    if !tol.is_finite() || tol < 0.0 {
        return Err(bad(cmd, "`tolerance` must be a non-negative finite number"));
    }
    let world = s.world_state()?;
    let defs = s.model.state();
    let mut measured: std::collections::BTreeMap<String, (f64, [f64; 3], [f64; 3], [f64; 3])> = std::collections::BTreeMap::new();
    for b in &world.bodies {
        if let Ok(m) = measure_body(b, Some(&defs)) {
            measured.insert(b.name.clone(), (m.volume, m.centroid.into(), m.bbox.min.into(), m.bbox.max.into()));
        }
    }
    let mirror_pt = |mut pt: [f64; 3]| -> [f64; 3] {
        pt[axis] = 2.0 * offset - pt[axis];
        pt
    };
    let mirror_box = |min: [f64; 3], max: [f64; 3]| -> ([f64; 3], [f64; 3]) {
        let (mut m_min, mut m_max) = (min, max);
        m_min[axis] = 2.0 * offset - max[axis];
        m_max[axis] = 2.0 * offset - min[axis];
        (m_min, m_max)
    };
    let pairs_list: Vec<[String; 2]> = match params.pairs {
        Some(list) => {
            if list.len() > 1000 {
                return Err(bad(cmd, "at most 1000 pairs"));
            }
            list
        }
        None => {
            let names: Vec<String> = measured.keys().cloned().collect();
            let mut used = std::collections::BTreeSet::new();
            let mut auto_pairs = Vec::new();
            for name in &names {
                if used.contains(name) {
                    continue;
                }
                let Some((_, com, min, max)) = measured.get(name) else { continue };
                if min[axis] <= offset && max[axis] >= offset {
                    used.insert(name.clone());
                    auto_pairs.push([name.clone(), name.clone()]);
                    continue;
                }
                let mc = mirror_pt(*com);
                let best = names
                    .iter()
                    .filter(|other| *other != name && !used.contains(*other))
                    .filter_map(|other| {
                        let (_, ocom, _, _) = measured.get(other)?;
                        let d = cad_geom::ground_clearance::point_distance(mc, *ocom);
                        Some((other, d))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((other, _)) = best {
                    used.insert(name.clone());
                    used.insert(other.clone());
                    auto_pairs.push([name.clone(), other.clone()]);
                }
            }
            auto_pairs
        }
    };
    let mut results = Vec::with_capacity(pairs_list.len());
    let (mut max_vol_diff, mut max_com_off, mut max_bbox_err) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut all_sym = true;
    for [a, b] in pairs_list {
        let (vol_a, com_a, min_a, max_a) = *measured.get(&a).ok_or_else(|| bad(cmd, format!("no measured body `{a}`")))?;
        let (vol_b, com_b, min_b, max_b) = *measured.get(&b).ok_or_else(|| bad(cmd, format!("no measured body `{b}`")))?;
        let vol_diff = (vol_a - vol_b).abs();
        let vol_pct = 100.0 * vol_diff / vol_a.max(vol_b).max(1e-12);
        let mc = mirror_pt(com_a);
        let com_off = cad_geom::ground_clearance::point_distance(mc, com_b);
        let (m_min, m_max) = mirror_box(min_a, max_a);
        let mut bbox_err = 0.0_f64;
        for i in 0..3 {
            bbox_err = bbox_err.max((m_min[i] - min_b[i]).abs()).max((m_max[i] - max_b[i]).abs());
        }
        let vol_tol = vol_a.max(vol_b).max(1.0) * 1e-3 + tol;
        let sym = com_off <= tol && bbox_err <= tol && vol_diff <= vol_tol;
        all_sym &= sym;
        max_vol_diff = max_vol_diff.max(vol_diff);
        max_com_off = max_com_off.max(com_off);
        max_bbox_err = max_bbox_err.max(bbox_err);
        results.push(crate::schema::inspect::SymmetryPairResult {
            a,
            b,
            symmetric: sym,
            volume_diff_mm3: vol_diff,
            volume_diff_pct: vol_pct,
            centroid_offset_mm: com_off,
            bbox_mirror_error_mm: bbox_err,
        });
    }
    typed_reply(
        cmd,
        crate::schema::inspect::InspectSymmetryResult {
            plane: plane_raw,
            offset_mm: offset,
            tolerance_mm: tol,
            symmetric: all_sym,
            max_volume_diff_mm3: max_vol_diff,
            max_centroid_offset_mm: max_com_off,
            max_bbox_mirror_error_mm: max_bbox_err,
            pairs: results,
            param_warnings: Vec::new(),
        },
    )
}

fn ground_clearance(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.ground_clearance";
    let params: crate::schema::inspect::InspectGroundClearanceParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if params.contacts.len() < 2 || params.contacts.len() > 64 {
        return Err(bad(cmd, "`contacts` must name 2…64 contact bodies"));
    }
    if params.check.is_empty() || params.check.len() > 1000 {
        return Err(bad(cmd, "`check` must name 1…1000 bodies"));
    }
    let up_raw = params.up.unwrap_or([0.0, 0.0, 1.0]);
    let fwd_raw = params.forward.unwrap_or([1.0, 0.0, 0.0]);
    if !up_raw.iter().all(|v| v.is_finite()) || !fwd_raw.iter().all(|v| v.is_finite()) {
        return Err(bad(cmd, "`up` and `forward` must be finite 3D vectors"));
    }
    let world = s.world_state()?;
    let defs = s.model.state();
    let measure_box = |name: &str| -> Result<([f64; 3], [f64; 3], [f64; 3])> {
        let b = world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
        let m = measure_body(b, Some(&defs)).map_err(|e| bad(cmd, format!("measuring `{name}` failed: {e}")))?;
        Ok((m.bbox.min.into(), m.bbox.max.into(), m.centroid.into()))
    };
    let mut contact_boxes = Vec::with_capacity(params.contacts.len());
    for name in &params.contacts {
        contact_boxes.push(measure_box(name)?);
    }
    let plane = cad_geom::ground_clearance::fit_ground_plane(&contact_boxes, up_raw, fwd_raw).map_err(|e| bad(cmd, e))?;
    let mut bodies = Vec::with_capacity(params.check.len());
    let mut min_clearance = f64::INFINITY;
    let mut all_clear = true;
    for name in &params.check {
        let (min, max, _) = measure_box(name)?;
        let clearance = cad_geom::ground_clearance::box_clearance(min, max, &plane);
        let clears = clearance >= 0.0;
        all_clear &= clears;
        min_clearance = min_clearance.min(clearance);
        bodies.push(crate::schema::inspect::GroundClearanceBody { body: name.clone(), clearance_mm: clearance, clears });
    }
    typed_reply(
        cmd,
        crate::schema::inspect::InspectGroundClearanceResult {
            plane_origin: plane.origin,
            plane_normal: plane.normal,
            deck_angle_deg: plane.deck_angle_deg,
            all_clear,
            min_clearance_mm: min_clearance,
            bodies,
            param_warnings: Vec::new(),
        },
    )
}

#[cfg(test)]
mod unmeasured_tests {
    use super::*;

    fn failed_body(name: &str, error: &str) -> MeasuredBody {
        MeasuredBody {
            measurement: measure_failed(name.to_string(), error.to_string()),
            material: "Steel".to_string(),
            density_g_cm3: None,
            mass_g: None,
            sheet_metal: None,
        }
    }

    /// A body with no figures is named with its reason and a warning, not dropped silently.
    #[test]
    fn a_body_with_no_figures_is_reported_with_its_reason() {
        let bodies = vec![failed_body("Housing", "SMLib: the record is refused"), failed_body("Cover", "  ")];
        let (unmeasured, warnings) = unmeasured_report(&bodies, false);
        assert_eq!(unmeasured.len(), 2);
        assert_eq!((unmeasured[0].body.as_str(), unmeasured[0].reason.as_str()), ("Housing", "SMLib: the record is refused"));
        assert_eq!((unmeasured[1].body.as_str(), unmeasured[1].reason.as_str()), ("Cover", "no reason given"));
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("Housing, Cover") && warnings[0].contains("2 of 2"), "{warnings:?}");
        assert!(warnings[0].contains("unmeasured_bodies"), "{warnings:?}");
        let (_, summary_warnings) = unmeasured_report(&bodies, true);
        assert_eq!(summary_warnings.len(), 1);
        assert!(summary_warnings[0].contains("Housing, Cover") && !summary_warnings[0].contains("unmeasured_bodies"), "{summary_warnings:?}");
    }

    /// Nothing to report when every body measured: the reply keeps its old shape.
    #[test]
    fn nothing_is_reported_when_every_body_measured() {
        let (unmeasured, warnings) = unmeasured_report(&[], false);
        assert!(unmeasured.is_empty() && warnings.is_empty());
    }
}

#[cfg(test)]
mod appearance_pick_tests {
    use super::*;

    fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
        s.execute(cmd, &p).unwrap()
    }

    /// The search before #29370: every body is tested for a face at the point.
    fn every_body(bodies: &solidcraft_doc::BodySlice, p: Vec3) -> Option<String> {
        bodies
            .iter()
            .filter(|b| solidcraft_doc::appearance::face_index_at(b, p).is_some())
            .min_by(|a, b| dist_to(a, p).total_cmp(&dist_to(b, p)))
            .map(|b| b.name.clone())
    }

    fn face_tests() -> u64 {
        FACE_TESTS.with(std::cell::Cell::get)
    }

    /// One picked point in a grid of 25 separate cubes tests the cube under it, not all 25.
    #[test]
    fn a_picked_point_tests_only_the_bodies_within_reach() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Cube"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "count1": 5, "spacing1": 20, "dir2": [0, 1, 0], "count2": 5, "spacing2": 20}),
        );
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 25);
        let expected = every_body(&st.bodies, Vec3::new(45.0, 25.0, 10.0)).unwrap();
        let before = face_tests();
        let reply = run(&mut s, "appearance.assign", json!({"faces": [[45, 25, 10]], "color": "#d04040"}));
        assert_eq!(face_tests() - before, 1, "only the cube under the point is tested");
        assert_eq!(reply["faces"][0]["body"], json!(expected));
    }

    /// Same body as the old search for points on, near, between and away from touching cubes,
    /// cubes 1 mm apart and a cylinder, ties on shared faces included, and for points that are
    /// not finite; with far fewer face tests.
    #[test]
    fn the_picked_body_is_the_one_every_body_finds() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Cube"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Cube"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 10, "dir2": [0, 1, 0], "count2": 3, "spacing2": 10}),
        );
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 31, 0], "body_name": "Gap"}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [45, 15, 0], "body_name": "Pin"}));
        let st = s.model.state();
        let reach = pick_reach(&st.bodies);
        let mut points = vec![
            Vec3::new(10.0, 5.0, 5.0),
            Vec3::new(10.0, 10.0, 10.0),
            Vec3::new(5.0, 30.5, 5.0),
            Vec3::new(5.0, 5.0, 10.5),
            Vec3::new(50.0, 15.0, 5.0),
            Vec3::new(45.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 15.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 5.0),
            Vec3::new(200.0, 0.0, 0.0),
            Vec3::new(f64::NAN, 5.0, 5.0),
            Vec3::new(f64::INFINITY, 5.0, 5.0),
        ];
        let mut seed: u64 = 29370;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..400 {
            let snap = |v: f64| if v < 0.5 { (v * 12.0).round() * 5.0 } else { v * 60.0 - 5.0 };
            points.push(Vec3::new(snap(next()), snap(next()), next() * 12.0 - 1.0));
        }
        let before = face_tests();
        for p in &points {
            assert_eq!(body_at(&st.bodies, &reach, *p), every_body(&st.bodies, *p), "at {p:?}");
        }
        let tested = face_tests() - before;
        let every = (points.len() * st.bodies.len()) as u64;
        assert!(tested * 3 < every, "{tested} face tests against {every} for every body");
    }
}

#[cfg(test)]
mod body_pattern_measure_tests {
    use super::*;

    fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
        s.execute(cmd, &p).unwrap()
    }

    #[test]
    fn inspect_measure_on_body_pattern_preserves_per_copy_material_mass_and_bbox() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.fillet", json!({"edges": [[30, 0, 5]], "radius": 2, "body": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 14, "base": [10, 10, -2], "operation": "cut"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 50, "dir2": [0, 1, 0], "count2": 2, "spacing2": 40}),
        );
        run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Plate (2)"], "material": "Aluminum"}));

        let reply = run(&mut s, "inspect.measure", json!({}));
        let bodies = reply["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 6);

        let plate = &bodies[0];
        let copy2 = bodies.iter().find(|b| b["name"] == "Plate (2)").unwrap();
        let vol = plate["volume_mm3"].as_f64().unwrap();
        assert!((copy2["volume_mm3"].as_f64().unwrap() - vol).abs() <= 1e-9 * vol);
        assert_eq!(plate["material"], "Steel");
        assert_eq!(copy2["material"], "Aluminum");
        assert_ne!(plate["density_g_cm3"], copy2["density_g_cm3"]);
        assert_ne!(plate["mass_g"], copy2["mass_g"]);
        assert_ne!(plate["bbox"]["min"], copy2["bbox"]["min"]);
        // The second copy is the next one along `dir2`.
        assert!((copy2["bbox"]["min"][1].as_f64().unwrap() - 40.0).abs() < 1e-6, "{copy2}");
    }

    #[test]
    fn inspect_symmetry_checks_mirrored_pairs_and_detects_asymmetry() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "corner": [0, 10, 0], "body_name": "WingL"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 5, "corner": [0, -30, 0], "operation": "new", "body_name": "WingR"}));
        let ok = run(&mut s, "inspect.symmetry", json!({"plane": "XZ", "pairs": [["WingL", "WingR"]]}));
        assert_eq!(ok["symmetric"], true, "{ok}");
        assert!(ok["max_volume_diff_mm3"].as_f64().unwrap() < 1e-6, "{ok}");
        assert!(ok["max_centroid_offset_mm"].as_f64().unwrap() < 1e-6, "{ok}");
        assert!(ok["max_bbox_mirror_error_mm"].as_f64().unwrap() < 1e-6, "{ok}");

        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 22, "height": 5, "corner": [0, -30, 0], "operation": "new", "body_name": "WingR_Bad"}),
        );
        let bad_sym = run(&mut s, "inspect.symmetry", json!({"plane": "XZ", "pairs": [["WingL", "WingR_Bad"]]}));
        assert_eq!(bad_sym["symmetric"], false, "{bad_sym}");
        assert!(bad_sym["max_bbox_mirror_error_mm"].as_f64().unwrap() > 1.5, "{bad_sym}");
    }

    #[test]
    fn inspect_ground_clearance_computes_deck_angle_and_strike() {
        let mut s = Session::default();
        // Main gear rests at z = 0, x = 0; tailwheel rests at z = 10, x = -100 (nose-up taildragger).
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, 0], "body_name": "MainGear"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [-105, -5, 10], "operation": "new", "body_name": "TailWheel"}),
        );
        // Propeller tip extends to z = -2 at x = 50 (below the inclined ground line z = -5 -> clears by ~3 mm).
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 20, "corner": [48, -2, -2], "operation": "new", "body_name": "PropClear"}),
        );
        // Lower propeller tip extends to z = -10 at x = 50 (strikes ground line z = -5 by ~5 mm).
        run(
            &mut s,
            "solid.box",
            json!({"length": 4, "width": 4, "height": 20, "corner": [48, -2, -10], "operation": "new", "body_name": "PropStrike"}),
        );
        let r = run(&mut s, "inspect.ground_clearance", json!({"contacts": ["MainGear", "TailWheel"], "check": ["PropClear", "PropStrike"]}));
        assert_eq!(r["all_clear"], false, "{r}");
        assert!(r["bodies"][0]["clears"].as_bool() == Some(true), "{r}");
        assert!(r["bodies"][1]["clears"].as_bool() == Some(false), "{r}");
        assert!(r["bodies"][1]["clearance_mm"].as_f64().unwrap() < 0.0, "{r}");
    }
}
