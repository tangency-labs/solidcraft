//! Editable Forms sessions, surface edits and persistent CAD feature creation.
use super::CommandSpec;
#[cfg(test)]
use crate::forms_prototype::validation::validity_checks;
use crate::schema::{TypedContract, forms_prototype as params, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::{Value, json};
#[cfg(test)]
use solidcraft_geom::prelude::*;

mod blend;
#[cfg(test)]
mod bridge_edges_tests;
#[cfg(test)]
mod cage_check_tests;
#[cfg(test)]
mod corner_tests;
mod edit_curve;
#[cfg(test)]
mod edit_curve_tests;
mod extrude;
#[cfg(test)]
mod freeze_tests;
mod import_mesh;
#[cfg(test)]
mod inset_tests;
#[cfg(test)]
mod interpolate_tests;
mod merge_edge;
mod pipe;
mod pull;
mod refined_weld;
mod revolve;
#[cfg(test)]
mod slide_tests;
#[cfg(test)]
mod spin_tests;
mod weld_references;

const CREATE: TypedContract<params::Create> = TypedContract::new();
const PARAMETERS: TypedContract<params::Parameters> = TypedContract::new();
const PROJECT: TypedContract<params::Project> = TypedContract::new();
const PULL: TypedContract<params::Pull> = TypedContract::new();
const SMOOTH: TypedContract<params::Smooth> = TypedContract::new();
const SLIDE_EDGE: TypedContract<params::SlideEdge> = TypedContract::new();
const INTERPOLATE: TypedContract<params::Interpolate> = TypedContract::new();
const EDIT_CURVE: TypedContract<params::EditCurve> = TypedContract::new();
const SET: TypedContract<params::SetVertices> = TypedContract::new();
const QUALITY: TypedContract<params::Quality> = TypedContract::new();
const ISOLATE: TypedContract<params::Isolate> = TypedContract::new();
const EMPTY: TypedContract<params::Empty> = TypedContract::new();
const COMMIT: TypedContract<params::Commit> = TypedContract::new();
const FINISH_OPTIONS: TypedContract<params::FinishOptions> = TypedContract::new();
const VALIDATE: TypedContract<params::Validate> = TypedContract::new();
const EDIT: TypedContract<params::Edit> = TypedContract::new();
const TOPOLOGY: TypedContract<params::Topology> = TypedContract::new();
const SYMMETRY: TypedContract<params::Symmetry> = TypedContract::new();
const FREEZE: TypedContract<params::Freeze> = TypedContract::new();
const MAKE_SYMMETRIC: TypedContract<params::MakeSymmetric> = TypedContract::new();
const MAKE_CIRCULAR: TypedContract<params::MakeCircular> = TypedContract::new();
const REFINE: TypedContract<params::Refine> = TypedContract::new();
const INSERT_EDGE: TypedContract<params::InsertEdge> = TypedContract::new();
const INSERT_POINTS: TypedContract<params::InsertPoints> = TypedContract::new();
const INSERT_LOOP: TypedContract<params::InsertLoop> = TypedContract::new();
const TOOL_PREVIEW: TypedContract<params::ToolPreview> = TypedContract::new();
const EXTRUDE_DRAG: TypedContract<params::ExtrudeDrag> = TypedContract::new();
const TRANSFORM: TypedContract<params::Transform> = TypedContract::new();
const UNWELD: TypedContract<params::Unweld> = TypedContract::new();
const WELD: TypedContract<params::Weld> = TypedContract::new();
const MERGE_EDGE: TypedContract<params::MergeEdge> = TypedContract::new();
const REFINED_WELD: TypedContract<params::RefinedWeld> = TypedContract::new();
const REMOVE_REFINED_WELD: TypedContract<params::RemoveRefinedWeld> = TypedContract::new();
const MATCH: TypedContract<params::Match> = TypedContract::new();
const SURFACE: TypedContract<params::Surface> = TypedContract::new();
const PIPE: TypedContract<params::Pipe> = TypedContract::new();
const EXTRUDE: TypedContract<params::Extrude> = TypedContract::new();
const REVOLVE: TypedContract<params::Revolve> = TypedContract::new();
const BLEND_IMPORT: TypedContract<params::BlendImport> = TypedContract::new();
const BLEND_EXPORT: TypedContract<params::BlendExport> = TypedContract::new();
const MESH_IMPORT: TypedContract<params::MeshImport> = TypedContract::new();

/// The Form editor's state, as `Form::inspect` gives it: the reply of the commands whose notes end
/// with it.
macro_rules! form_state_doc {
    () => {
        " → the Form editor's state: active: true, repair, placement, tool_preview, points: control points [[x,y,z]] in mm, faces, parameters, \
         editing_feature, finish_options, parts, consumed_features, imported, hierarchy, pipe, pipe_segments, profile, matching, match_report, \
         edge_creases, vertex_creases, symmetry, symmetry_plane, result (solid|surface|null), levels, triangles, undo and redo (how many Form edits each can step through), revision"
    };
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("form.blend.import","Import Blender Forms",crate::checked!("form.blend.import",blend::import)).icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&BLEND_IMPORT).output(output_schema_for::<params::BlendReply>)
        .params("path: .blend file; objects?: exact names (default all supported mesh objects, maximum 16). Open editable cages with units, transforms and creases; Finish saves staged Forms, Cancel discards the import. Unsupported objects are reported."),
    CommandSpec::new("form.mesh.import","Import Mesh as Form",crate::checked!("form.mesh.import",import_mesh::import)).icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&MESH_IMPORT).output(output_schema_for::<params::BlendReply>)
        .params("path: .obj, .stl or .3mf file; objects?: exact mesh names (default all, maximum 16); units?: mm|cm|m|in|ft for STL and OBJ (mm). Open each mesh as an editable cage: OBJ faces keep their corners, each STL or 3MF triangle is a face, corners within the export weld distance are merged; for OBJ and 3MF the joins are reported, and so is every face that loses a corner that way. Meshes of one name are numbered (`Clip (2)`). A mesh that is not a manifold, consistently wound cage within budget is reported by name and left out. Finish saves staged Forms, Cancel discards the import."),
    CommandSpec::new("form.blend.export","Export Blender Forms",crate::checked!("form.blend.export",blend::export)).icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&BLEND_EXPORT).output(output_schema_for::<params::BlendReply>)
        .params("path: .blend destination; surface?: false (editable quad cages with subdivision and creases) or true (evaluated CAD triangle meshes, no subdivision modifier); features?: saved feature ids (cages require Forms); name?: current editor object name; tolerance?, operation?, targets?: active Form fitting/Finish options. Default: current editor and staged Forms, otherwise saved Forms for cages or current bodies for surfaces. Export never finishes the live editor."),
    CommandSpec::new("form.pipe","Form Pipe",crate::checked!("form.pipe",pipe::create)).begins_edit().icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&PIPE).output(output_schema_for::<params::Reply>)
        .params("sketch and optional curves, or body and optional edges: source path; diameter?, section_density?:1..12, path_samples?:1..20. Overrides replace the segment list; zero diameter/samples inherit globals. start?, end?: soft|flat|round|point|open (soft), shape of the free ends; closed loops and junction ends ignore them. Round and Point reach one radius beyond the end of the path with their controls (the surface about 0.44 and 0.85 of a radius at one section segment); Soft and Flat end at it. regenerate?: false, required to replace a sculpted pipe cage."),
    CommandSpec::new("form.extrude","Form Extrude",crate::checked!("form.extrude",extrude::create)).begins_edit().icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&EXTRUDE).output(output_schema_for::<params::Reply>)
        .params("sketch and optional curves, or body and optional edges: one closed, flat profile of at most 128 curves that does not cross itself; distance?: mm along the normal of the profile's plane, either way (20); symmetric?: false; segments?: 3..256 around the profile (16); layers?: 1..64 along the distance (2), at most 1875 cage faces in all; corner_angle?: degrees, 1..180 (30), a sharper turn of the profile stays a sharp edge; caps?: true, close both ends. regenerate?: false, required to replace a sculpted cage."),
    CommandSpec::new("form.revolve","Form Revolve",crate::checked!("form.revolve",revolve::create)).begins_edit().icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&REVOLVE).output(output_schema_for::<params::Reply>)
        .params("sketch and optional curves, or body and optional edges: one open or closed profile of at most 128 curves in one half-plane beside the axis; axis: as solid.revolve takes it, a line of the profile's sketch (a construction line too), {sketch, curve}, x|y, X|Y|Z, a construction axis, {origin?, dir} or {edge|face: [x,y,z]}, in the sketch plane of a sketched profile, kept by the open Form when left out; angle?: degrees, 0.001..360 either way (360), positive towards the sketch normal's side as solid.revolve turns, right-handed about the axis for a profile of edges or 3D curves; symmetric?: false; segments?: 1..256 along the profile (16); around?: 1..256 around the axis (16), where the profile meets the axis raised to the next multiple of 8 for a full turn, and of 2 for each started quarter of a partial one, at most 1875 cage faces in all; corner_angle?: degrees, 1..180 (30), a sharper turn of the profile stays a sharp edge and a profile that leaves the axis at more makes a pointed tip; caps?: true, close a partial turn of a closed profile. regenerate?: false, required to replace a sculpted cage."),
    CommandSpec::new("form.surface","Form Surface",crate::checked!("form.surface",surface)).begins_edit().icon("edit").at("SURFACE","FORMS")
        .noundo().doc_only().contract(&SURFACE).output(output_schema_for::<params::Reply>)
        .params("body, face: existing CAD source; segments?: [U,V] (2,2); continuity?:0|1. Edit interior guide points while retaining the source rim; Finish replaces that face in its solid. A retained-repair tool preview requires reattach:{swap,reverse_u,reverse_v} and unchanged guide counts."),
    CommandSpec::new("form.prototype.match","Match Form Boundary",crate::checked!("form.prototype.match",matching)).icon("edit")
        .noundo().doc_only().contract(&MATCH).output(output_schema_for::<params::Reply>)
        .params("body and exactly one of face or closed edges; edge: a free Form boundary edge; order?:0,1,2. Match exact CAD support with persistent references. Tolerances: position_mm?.001, tangent_deg?.1, curvature_relative?.01; tolerance?: fitted CAD mm (.01)."),
    CommandSpec::new("form.prototype.unweld","Unweld Form",crate::checked!("form.prototype.unweld",unweld)).icon("edit")
        .noundo().doc_only().contract(&UNWELD).output(output_schema_for::<params::Reply>)
        .params("edges: one separating interior seam; separate?: true; name?. Refined Unweld retains both source hierarchies and requires separate Forms. Base cages may stay in one disjoint Form. With symmetry on, two separate Forms that each still have it keep it; any other cut turns it off and replies symmetry_off: true. Finish publishes both pieces; Cancel restores the source."),
    CommandSpec::new("form.prototype.weld","Weld Forms",crate::checked!("form.prototype.weld",weld)).icon("edit")
        .noundo().doc_only().contract(&WELD).output(output_schema_for::<params::Reply>)
        .params("other: {kind:draft,part} or {kind:feature,feature}; first_edge?, second_edge?: one free edge of each of two equal openings; within?: mm, instead of the edges. Openings: identify equal free openings, opposite winding, midpoint controls, maximum sharpness; a Form with a matched opening is taken only at that opening, and its match goes with it. A saved Form is taken as it is shown now, with second_edge in the point numbers of its saved cage; a Form Surface is refused. Within: every rim point of the other Form at most that far from a rim point of this Form joins it, chains of such points as one, at their centroid; refused when nothing is that close, when two points of one face would join or one would land where another point of one of its faces lies, or when the result is not a valid cage. The reply's weld: {points, into} tells what joined. Symmetry stays on when the joined cage has it; otherwise it goes off and the reply has symmetry_off: true. The second object is consumed only on Finish; Cancel and undo restore it."),
    CommandSpec::new("form.prototype.merge_edge","Merge Form Edges",crate::checked!("form.prototype.merge_edge",merge_edge::merge_edge)).icon("edit")
        .noundo().doc_only().contract(&MERGE_EDGE).output(output_schema_for::<params::Reply>)
        .params("first: the open edges [[a,b],...] of one rim, a whole opening or a stretch of one; second?: the open edges of the other rim, as many; other?: {kind:draft,part} or {kind:feature,feature}, another Form whose rim is merged, with second in its point numbers or left out to take the nearest stretch of its openings; keep?: middle|first|second, where the merged points go (middle). The points pair one to one along the rims; each pair becomes one point that takes the place of the first rim's point in the numbering, the points after a dropped one move up, and a pair of creases keeps the larger sharpness. Rims of separate pieces may pair either way round; the piece of the second rim is turned over when its faces look the other way. With other, all of that Form joins this one and is consumed only on Finish; Cancel and undo restore it. A saved Form is taken as it is shown now, with second in the point numbers of its saved cage; one with a matched opening is taken only when the merge closes all of it, and its match goes with it; a Form Surface is refused. On one Form, with symmetry on, the copies of the two rims merge too; with other, the joined cage must keep the symmetry. Base cages only. A refusal names points by their numbers before the merge, a merged pair by its point on the first rim. The reply's merge_edge gives merged (pairs), gap (largest distance between the two points of a pair, mm), flipped, second and copies. One undoable edit."),
    CommandSpec::new("form.refined_weld", "Weld Refined Forms", crate::checked!("form.refined_weld",refined_weld::author)).icon("edit")
        .doc_only().contract(&REFINED_WELD).output(output_schema_for::<crate::schema::features::FeatureResult>)
        .params("features: two saved independent Form feature IDs; edges?: one directed free logical edge per Form, omit to align the only two openings; name?. Adds one qualified seam retaining both editable sources."),
    CommandSpec::new("form.refined_weld.remove", "Remove Refined Form Weld", crate::checked!("form.refined_weld.remove",refined_weld::remove)).icon("edit")
        .doc_only().contract(&REMOVE_REFINED_WELD).output(output_schema_for::<params::RemovedRefinedWeld>)
        .params("feature: refined Weld feature ID. Removes the seam as one undoable edit and restores both source bodies when the result has no dependent features."),
    CommandSpec::new("form.prototype.transform","Place Form",crate::checked!("form.prototype.transform",transform)).icon("move")
        .noundo().doc_only().contract(&TRANSFORM).output(output_schema_for::<params::Reply>)
        .params("matrix: proper rigid column-major 4x4 relative world transform; checkpoint?: true. Changes placement while retaining local controls, hierarchy and symmetry."),
    CommandSpec::new("form.prototype.tool.begin","Preview Form Tool",crate::checked!("form.prototype.tool.begin",tool_begin)).icon("edit")
        .noundo().doc_only().contract(&EMPTY).output(output_schema_for::<params::Reply>)
        .params("Start an isolated tool preview. Apply keeps one action; Cancel restores source, undo and redo exactly."),
    CommandSpec::new("form.prototype.tool.preview","Update Form Tool Preview",crate::checked!("form.prototype.tool.preview",tool_preview)).icon("edit")
        .noundo().doc_only().contract(&TOOL_PREVIEW).output(output_schema_for::<params::Reply>)
        .params("Exactly one of the tools in the schema: typed parameters of that Form command. Every update starts from the original tool source."),
    CommandSpec::new("form.prototype.tool.apply","Apply Form Tool",crate::checked!("form.prototype.tool.apply",tool_apply)).icon("finish")
        .noundo().doc_only().contract(&EMPTY).output(output_schema_for::<params::Reply>)
        .params(concat!(
            "No parameters. Ends the tool preview form.prototype.tool.begin opened and keeps its result as one action. Refused with no preview open, \
             or after a repair while the replacement support preview is not refreshed and qualified",
            form_state_doc!()
        )),
    CommandSpec::new("form.prototype.tool.cancel","Cancel Form Tool",crate::checked!("form.prototype.tool.cancel",tool_cancel)).icon("close")
        .noundo().doc_only().contract(&EMPTY).output(output_schema_for::<params::Reply>)
        .params(concat!(
            "No parameters. Ends the tool preview form.prototype.tool.begin opened and puts the Form back as it was then, its undo and redo too. \
             Refused with no preview open",
            form_state_doc!()
        )),
    CommandSpec::new("form.prototype.insert_loop","Insert Form Edge Loop",crate::checked!("form.prototype.insert_loop",insert_loop)).icon("edit")
        .noundo().doc_only().contract(&INSERT_LOOP).output(output_schema_for::<params::Reply>)
        .params("Use edge: [a,b] and fraction?: interior 0..1 (0.5), or face: active hierarchical leaf and axis: U=0/V=1 for its midpoint. tolerance?: hierarchical CAD fit tolerance in mm. Insert an edge ring or open strip. fraction starts at edge[0] on a refined Form and at the lower vertex ID on an unrefined one. With mirror symmetry the mirrored loop is inserted too. Compatible mirrored strips retain source details. Faces refined to different depths take a cut only at exact aligned stations and existing fine seams: refine all faces along the loop equally for any other fraction. On a refined Form an edge that crosses the mirror plane takes only 0.5, and a loop whose mirrored loop cuts the same face in the other direction is refused."),
    CommandSpec::new("form.prototype.refine", "Refine Form Faces", crate::checked!("form.prototype.refine", refine)).icon("edit")
        .noundo().doc_only().contract(&REFINE).output(output_schema_for::<params::Reply>)
        .params("faces: active logical IDs; counts?: [U,V], powers of two 1..16. Shape-preserving local leaves over nested uniform evaluation and sparse hierarchical detail."),
    CommandSpec::new("form.prototype.insert_edge", "Insert Form Edge", crate::checked!("form.prototype.insert_edge", insert_edge)).icon("edit")
        .noundo().doc_only().contract(&INSERT_EDGE).output(output_schema_for::<params::Reply>)
        .params("face: active logical ID; axis?: 0 (split U) or 1 (split V). Insert a local dyadic seam without changing the limit surface."),
    CommandSpec::new("form.prototype.insert_points", "Insert Form Points", crate::checked!("form.prototype.insert_points", insert_points)).icon("edit")
        .noundo().doc_only().contract(&INSERT_POINTS).output(output_schema_for::<params::Reply>)
        .params("points: [{edge:[a,b],fraction:0..1}], ordered chain of edges, each on one logical face with the edge before it. Between opposite sides the chain splits the face in two by local refinement. A chain that also turns corners, to the edge beside, splits the cage of an unrefined Form instead: a corner makes three faces with a new point inside, the surface moves slightly, and the chain has to run from open border to open border or close into a loop. Fractions start at the lower vertex ID on exact fitted CAD source curves, not arc length; for a chain with a corner they are shares of the cage edges. tolerance?: active/saved Finish tolerance (0.01 mm). With mirror symmetry the mirrored chain is inserted too; where both chains cut one edge the point goes midway between the two positions, on an edge across the mirror plane to its middle. One undoable topology edit."),
    CommandSpec::new("form.prototype.extrude_drag", "Extrude Form by Dragging", crate::checked!("form.prototype.extrude_drag", extrude_drag)).icon("edit")
        .noundo().doc_only().contract(&EXTRUDE_DRAG).output(output_schema_for::<params::Reply>)
        .params("faces? or boundary edges?; displacement:[x,y,z] mm; checkpoint?:true; surface?:false. Surface mode targets the original evaluated cap points plus displacement; the default moves raw cap controls. Later gesture frames use false and displacement from the original source. One undo step."),
    CommandSpec::new("form.prototype.project", "Straighten or Flatten Form", crate::checked!("form.prototype.project", project)).icon("edit")
        .noundo().doc_only().contract(&PROJECT).output(output_schema_for::<params::Reply>)
        .params("tool: straighten|flatten; vertices: distinct indices; points?: surface|control; direction?: line direction or plane normal; origin?: mm. Omitted direction uses least-squares fitting; omitted origin uses the centroid. One undoable edit, no reference association."),
    CommandSpec::new("form.prototype.pull", "Pull Form onto Body", crate::checked!("form.prototype.pull", pull::pull)).icon("edit")
        .noundo().doc_only().contract(&PULL).output(output_schema_for::<params::Reply>)
        .params("body: target body; faces?: its face indices (all); vertices?: Form point ids (all); points?: surface|control; offset?: mm off the target's material (0), negative puts the Form that deep into it; direction?: \"normal\" or [x,y,z], move along that line either way to the nearest crossing (default: the nearest target point); max_distance?: mm, points that would land farther from where they are stay; clearance?: bool (true), raise the points where the evaluated Form between them does not keep the offset. Of symmetry partners the one nearest the target is pulled, the others follow. With a direction a picked face behind another face of the body is not reached; without one each point goes to the nearest point of the picked faces, whatever lies between. The reply's pull gives the skipped points with reasons and clearance: reached is true only when the offset is proved for the whole part the pull moves, rest judges the other part. One undoable edit, no reference association."),
    CommandSpec::new("form.prototype.smooth", "Smooth Form", crate::checked!("form.prototype.smooth", smooth)).icon("edit")
        .noundo().doc_only().contract(&SMOOTH).output(output_schema_for::<params::Reply>)
        .params("vertices?: distinct indices, all points when empty; weights?: one 0..1 per vertex, scales strength; mode?: smooth|even_out (even_out takes only the part of each step along the cage); strength?: above 0, at most 1 (0.5); iterations?: 1..100 (1); points?: control|surface. Rim and crease points slide along the rim or crease as it is; their corners and sharp points stay. One undoable edit; refused when nothing moves."),
    CommandSpec::new("form.prototype.slide_edge", "Slide Form Edge", crate::checked!("form.prototype.slide_edge", slide_edge)).icon("edit")
        .noundo().doc_only().contract(&SLIDE_EDGE).output(output_schema_for::<params::Reply>)
        .params("edges: [[a,b]], one path or one closed loop of cage edges of a Form without local refinement; fraction?: share of each point's way to the next point, above -1 and below 1, or distance?: mm each point moves in a straight line, at most 0.999999 of the shortest edge the points slide along (exactly one of the two, not 0); path?: curved|straight (curved: along the curve through the point, the next point and the point on the other side; straight where that way turns by more than 75 degrees, at a sharp point and along a selected crease); points?: surface|control. Positive slides toward the face that has edges[0] in the direction it is given, negative toward the other face. Each point slides along the one cage edge on that side; the faces, point numbers and creases stay. Frozen points and the rim of a Form Surface stay, also when every other point moves, and mirror partners follow. One undoable edit; refused when a point has no single edge on that side, when a point and its mirror partner would not slide to mirror images (a path across the mirror plane that is not its own mirror image), or when nothing moves."),
    CommandSpec::new("form.prototype.interpolate", "Interpolate Form", crate::checked!("form.prototype.interpolate", interpolate)).icon("edit")
        .noundo().doc_only().contract(&INTERPOLATE).output(output_schema_for::<params::Reply>)
        .params("vertices?: distinct indices, all points when empty. Moves these control points, and their symmetry partners, until the surface passes through where they are now, within 1e-6 mm; the other control points stay. Frozen points stay and are not solved for; a trim wall's rim is left out. The reply's interpolate gives points (solved for), held (frozen), moved, largest_move, before and deviation (mm). Any number of points on an unrefined Form, at most 256 on a refined one. Refused with Match, on a Form Surface (its guide points are on the surface), in Edit Face (its points are the control net of a CAD face), when the surface passes through the points already and when no points bring it through. One undoable edit."),
    CommandSpec::new("form.prototype.edit_curve", "Edit Form by Curve", crate::checked!("form.prototype.edit_curve", edit_curve::edit_curve)).icon("edit")
        .noundo().doc_only().contract(&EDIT_CURVE).output(output_schema_for::<params::Reply>)
        .params("edges: [[a,b]] Form edges that join end to end into one chain, open or closed; handles?: 2..16 on an open chain, 3..16 on a closed one, at most the chain's points (5 open, 6 closed, fewer on a shorter chain); positions?: [[x,y,z]] mm, one per handle in the chain's order (the handles that bring the curve nearest the chain as it is); points?: surface|control; on_curve?: bool (false). The curve is the smooth spline through the handles; handle j has the place along the curve that chain point stations[j] has along the chain. Every chain point keeps its offset from the curve: it moves by as much as the curve has moved at its own place along the chain since it was fitted, so the fitted curve moves nothing; with on_curve the points go onto the curve there, which evens the chain out. The reply's edit_curve gives vertices (the chain in order), closed, handles, stations, curve (a polyline to draw) and held (frozen points and the rim of a Form Surface, which the curve does not move; a frozen point keeps its control point, and the surface there still follows the points moved beside it). Symmetry partners follow. A chain that is its own image under the Form's symmetry has handles that are images of each other: positions that are not meet at their mean, one at a point on the plane or axis goes onto it, and the handles are told as used; a chain that holds partners of its points without being its own image is refused. The handles of a chain that is its own image under the Form's symmetry: an even count where no point stays in place, a multiple of the sectors on a ring around the axis; omitted, the nearest count that has such places. One undoable edit; a chain that would not move is left as it is."),
    CommandSpec::new("form.prototype.symmetry", "Form Symmetry", crate::checked!("form.prototype.symmetry", symmetry)).icon("mirror")
        .noundo().doc_only().contract(&SYMMETRY).output(output_schema_for::<params::Reply>)
        .params("axis?: 0 (YZ), 1 (XZ), 2 (XY), or null to disable. Stable mirrored point partners are saved with the Form."),
    CommandSpec::new("form.prototype.freeze", "Freeze Form Points", crate::checked!("form.prototype.freeze", freeze)).icon("edit")
        .noundo().doc_only().contract(&FREEZE).output(output_schema_for::<params::Reply>)
        .params("vertices?, edges?, faces?: logical IDs (an edge or face gives its points); freeze?: true, false unfreezes; all?: every point instead. Frozen points keep their place through drags, soft selection and tools; a tool that would move or remove one is refused. Moving or scaling the whole Form, and a support that Match or a Form Surface follows, move them. Mirror partners follow. One undoable edit, saved with the Form."),
    CommandSpec::new("form.prototype.make_symmetric", "Make Form Symmetric", crate::checked!("form.prototype.make_symmetric", make_symmetric)).icon("mirror")
        .noundo().doc_only().contract(&MAKE_SYMMETRIC).output(output_schema_for::<params::Reply>)
        .params("axis: 0 (YZ), 1 (XZ), 2 (XY) of the Form, or plane: origin plane, construction plane, {origin?, normal} or picked planar face; keep?: positive|negative|average (positive: the normal's side); tolerance?: report threshold mm (0.01), only the moved and mismatched counts use it. Pairs controls by the face layout, mirrors the kept side, snaps self-paired controls onto the plane and turns symmetry on. Refused when the layout is not mirrored. Unrefined Forms without Match or Surface. One undoable edit."),
    CommandSpec::new("form.prototype.make_circular", "Make Form Circular", crate::checked!("form.prototype.make_circular", make_circular)).icon("pattern_circ")
        .noundo().doc_only().contract(&MAKE_CIRCULAR).output(output_schema_for::<params::Reply>)
        .params("sectors: 2..64; axis: 0 (X), 1 (Y), 2 (Z) of the Form, or line: X/Y/Z, construction axis, {origin?, dir} or picked edge/round face; keep?: average|sector (sector: the sector centred on sector_point, a Form point off the axis, is copied around); tolerance?: report threshold mm (0.01), only the moved and mismatched counts use it. Pairs points by the face layout, repeats them around the axis, snaps points that are their own partners onto it and keeps circular symmetry on. Refused when the layout does not repeat that many times. Unrefined Forms without Match or Surface. One undoable edit."),
    CommandSpec::new("form.prototype.parameters", "Form Parameters", crate::checked!("form.prototype.parameters", parameters)).icon("params")
        .noundo().doc_only().contract(&PARAMETERS).output(output_schema_for::<params::Reply>)
        .params("dimensions?: [x,y,z] mm; segments?: [x,y,z]; radii?: [major,minor] or [outer,inner]; path?: [[x,y,z]] mm. Dimension changes preserve sculpted controls and target exact local CAD extents; tolerance?: fitting/qualification mm (Finish tolerance by default). Topology changes currently require an unedited primitive."),
    CommandSpec::new("form.prototype.topology", "Edit Form Topology", crate::checked!("form.prototype.topology", topology)).icon("edit")
        .noundo().doc_only().contract(&TOPOLOGY).output(output_schema_for::<params::Reply>)
        .params("tool: extrude_faces|extrude_edges|delete_faces|delete_edges|add_face|bevel_edges|dissolve|erase_and_fill|fill_hole|bridge|weld|unweld|thicken|inset_faces|spin_edge|subdivide|crease|uncrease; faces?, edges?, vertices?, displacement?, distance?. Crease uses distance as sharpness 0..10. Inset Faces takes faces of a base cage and distance: mm or fraction?: a share of the cage edges (exactly one of the two, above 0): the faces shrink by that width along the cage edges and a border of four-sided faces fills the gap to their old outline, one around neighbouring faces or, with each: true, one inside every face; no point moves, the faces keep their numbers, and the width must leave room on every edge the new points go along (half of one that two of them share). Bevel Edge takes edges on a base cage without local refinement or dissolved seams, and distance as the width in mm: it lays a band two faces wide along each edge, with a new edge at the width on each side; the selected edge stays as the band's middle, except the last edge of a chain that ends inside the Form, which becomes one four-sided face closing the band; every point keeps its ID and place, and a crease on a beveled edge is removed. Delete Edges takes edges and vertices: the faces beside each deleted edge merge, the edges between selected vertices go too, and a point left with two edges is removed; every changed face must end with four sides. On a refined Form without dissolved seams it takes only seams that refinement or Insert Edge added inside a face, not edges of the base cage or between extruded faces; the merged faces must make one rectangle, the surface keeps its shape, and a selected point must be left a corner of no face. Spin Edge takes edges between two four-sided faces of a base cage: each turns to the next pair of their six corners, anticlockwise as seen from outside, and its mirror image turns the other way; no point moves, points keep their numbers, three turns bring an edge and its two faces back, and the reply's spun_edges tells where the edges went, in their order. Refused are two edges of one face in one call (copies included), an edge on the open border, one that is its own mirror image, and one that would leave a point inside the Form with two edges. Add Face takes vertices only: 3 or 4 existing points in order around the new face, on a base cage. The face must share an edge with the Form and runs the way its neighbours do; it may not have its points on one line, give an edge a third face, lie on or fold back over an existing face, or touch the Form only at a point. With symmetry its mirror image or turned copies are added too. Bridge takes free edges of two openings, or one vertex on each, segments?: 1..64 rows of faces (1), offset?: whole points by which the pairing is turned (0) and blend?: 0..1, how far the rings between the rows follow the faces' direction at both openings (1; 0 is straight); the openings may differ in point count when both counts are even or both odd. With picked: true a bridge of a base cage joins only the picked free edges, two separate runs of them on one opening or on two, and takes no offset: how the faces run gives the pairing. Refined Fill accepts fill_mode: automatic|single|new_cap. Delete a derived cap by its sole face ID. Refined Fill, Erase and Fill and cap deletion accept tolerance? in mm. Weld joins the picked vertices into one; with within?: mm on a base cage it joins every two points on open rims at most that far apart instead (only the picked vertices when there are any), chains of such points as one, at their centroid, never a point inside the surface nor two points of one face; refused when nothing is that close, when a point would land where another point of one of its faces lies, or when the result is not a valid cage, and the reply's weld: {points, into} tells what joined. Weld with within needs symmetry off. With symmetry on, bridge and weld (points of a base cage) take the copies of their picks along: two boundaries on one side of the mirror plane are bridged with their mirror images, a boundary and its mirror image point to partner, and two boundaries that are their own copies with the shortest symmetric bridge; the copies get the rings at the mirrored or turned places, and an offset that leaves a bridge between boundaries that are their own or each other's copies without the symmetry is refused with the offsets that keep it; welded points that meet their own copies become one point on the plane or axis. Picks on both sides of the mirror plane that are not partners are refused. Atomic validated topology edit."),
    CommandSpec::new("form.prototype.commit","Finish Form",crate::checked!("form.prototype.commit",commit)).icon("finish").contract(&COMMIT).output(output_schema_for::<Value>)
        .params("tolerance?: mm (default: the staged Finish tolerance, else the saved one, else 0.05 mm as the app uses); operation?: new|join|cut|intersect|new_component; new_component?: true makes the Form in its own component, false takes an edited one out of it; component_name?; targets?: body names; name?. Uses staged Finish options when omitted. Fit and sew CAD patches and save the editable Form feature."),
    CommandSpec::new("form.prototype.validate", "Check Form CAD", crate::checked!("form.prototype.validate", validate)).icon("inspect")
        .noundo().contract(&VALIDATE).output(output_schema_for::<params::ValidationReply>)
        .params("tolerance?: active/saved Finish tolerance, 0.05 mm by default (the app's Forms CAD tolerance). Read-only checks of the active fitted Form before Finish booleans; staged Forms are counted but not checked. Reports sampled-fit metrics, conversion stage, shape kind, and separate record/SMLib passed, failed, not-supported or not-run coverage. Does not change Finish acceptance policy."),
    CommandSpec::new("form.prototype.cage_check", "Check Form Cage", crate::checked!("form.prototype.cage_check", cage_check)).icon("inspect")
        .noundo().read_only().doc_only().contract(&EMPTY).output(output_schema_for::<params::CageCheckReply>)
        .params("No parameters. Changes nothing. Where the active Form's cage is irregular, which is where its surface tends to ripple, for the whole Form (both sides of a mirror): star_points (point IDs where, in the cage the subdivision runs on, other than four edges meet, or more than three on an open rim, with valence and rim; one inside a dissolved region is listed though no face names it), n_gons (faces with other than four sides; a refined Form, or one with a dissolved edge, has none), t_points (points on the side of a refined Form's face where an edge of a finer neighbour ends), free_edges ([a,b], edges of one face) and open_rims (how many rims they make). The IDs are the ones the selection and the other Form commands take."),
    CommandSpec::new("form.prototype.finish_options","Form Finish Options",crate::checked!("form.prototype.finish_options",finish_options)).icon("edit")
        .noundo().doc_only().contract(&FINISH_OPTIONS).output(output_schema_for::<params::FinishOptions>)
        .params("tolerance?: CAD fitting expression in mm; operation?: new|join|cut|intersect|new_component; result?: solid|surface, what Finish makes. Stages output settings in the active Form without committing it."),
    CommandSpec::new("form.repair","Repair Form Support",crate::checked!("form.repair",repair)).icon("edit").noundo().doc_only().contract(&EDIT).output(output_schema_for::<params::RepairReply>)
        .params("feature: saved associated Form id. Explicitly open structurally valid retained source after support resolution fails; ordinary edit stays strict. Reattach through a qualified tool preview and Apply, or Cancel; unresolved source cannot Finish."),
    CommandSpec::new("form.edit","Edit Form",crate::checked!("form.edit",edit)).icon("edit").noundo().doc_only().contract(&EDIT).output(output_schema_for::<params::Reply>)
        .params("feature: Form feature id. Enter an editable session without changing its saved CAD result until Finish Form."),
    CommandSpec::new("form.prototype.set_surface_vertices", "Pull Form Surface", crate::checked!("form.prototype.set_surface_vertices", set_surface)).icon("move")
        .noundo()
        .doc_only()
        .contract(&SET)
        .output(output_schema_for::<params::Reply>)
        .params(
            "vertices: logical indices; positions: evaluated surface positions in mm; checkpoint?: true. Solves the inverse subdivision response.",
        ),
    CommandSpec::new("form.prototype.create", "Create Form", crate::checked!("form.prototype.create", create)).begins_edit()
        .noundo()
        .at("SURFACE","FORMS").icon("surface_patch")
        .doc_only()
        .contract(&CREATE)
        .output(output_schema_for::<params::Reply>)
        .params(
            "result?: solid|surface, what Finish makes (the Model tab's button starts solid, the Surface tab's surface; omitted, a closed cage makes a solid and an open one a surface; solid refuses an open cage at Finish); primitive?: box|cylinder|quadball|sphere|pipe|face|torus|tube; dimensions?: [x,y,z] mm; segments?: [x,y,z]; radii?: [major,minor]; path?: [[x,y,z]]; size?: 40 mm; spans?: 2; levels?: 0..4 (3). Begin an editable Form session. Finish Form saves fitted CAD and editable source.",
        ),
    CommandSpec::new("form.prototype.set_vertices", "Pull Form Vertices", crate::checked!("form.prototype.set_vertices", set)).icon("move")
        .noundo()
        .doc_only()
        .contract(&SET)
        .output(output_schema_for::<params::Reply>)
        .params("vertices: [indices]; positions: [[x,y,z]] in mm; checkpoint?: true. First frame of a drag checkpoints, later frames use false."),
    CommandSpec::new("form.prototype.detach_surface", "Make Independent Form", crate::checked!("form.prototype.detach_surface", detach_surface)).icon("edit")
        .noundo().doc_only().contract(&EMPTY).output(output_schema_for::<params::Reply>)
        .params("Use the current Form Surface grid as an independent subdivision cage. Frees the rim and enables topology tools. Finish defaults to New Body. Undo restores the attached surface."),
    CommandSpec::new("form.prototype.isolate", "Show Only This Form", crate::checked!("form.prototype.isolate", isolate)).icon("edit")
        .noundo().doc_only().contract(&ISOLATE).output(output_schema_for::<params::Reply>)
        .params("isolated: show just the active Form while sculpting. Source picking temporarily reveals the design. Leaves design visibility unchanged."),
    CommandSpec::new("form.prototype.quality", "Form Preview Quality", crate::checked!("form.prototype.quality", quality)).icon("compute")
        .noundo()
        .doc_only()
        .contract(&QUALITY)
        .output(output_schema_for::<params::Reply>)
        .params("levels: 0..4; changes preview refinement without changing the cage."),
    CommandSpec::new("form.prototype.undo", "Undo Form Edit", crate::checked!("form.prototype.undo", undo)).icon("undo")
        .noundo()
        .doc_only()
        .contract(&EMPTY)
        .output(output_schema_for::<params::Reply>)
        .params(concat!(
            "No parameters. Takes back the last edit in the Form editor's own history, not the design's. \
             Refused with no Form, with a tool preview open, or with nothing to undo",
            form_state_doc!()
        )),
    CommandSpec::new("form.prototype.redo", "Redo Form Edit", crate::checked!("form.prototype.redo", redo)).icon("redo")
        .noundo()
        .doc_only()
        .contract(&EMPTY)
        .output(output_schema_for::<params::Reply>)
        .params(concat!(
            "No parameters. Does again the last Form edit form.prototype.undo took back. \
             Refused with no Form, with a tool preview open, or with nothing to redo",
            form_state_doc!()
        )),
    CommandSpec::new("form.prototype.inspect", "Inspect Form", crate::checked!("form.prototype.inspect", inspect)).icon("inspect")
        .noundo()
        .doc_only()
        .contract(&EMPTY)
        .output(output_schema_for::<params::Reply>)
        .params(concat!("No parameters. Changes nothing. With no Form open → active: false; else", form_state_doc!())),
    CommandSpec::new("form.prototype.close", "Cancel Form", crate::checked!("form.prototype.close", close)).icon("close")
        .noundo()
        .doc_only()
        .contract(&EMPTY)
        .output(output_schema_for::<params::Reply>)
        .params("No parameters. Closes the Form editor and drops what it holds; the design is not changed → active: false"),
];
/// Edit Face in Form mode keeps the face's net: its points move (drag, Smooth, Freeze and the
/// point tools), its topology and kind stay.
fn keeps_net(s: &Session) -> Result<()> {
    if s.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some()) {
        return Err(EngineError::Other("Edit Face keeps the face's control net: move its points (drag, Smooth, Freeze), or Cancel".into()));
    }
    Ok(())
}
/// The command's parameters as `T`, refused in the contract's words with the parameter named. The
/// command's own name is left empty: `Session::execute` puts it in.
fn parse<T: serde::de::DeserializeOwned>(p: &Value) -> Result<T> {
    crate::schema::read("", p)
}
fn form(s: &mut Session) -> Result<&mut crate::forms_prototype::Form> {
    let f = raw_form(s)?;
    f.require_editable()?;
    Ok(f)
}
fn raw_form(s: &mut Session) -> Result<&mut crate::forms_prototype::Form> {
    s.forms_prototype.as_deref_mut().ok_or_else(|| EngineError::Other("create a Form first".into()))
}
fn tool_begin(s: &mut Session, _: &Value) -> Result<Value> {
    let f = raw_form(s)?;
    if f.tool_original.is_some() {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    f.tool_original = Some(std::sync::Arc::new(f.clone()));
    Ok(f.inspect())
}
fn tool_preview(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::ToolPreview = parse(p)?;
    let f = raw_form(s)?;
    let source = f.tool_original.clone().ok_or_else(|| EngineError::Other("start a Form tool preview first".into()))?;
    let revision = f.revision;
    if source.repair.is_some() && !((source.matching.is_some() && args.matching.is_some()) || (source.profile.is_some() && args.surface.is_some())) {
        return Err(EngineError::Other("retained Form repair requires its Match or Surface reattachment preview".into()));
    }
    let repairing_match = source.repair.is_some() && source.matching.is_some();
    let repairing_surface = source.repair.is_some() && source.profile.is_some();
    let mut scratch = s.scratch();
    scratch.forms_prototype = Some(Box::new(source.as_ref().clone()));
    type Preview = (&'static str, bool, fn(&mut Session, &Value) -> Result<Value>);
    let operations: &[Preview] = &[
        ("extrude", args.extrude.is_some(), extrude::create),
        ("revolve", args.revolve.is_some(), revolve::create),
        ("pipe", args.pipe.is_some(), pipe::create),
        ("surface", args.surface.is_some(), if repairing_surface { surface_repair } else { surface }),
        ("matching", args.matching.is_some(), if repairing_match { matching_repair } else { matching }),
        ("topology", args.topology.is_some(), topology),
        ("project", args.project.is_some(), project),
        ("pull", args.pull.is_some(), pull::pull),
        ("smooth", args.smooth.is_some(), smooth),
        ("slide_edge", args.slide_edge.is_some(), slide_edge),
        ("interpolate", args.interpolate.is_some(), interpolate),
        ("edit_curve", args.edit_curve.is_some(), edit_curve::edit_curve),
        ("make_symmetric", args.make_symmetric.is_some(), make_symmetric),
        ("make_circular", args.make_circular.is_some(), make_circular),
        ("unweld", args.unweld.is_some(), unweld),
        ("weld", args.weld.is_some(), weld),
        ("merge_edge", args.merge_edge.is_some(), merge_edge::merge_edge),
    ];
    let mut chosen = operations.iter().copied().filter(|(_, present, _)| *present);
    let Some((key, _, handler)) = chosen.next() else {
        return Err(EngineError::Other("preview exactly one Form operation".into()));
    };
    if chosen.next().is_some() {
        return Err(EngineError::Other("preview exactly one Form operation".into()));
    }
    let told = handler(&mut scratch, p.get(key).ok_or_else(|| EngineError::Other("missing Form tool parameters".into()))?)?;
    if source.repair.is_some() {
        qualify_repair(&mut scratch)?;
        let context = crate::forms_prototype::RepairContext { document: scratch.doc.clone(), moves: scratch.pending_moves.clone() };
        raw_form(&mut scratch)?.repair_context = Some(context);
    }
    let mut next = scratch.forms_prototype.take().ok_or_else(|| EngineError::Other("tool preview did not produce a Form".into()))?;
    next.tool_original = Some(source);
    next.revision = revision.wrapping_add(1);
    next.symmetry_off = told["symmetry_off"] == true;
    let mut reply = next.inspect();
    // What Pull found (points that stay, the offset kept or not) is part of its preview too, and so
    // are what Interpolate did, what Merge Edge paired, what a Weld within a distance joins and that
    // Weld or Unweld turned symmetry off.
    for key in ["pull", "interpolate", "merge_edge", "weld", "symmetry_off"] {
        if let Some(value) = told.get(key) {
            reply[key] = value.clone();
        }
    }
    // The curve of Edit by Curve, with the handles the tool shows.
    if let Some(curve) = told.get("edit_curve") {
        reply["edit_curve"] = curve.clone();
    }
    s.forms_prototype = Some(next);
    Ok(reply)
}
fn qualify_repair(s: &mut Session) -> Result<()> {
    let form = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no retained Form is open".into()))?;
    let definition = form.definition();
    let tolerance = active_tolerance(s, None)?;
    let state = match_state(s)?;
    if let Some(profile) = &definition.profile {
        let (resolved, cage) = profile.recompute(&definition, &state)?;
        if resolved != **profile || cage != definition.cage {
            return Err(EngineError::Other("the Surface support changed; refresh its reattachment preview before Apply".into()));
        }
        profile.fit(&state, &cage, &definition.placement, tolerance)?;
    } else if let Some(matching) = &definition.matching {
        let (resolved, report) = matching.recompute(&definition, &state, tolerance)?;
        crate::doc::forms::convert(&resolved, tolerance)?;
        raw_form(s)?.refresh_match_preview(resolved, report)?;
    } else {
        return Err(EngineError::Other("retained support repair lost its association".into()));
    }
    Ok(())
}
fn tool_apply(s: &mut Session, _: &Value) -> Result<Value> {
    if let Some(form) = &s.forms_prototype
        && form.repair.is_some()
        && !form.repair_context.as_ref().is_some_and(|context| std::sync::Arc::ptr_eq(&context.document, &s.doc) && context.moves == s.pending_moves)
    {
        return Err(EngineError::Other("refresh and qualify the replacement support preview before Apply".into()));
    }
    let f = raw_form(s)?;
    if f.tool_original.take().is_none() {
        return Err(EngineError::Other("no Form tool preview is open".into()));
    }
    f.repair = None;
    f.repair_context = None;
    let symmetry_off = std::mem::take(&mut f.symmetry_off);
    let mut reply = f.inspect();
    if symmetry_off {
        reply["symmetry_off"] = json!(true);
    }
    Ok(reply)
}
fn tool_cancel(s: &mut Session, _: &Value) -> Result<Value> {
    let f = raw_form(s)?;
    let source = f.tool_original.take().ok_or_else(|| EngineError::Other("no Form tool preview is open".into()))?;
    let revision = f.revision.wrapping_add(1);
    *f = source.as_ref().clone();
    f.revision = revision;
    Ok(f.inspect())
}
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    if s.forms_prototype.as_ref().is_some_and(|f| f.repair.is_some()) {
        return Err(EngineError::Other("reattach the retained Form support and Apply, or Cancel".into()));
    }
    if s.forms_prototype.as_ref().is_some_and(|f| f.tool_original.is_some()) {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    refined_weld::check_replace(s)?;
    let p: params::Create = parse(p)?;
    let result = p.result.map(crate::doc::forms::FormResult::from);
    if s.active_sketch.is_some() {
        return Err(EngineError::Other("finish the active sketch before starting a Form".into()));
    }
    let parameters = solidcraft_feature_forms::primitives::Parameters {
        kind: p.primitive,
        dimensions: p.dimensions.unwrap_or([p.size; 3]),
        segments: p.segments.unwrap_or([p.spans; 3]),
        radii: p.radii.unwrap_or([p.size / 2.0, p.size / 5.0]),
        path: p.path.unwrap_or_default().into_iter().map(|p| solidcraft_kernel::api::Vec3::new(p[0], p[1], p[2])).collect(),
    };
    let mut f = crate::forms_prototype::Form::create_parameters(parameters, p.levels)?;
    f.authoring_component = s.active_component;
    f.authoring_path = s.active_occurrence_path.clone();
    if let Some(current) = &mut s.forms_prototype {
        current.replace_primitive(f);
    } else {
        s.forms_prototype = Some(Box::new(f));
    }
    if let Some(form) = s.forms_prototype.as_mut().filter(|_| result.is_some()) {
        form.set_result(result);
    }
    Ok(s.forms_prototype.as_ref().map_or_else(|| json!({"active":false}), |f| f.inspect()))
}
fn match_state(s: &Session) -> Result<crate::doc::ModelState> {
    let before = s.forms_prototype.as_ref().and_then(|f| f.editing_feature).map_or_else(|| s.model.state(), |id| s.model.state_before(id));
    let mut document = std::borrow::Cow::Borrowed(s.doc.as_ref());
    if !s.pending_moves.is_empty() {
        for occurrence in &mut document.to_mut().occurrences {
            if let Some(matrix) = s.pending_moves.get(&occurrence.id) {
                occurrence.transform = *matrix;
            }
        }
    }
    Ok(crate::doc::world_state(&document, &before)?)
}
fn surface(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    surface_with_mode(s, p, false)
}
fn surface_repair(s: &mut Session, p: &Value) -> Result<Value> {
    surface_with_mode(s, p, true)
}
fn surface_with_mode(s: &mut Session, p: &Value, retained: bool) -> Result<Value> {
    let args: params::Surface = parse(p)?;
    if s.active_sketch.is_some() {
        return Err(EngineError::Other("finish the sketch before creating a Form Surface".into()));
    }
    if s.forms_prototype.as_ref().is_some_and(|f| f.tool_original.is_some()) {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    let state = match_state(s)?;
    let body = state.body(&args.body).ok_or_else(|| EngineError::Other("the Form Surface source body is missing".into()))?;
    let repairing = s.forms_prototype.as_ref().is_some_and(|form| form.repair.is_some());
    if repairing || args.reattach.is_some() {
        if !repairing || !retained {
            return Err(EngineError::Other("start an explicit retained Surface reattachment preview first".into()));
        }
        let mapping = args.reattach.ok_or_else(|| EngineError::Other("choose the Surface U/V swap and reverse mapping explicitly".into()))?;
        let current = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no retained Surface source".into()))?;
        let old = current.profile.as_ref().ok_or_else(|| EngineError::Other("this retained Form requires Match reattachment".into()))?;
        if args.segments != old.segments {
            return Err(EngineError::Other("Surface repair keeps the existing guide counts".into()));
        }
        let mut definition = current.definition();
        let source = crate::doc::forms::SupportRef::face(body, args.face)?;
        let (mut profile, cage) = old.reattach(&definition, &state, source, [mapping.swap, mapping.reverse_u, mapping.reverse_v])?;
        profile.continuity = args.continuity.0;
        profile.partition = args.partition.unwrap_or(old.partition);
        definition.profile = Some(Box::new(profile));
        definition.cage = cage;
        raw_form(s)?.adopt_profile(definition)?;
        return Ok(raw_form(s)?.inspect());
    }
    let (mut profile, cage) = crate::doc::forms::Profile::seed(body, args.face, args.segments, args.continuity.0)?;
    profile.partition = args.partition.unwrap_or_else(|| s.forms_prototype.as_ref().and_then(|f| f.profile.as_ref()).is_none_or(|p| p.partition));
    let mut definition = crate::doc::forms::Definition {
        imported: None,
        pipe: None,
        profile: Some(Box::new(profile)),
        matching: None,
        placement: Default::default(),
        cage,
        parameters: solidcraft_feature_forms::primitives::Parameters {
            kind: "face".into(),
            segments: [args.segments[0], args.segments[1], 1],
            ..Default::default()
        },
        hierarchy: None,
        symmetry: None,
        frozen: Default::default(),
        result: None,
    };
    if let Some(current) = &s.forms_prototype
        && let (Some(old), Some(next)) = (&current.profile, &definition.profile)
        && old.source.same_face(&next.source)
        && old.segments == next.segments
    {
        let continuity = next.continuity;
        let partition = next.partition;
        definition = current.definition();
        if let Some(profile) = &mut definition.profile {
            profile.continuity = continuity;
            profile.partition = partition;
        }
    }
    if let Some(current) = &mut s.forms_prototype {
        current.adopt_profile(definition)?;
    } else {
        let mut form = crate::forms_prototype::Form::from_definition(definition, 2, None)?;
        form.authoring_component = s.active_component;
        form.authoring_path = s.active_occurrence_path.clone();
        s.forms_prototype = Some(Box::new(form));
    }
    Ok(s.forms_prototype.as_ref().map_or_else(|| json!({"active":false}), |f| f.inspect()))
}
fn matching(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    matching_with_mode(s, p, false)
}
fn matching_repair(s: &mut Session, p: &Value) -> Result<Value> {
    matching_with_mode(s, p, true)
}
fn matching_with_mode(s: &mut Session, p: &Value, retained: bool) -> Result<Value> {
    let args: params::Match = parse(p)?;
    let definition = if retained {
        let form = raw_form(s)?;
        if form.repair.is_none() || form.matching.is_none() || form.tool_original.is_some() {
            return Err(EngineError::Other("start a retained Match reattachment preview first".into()));
        }
        form.definition()
    } else {
        form(s)?.definition()
    };
    if definition.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap()) {
        return Err(EngineError::Other("Match on a Form with a derived cap is not supported yet".into()));
    }
    if definition.symmetry.as_ref().is_some_and(|symmetry| symmetry.circular.is_some()) {
        return Err(EngineError::Other("Match keeps a mirror symmetry only; turn circular symmetry off before Match".into()));
    }
    if definition.hierarchy.as_ref().is_some_and(|h| h.has_boundary_collapse()) {
        return Err(EngineError::Other("Match requires an untrimmed Form before Collapse".into()));
    }
    let state = match_state(s)?;
    let body = state.body(&args.body).ok_or_else(|| EngineError::Other("Match support body is missing or follows the edited Form".into()))?;
    let source = match (args.face, args.edges) {
        (Some(face), None) if !args.wire_from_face => crate::doc::forms::SupportRef::face(body, face)?,
        (Some(face), None) => {
            crate::kernel::face_geometry(&body.body, face)?;
            let edges = crate::kernel::face_boundaries(&body.body, face)?
                .into_iter()
                .flatten()
                .map(|boundary| boundary.edge)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            crate::doc::forms::SupportRef::wire(body, &edges)?
        }
        (None, Some(edges)) => crate::doc::forms::SupportRef::wire(body, &edges)?,
        _ => return Err(EngineError::Other("select exactly one support face or closed edge wire".into())),
    };
    let mut tolerances = solidcraft_feature_forms::matching::Tolerances::default();
    if let Some(v) = args.position_mm {
        tolerances.position_mm = v;
    }
    if let Some(v) = args.tangent_deg {
        tolerances.tangent_deg = v;
    }
    if let Some(v) = args.curvature_relative {
        tolerances.curvature_relative = v;
    }
    let request = crate::doc::forms::MatchRequest { adjacent_faces: args.adjacent_faces, source, edge: args.edge, order: args.order.0, tolerances };
    let (definition, report) = crate::doc::forms::Matching::attach(&definition, &state, request, args.tolerance.unwrap_or(0.01))?;
    let form = raw_form(s)?;
    form.apply_matching(definition, report)?;
    Ok(form.inspect())
}
fn active_tolerance(s: &Session, requested: Option<f64>) -> Result<f64> {
    tolerance_or(s, requested, 0.01)
}
/// The tolerance Finish fits at: the requested one, else the staged or saved one, else the app's
/// Forms CAD tolerance default, as the Finish button passes it. Edits keep their 0.01 mm fallback.
fn finish_fit_tolerance(s: &Session, requested: Option<f64>) -> Result<f64> {
    tolerance_or(s, requested, crate::forms_prototype::DEFAULT_FINISH_TOLERANCE_MM)
}
fn tolerance_or(s: &Session, requested: Option<f64>, fallback: f64) -> Result<f64> {
    let current = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    let saved_tolerance = current.editing_feature.and_then(|id| s.doc.feature(id)).and_then(|feature| match &feature.kind {
        crate::doc::FeatureKind::Form { tolerance, .. } => Some(tolerance.as_str()),
        _ => None,
    });
    requested.map_or_else(
        || {
            current
                .finish_options
                .tolerance
                .as_deref()
                .or(saved_tolerance)
                .map(|text| crate::forms_prototype::finish_tolerance(s, text))
                .unwrap_or(Ok(fallback))
        },
        |value| {
            if value.is_finite() && (1e-6..=1.0).contains(&value) {
                Ok(value)
            } else {
                Err(EngineError::Other("Form CAD tolerance must be between 0.000001 and 1 mm".into()))
            }
        },
    )
}
fn parameters(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::Parameters = parse(p)?;
    let tolerance = active_tolerance(s, args.tolerance)?;
    let current = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    let source_state = current.matching.as_ref().map(|_| match_state(s)).transpose()?;
    let mut parameters = current.parameters.clone();
    if let Some(value) = args.dimensions {
        parameters.dimensions = value;
    }
    if let Some(value) = args.segments {
        parameters.segments = value;
    }
    if let Some(value) = args.radii {
        parameters.radii = value;
    }
    if let Some(value) = args.path {
        parameters.path = value.into_iter().map(|p| solidcraft_kernel::api::Vec3::new(p[0], p[1], p[2])).collect();
    }
    let current = form(s)?;
    current.set_parameters(parameters, tolerance, |definition| {
        let (resolved, match_report) = if let (Some(matching), Some(state)) = (&definition.matching, &source_state) {
            let (resolved, report) = matching.recompute(definition, state, tolerance)?;
            (resolved, Some(report))
        } else {
            (definition.clone(), None)
        };
        let mut local = resolved.clone();
        // Measuring the world-space AABB and rotating it back would lose the
        // local-axis extents. Fit the actual source in its local authoring frame.
        local.placement = Default::default();
        let (body, _) = crate::doc::forms::convert(&local, tolerance)?;
        Ok(crate::forms_prototype::DimensionShape { definition: resolved, bounds: body.exact_bounds()?, match_report })
    })?;
    Ok(current.inspect())
}
fn refine(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::Refine = parse(p)?;
    refine_form(s, |f| f.refine(&args.faces, args.counts))
}
fn refine_form(s: &mut Session, edit: impl FnOnce(&mut crate::forms_prototype::Form) -> Result<()>) -> Result<Value> {
    if form(s)?.matching.is_some() {
        let state = match_state(s)?;
        form(s)?.refine_with_match(&state, edit)?;
    } else {
        let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
        edit_with_derived_fit(form(s)?, tolerance, edit)?;
    }
    Ok(form(s)?.inspect())
}
fn insert_edge(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::InsertEdge = parse(p)?;
    if args.axis > 1 {
        return Err(EngineError::Other("insert axis must be U or V".into()));
    }
    refine_form(s, |f| f.refine(&[args.face], if args.axis == 0 { [2, 1] } else { [1, 2] }))
}
fn insert_points(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::InsertPoints = parse(p)?;
    let points: Vec<_> = args.points.into_iter().map(|p| (p.edge, p.fraction)).collect();
    let tolerance = active_tolerance(s, args.tolerance)?;
    let state = if s.forms_prototype.as_ref().is_some_and(|f| f.matching.is_some()) { Some(match_state(s)?) } else { None };
    let current = form(s)?;
    edit_with_derived_fit(current, Some(tolerance), |f| f.insert_points(&points, state.as_ref(), tolerance))?;
    Ok(current.inspect())
}
fn insert_loop(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::InsertLoop = parse(p)?;
    if s.forms_prototype.as_ref().is_some_and(|f| f.hierarchy.is_some()) {
        let requested = match &args {
            params::InsertLoop::Edge(args) => args.tolerance,
            params::InsertLoop::Face(args) => args.tolerance,
        };
        let tolerance = active_tolerance(s, requested)?;
        let state = if s.forms_prototype.as_ref().is_some_and(|f| f.matching.is_some()) { Some(match_state(s)?) } else { None };
        let f = form(s)?;
        edit_with_derived_fit(f, Some(tolerance), |f| match args {
            params::InsertLoop::Edge(args) => f.insert_hierarchical_loop(args.edge, args.fraction, state.as_ref(), tolerance),
            params::InsertLoop::Face(args) => f.insert_hierarchical_loop_from_leaf(args.face, args.axis, state.as_ref(), tolerance),
        })?;
        return Ok(f.inspect());
    }
    let params::InsertLoop::Edge(args) = args else { return Err(EngineError::Other("a face/axis loop requires a Form hierarchy".into())) };
    if args.tolerance.is_some() {
        active_tolerance(s, args.tolerance)?;
    }
    let f = form(s)?;
    let seams = f.insert_loop(args.edge, args.fraction)?;
    let mut reply = f.inspect();
    reply["loop_seams"] = json!(seams.into_iter().map(|[a, b]| [a.min(b), a.max(b)]).collect::<Vec<_>>());
    Ok(reply)
}
fn extrude_drag(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::ExtrudeDrag = parse(p)?;
    if args.surface {
        let state = if form(s)?.matching.is_some() { Some(match_state(s)?) } else { None };
        let f = form(s)?;
        f.extrude_surface_drag(
            state.as_ref(),
            &args.faces,
            &args.edges,
            solidcraft_kernel::api::Vec3::new(args.displacement[0], args.displacement[1], args.displacement[2]),
            args.checkpoint,
        )?;
        return Ok(f.inspect());
    }
    if form(s)?.matching.is_some() {
        let state = match_state(s)?;
        let f = form(s)?;
        f.extrude_drag_with_match(
            &state,
            &args.faces,
            &args.edges,
            solidcraft_kernel::api::Vec3::new(args.displacement[0], args.displacement[1], args.displacement[2]),
            args.checkpoint,
        )?;
        return Ok(f.inspect());
    }
    let f = form(s)?;
    f.extrude_drag(
        &args.faces,
        &args.edges,
        solidcraft_kernel::api::Vec3::new(args.displacement[0], args.displacement[1], args.displacement[2]),
        args.checkpoint,
    )?;
    Ok(f.inspect())
}
fn project(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_feature_forms::projection::{Projection, project};
    let args: params::Project = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    let controls;
    let source = match args.points {
        params::ProjectionPoints::Control => {
            controls = form.control_positions();
            &controls
        }
        params::ProjectionPoints::Surface => &form.surface.vertices,
    };
    if args.vertices.len() > source.len() {
        return Err(EngineError::Other("too many selected Form vertices".into()));
    }
    let unique: std::collections::BTreeSet<_> = args.vertices.iter().copied().collect();
    if unique.len() != args.vertices.len() {
        return Err(EngineError::Other("select distinct Form vertices".into()));
    }
    let points: Vec<_> = args
        .vertices
        .iter()
        .map(|&i| source.get(i).copied().ok_or_else(|| EngineError::Other("invalid Form vertex".into())))
        .collect::<Result<_>>()?;
    let tool = match args.tool {
        params::ProjectionTool::Flatten => Projection::Plane,
        params::ProjectionTool::Straighten => Projection::Line,
    };
    let vector = |p: [f64; 3]| solidcraft_kernel::api::Vec3::new(p[0], p[1], p[2]);
    let positions: Vec<_> = project(&points, tool, args.direction.map(vector), args.origin.map(vector))
        .map_err(|e| EngineError::Other(e.to_string()))?
        .into_iter()
        .map(|p| [p.x, p.y, p.z])
        .collect();
    // Frozen points stay; they only help place the plane or line. Left in, a projection that moves
    // every point by one map would place the whole Form, frozen points included.
    let (vertices, positions) = form.without_frozen(&args.vertices, &positions)?;
    edit_with_derived_fit(form, tolerance, |form| match args.points {
        params::ProjectionPoints::Control => form.set(&vertices, &positions, true),
        params::ProjectionPoints::Surface => form.set_surface(&vertices, &positions, true),
    })?;
    Ok(form.inspect())
}
fn smooth(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_feature_forms::smooth::{Smoothing, smooth_points};
    let args: params::Smooth = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    let surface = matches!(args.points, params::ProjectionPoints::Surface);
    // The Form's own points come first in both.
    let points = if surface { form.surface.vertices.clone() } else { form.control_positions() };
    let weights = args.weights.unwrap_or_else(|| vec![1.0; args.vertices.len()]);
    // Checked here, before the mirror sides share the larger weight.
    if weights.len() != args.vertices.len() || weights.iter().any(|weight| !(0.0..=1.0).contains(weight)) {
        return Err(EngineError::Other("give one weight from 0 to 1 per point".into()));
    }
    let asked = form.editable_points(&args.vertices)?;
    // Every point at full weight when none is given, else each given point at its own.
    let mut moving: std::collections::BTreeMap<usize, f64> =
        if args.vertices.is_empty() { asked.into_iter().map(|id| (id, 1.0)).collect() } else { args.vertices.iter().copied().zip(weights).collect() };
    // The mirror image of a point moves as the point does, so that every step is mirrored.
    if let Some(symmetry) = &form.symmetry {
        for (id, weight) in moving.clone() {
            let partner = symmetry.partners.get(id).copied().unwrap_or(id);
            let shared = moving.get(&partner).map_or(weight, |other: &f64| other.max(weight));
            moving.extend([(id, shared), (partner, shared)]);
        }
    }
    // Frozen points stay like the rim of a Form Surface, also between iterations. Left in, a smooth
    // that moves every point by one map (a box shrinks) would place the whole Form with them.
    let fixed = form.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
    let moving: Vec<_> = moving.into_iter().filter(|(id, _)| !fixed.contains(id) && !form.frozen.contains(id)).collect();
    let mode = if args.mode == params::SmoothMode::EvenOut { Smoothing::EvenOut } else { Smoothing::Smooth };
    let moved = smooth_points(&form.cage, form.hierarchy.as_ref(), &points, &moving, mode, args.strength, args.iterations)
        .map_err(|e| EngineError::Other(e.to_string()))?;
    if moved.is_empty() {
        return Err(EngineError::Other(
            "nothing moves: the points are already in place or are held; frozen points, the corners of a rim, sharp points, crease ends and the rim of a Form Surface always stay".into(),
        ));
    }
    let (ids, positions): (Vec<_>, Vec<_>) = moved.into_iter().map(|(id, p)| (id, [p.x, p.y, p.z])).unzip();
    // Surface points, and all points of a refined Form, are solved for, and that edit limits how
    // many points it takes.
    let solved = surface || form.hierarchy.is_some();
    edit_with_derived_fit(form, tolerance, |form| if surface { form.set_surface(&ids, &positions, true) } else { form.set(&ids, &positions, true) })
        .map_err(|e| if solved { EngineError::Other(format!("{e}; {} points would move", ids.len())) } else { e })?;
    Ok(form.inspect())
}
/// The refusal of a slide that leaves every point where it is.
const SLIDE_NOTHING: &str = "nothing moves: the points are held on the mirror plane or on the fixed rim of a Form Surface";
/// How far apart, in mm, the moves of a point and of its copy under the symmetry may lie. The
/// symmetry takes partners up to 2e-6 mm off their images, and a move takes that over from both
/// ends of its edge; a pair that slides differently is far above this.
const SLIDE_MIRRORED: f64 = 1e-5;
/// The share of the shortest edge a distance may reach: the kernel's margin, a millionth short of
/// the edge, as its slide compares it.
const SLIDE_REACH: f64 = 1.0 - 1e-6;
/// A length the kernel takes at most, in mm, for a refusal: rounded down to whole nanometres, and
/// one nanometre less where the number shown reads back above the length, so that it is taken.
fn at_most_mm(longest: f64) -> String {
    use solidcraft_kernel::api::fit::trimmed_mm;
    let nm = (longest * 1e6).floor();
    Some(trimmed_mm(nm / 1e6))
        .filter(|shown| shown.parse::<f64>().is_ok_and(|taken| taken <= longest))
        .unwrap_or_else(|| trimmed_mm((nm - 1.0) / 1e6))
}
/// Refuse a slide that asks a point and one of its copies under the Form's symmetry for moves that
/// are not copies of each other: the edit would put both at the mean of their places, and neither
/// would slide as asked. `from` has where every point starts; the moves are compared in the Form's
/// own frame, where its symmetry is.
fn slide_mirrored(form: &crate::forms_prototype::Form, from: &[solidcraft_kernel::api::Vec3], ids: &[usize], positions: &[[f64; 3]]) -> Result<()> {
    use cad_geom::vec_geom::Vec3Geom;
    use solidcraft_kernel::api::Vec3;
    let Some(symmetry) = &form.symmetry else { return Ok(()) };
    let broken = |e: solidcraft_feature_forms::SubdivisionError| EngineError::Other(e.to_string());
    let map = symmetry.map().map_err(broken)?;
    let mut moves = std::collections::BTreeMap::new();
    for (&id, p) in ids.iter().zip(positions) {
        let start = from.get(id).copied().ok_or_else(|| EngineError::Other(format!("point {id} is not a point of this Form")))?;
        moves.insert(id, form.local_vector(Vec3::new(p[0], p[1], p[2]) - start));
    }
    for (&id, &moved) in &moves {
        for (k, copy) in symmetry.orbit(id).map_err(broken)?.into_iter().enumerate().skip(1) {
            let Some(&copied) = moves.get(&copy) else { continue };
            if copied.dist(map.vector(moved, k)) > SLIDE_MIRRORED {
                return Err(EngineError::Other(if symmetry.circular.is_some() {
                    format!(
                        "point {id} and its turned copy {copy} would slide to places that are not turned copies; slide a path that turns into itself around the axis, or one within one sector"
                    )
                } else {
                    format!(
                        "point {id} and its mirror partner {copy} would slide to places that are not mirror images; slide a path that is its own mirror image, or one on one side of the mirror plane"
                    )
                }));
            }
        }
    }
    Ok(())
}
fn slide_edge(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_feature_forms::slide::{SlideAmount, slide_points};
    let args: params::SlideEdge = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    if form.hierarchy.is_some() {
        return Err(EngineError::Other("Slide Edge requires a base cage without local refinement or dissolved seams".into()));
    }
    // The sign is the side; the kernel takes the size.
    let (amount, back) = match (args.fraction, args.distance) {
        (Some(fraction), None) if fraction.is_finite() && fraction != 0.0 && fraction.abs() < 1.0 => {
            (SlideAmount::Fraction(fraction.abs()), fraction < 0.0)
        }
        (Some(_), None) => return Err(EngineError::Other("the fraction must be above -1 and below 1, and not 0".into())),
        (None, Some(distance)) if distance.is_finite() && distance != 0.0 => (SlideAmount::Distance(distance.abs()), distance < 0.0),
        (None, Some(_)) => return Err(EngineError::Other("the distance must be a length other than 0".into())),
        _ => return Err(EngineError::Other("give either a fraction or a distance to slide by".into())),
    };
    let surface = matches!(args.points, params::ProjectionPoints::Surface);
    // The Form's own points come first in both.
    let points = if surface { form.surface.vertices.clone() } else { form.control_positions() };
    let refused = |e: solidcraft_feature_forms::SubdivisionError| EngineError::Other(e.to_string());
    let rails = form.cage.slide_rails(&args.edges, back, args.path == params::SlidePath::Curved).map_err(refused)?;
    let moved = slide_points(&points, &rails, amount).map_err(refused)?.map_err(|far| {
        EngineError::Other(format!(
            "the distance can be at most {} mm: a millionth short of the shortest edge the points slide along",
            at_most_mm(far.shortest * SLIDE_REACH)
        ))
    })?;
    let (ids, positions): (Vec<_>, Vec<_>) = moved.into_iter().map(|(id, p)| (id, [p.x, p.y, p.z])).unzip();
    // Frozen points stay. Left in, a slide that moves every point by one map would place the whole
    // Form, frozen points included. A selection of frozen points only is refused here, before a
    // solved edit adds its count to the refusal.
    let (ids, positions) = form.without_frozen(&ids, &positions)?;
    slide_mirrored(form, &points, &ids, &positions)?;
    let before = form.revision;
    // Surface points are solved for, and that edit limits how many points it takes.
    edit_with_derived_fit(form, tolerance, |form| if surface { form.set_surface(&ids, &positions, true) } else { form.set(&ids, &positions, true) })
        .map_err(|e| if surface { EngineError::Other(format!("{e}; {} points would move", ids.len())) } else { e })?;
    if form.revision == before {
        return Err(EngineError::Other(SLIDE_NOTHING.into()));
    }
    Ok(form.inspect())
}
fn interpolate(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Interpolate = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    let mut report = None;
    edit_with_derived_fit(form, tolerance, |form| {
        report = Some(form.interpolate(&args.vertices)?);
        Ok(())
    })?;
    let mut reply = form.inspect();
    reply["interpolate"] = json!(report);
    Ok(reply)
}
fn validate(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Validate = parse(p)?;
    Ok(json!(crate::forms_prototype::validation::Input::capture(s)?.check(&args)?))
}
/// Where the active Form's cage is irregular: star points and n-gons of the cage the subdivision
/// runs on, T-points and free edges of the logical cage the user selects on (a point's edges for
/// a T-point counted before dissolved seams or a boundary collapse merged faces). Changes nothing.
fn cage_check(s: &mut Session, p: &Value) -> Result<Value> {
    let _: params::Empty = parse(p)?;
    let form = raw_form(s)?;
    let failed = |e: solidcraft_feature_forms::SubdivisionError| EngineError::Other(format!("cage check: {e}"));
    let layout = form.hierarchy.as_ref().map(|h| h.layout()).transpose().map_err(failed)?;
    let unmerged = form.hierarchy.as_ref().map(|h| h.unmerged_faces()).transpose().map_err(failed)?.flatten();
    let found =
        solidcraft_feature_forms::cage_check::check(&form.cage, &form.logical, layout.as_ref().map(|l| l.owners.as_slice()), unmerged.as_deref())
            .map_err(failed)?;
    Ok(json!(params::CageCheckReply {
        star_points: found
            .star_points
            .into_iter()
            .map(|star| params::CageStarPoint { vertex: star.vertex, valence: star.valence, rim: star.rim })
            .collect(),
        n_gons: found.n_gons.into_iter().map(|n| params::CageNGon { face: n.face, sides: n.sides }).collect(),
        t_points: found.t_points,
        free_edges: found.free_edges,
        open_rims: found.open_rims,
    }))
}

fn finish_options(s: &mut Session, p: &Value) -> Result<Value> {
    let update = crate::forms_prototype::checked_finish_options(parse(p)?)?;
    if let Some(tolerance) = &update.tolerance {
        crate::forms_prototype::finish_tolerance(s, tolerance)?;
    }
    let active = form(s)?;
    active.update_finish_options(update);
    Ok(json!(active.finish_options_reply()))
}
// Named support identity is authoritative. Its original point can legitimately
// be stale after a source edit or a component move; recapturing that hint on every
// Finish would replace a healthy persistent reference with a nearest-face guess.
fn same_support(a: &crate::doc::forms::SupportRef, b: &crate::doc::forms::SupportRef) -> bool {
    use crate::doc::forms::SupportRef;
    match (a, b) {
        (SupportRef::Face { body: a, name: an, .. }, SupportRef::Face { body: b, name: bn, .. }) => a == b && an == bn,
        (SupportRef::Wire { body: a, edges: ae }, SupportRef::Wire { body: b, edges: be }) => {
            a == b && ae.len() == be.len() && ae.iter().zip(be).all(|(a, b)| a.name == b.name)
        }
        _ => false,
    }
}
fn form_support(definition: &crate::doc::forms::Definition) -> Option<&crate::doc::forms::SupportRef> {
    definition.profile.as_ref().map(|p| &p.source).or_else(|| definition.matching.as_ref().map(|m| &m.source))
}
fn form_attachment_changed(old: &crate::doc::FeatureKind, new: &crate::doc::FeatureKind) -> bool {
    use crate::doc::FeatureKind;
    let (FeatureKind::Form { definition: old, .. }, FeatureKind::Form { definition: new, .. }) = (old, new) else { return false };
    let bindings_changed = |a: Option<&crate::doc::forms::support::BoundaryBinding>, b: Option<&crate::doc::forms::support::BoundaryBinding>| {
        // Capturing a certificate when opening a legacy source keeps its old named
        // support. It is not explicit reattachment and needs no hint recapture.
        matches!((a, b), (Some(a), Some(b)) if !a.same_attachment(b))
    };
    match (&old.profile, &new.profile, &old.matching, &new.matching) {
        (Some(a), Some(b), _, _) => {
            !same_support(&a.source, &b.source) || bindings_changed(a.chart.as_ref().map(|c| &c.binding), b.chart.as_ref().map(|c| &c.binding))
        }
        (None, None, Some(a), Some(b)) => !same_support(&a.source, &b.source) || bindings_changed(a.binding.as_ref(), b.binding.as_ref()),
        (None, None, None, None) => false,
        _ => true,
    }
}
fn reattached_face_names(s: &Session, feature: &crate::doc::Feature, kind: &crate::doc::FeatureKind) -> Result<Vec<String>> {
    let state = s.model.state_before(feature.id);
    let mut state = crate::doc::face_point_state(&s.doc, &state, kind, feature.component)?.into_owned();
    if let crate::doc::FeatureKind::Form { definition, .. } = kind
        && let Some(source) = form_support(definition)
    {
        // Coincident independent bodies can have the same pick. The user chose
        // this exact support, so the standard capture helper must see that body.
        state.bodies.retain(|body| body.name == source.body().as_ref());
        if state.bodies.is_empty() {
            return Err(EngineError::Other("the reattached Form support body is missing".into()));
        }
    }
    Ok(crate::doc::face_point_names(&s.doc, &state, kind, feature.component)?)
}
fn commit(s: &mut Session, p: &Value) -> Result<Value> {
    if s.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some()) {
        return super::edit_face::finish_in_form(s, p.get("name"));
    }
    let f = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    let component = f.authoring_component;
    if component != 0 && !s.doc.components.iter().any(|c| c.id == component) {
        return Err(EngineError::Other("the component this Form was started in was deleted: Cancel the Form".into()));
    }
    let path = f.authoring_path.clone();
    let before = (s.active_component, std::mem::replace(&mut s.active_occurrence_path, path));
    s.active_component = component;
    let result = commit_with_component(s, p);
    s.active_component = before.0;
    s.active_occurrence_path = before.1;
    result
}
/// New Component on Finish Form: a new Form is made in a new component under the one it was
/// authored in, and an edited Form moves into or out of the component it started.
fn commit_with_component(s: &mut Session, p: &Value) -> Result<Value> {
    use super::extrude_component::{Change, construct, plan};
    use crate::params::bad;
    const COMMIT_ID: &str = "form.prototype.commit";
    let Some(form) = s.forms_prototype.as_ref() else { return commit_in_author(s, p, &Change::Stay(None)) };
    let mut p = p.clone();
    // A staged New Component applies when the call says nothing about the operation.
    if p.get("operation").is_none()
        && p.get("new_component").is_none()
        && form.finish_options.operation.as_deref() == Some("new_component")
        && let Some(map) = p.as_object_mut()
    {
        map.insert("operation".into(), json!("new_component"));
    }
    let asks = p.get("new_component").and_then(Value::as_bool) == Some(true)
        || p.get("operation").and_then(Value::as_str).is_some_and(crate::doc::Operation::names_new_component);
    if asks {
        if form.profile.is_some() {
            return Err(bad(COMMIT_ID, "Form Surface replaces its source face, so it can't start a new component"));
        }
        if !form.parts.is_empty() || !form.consumed.is_empty() {
            return Err(bad(COMMIT_ID, "New Component takes one Form: finish object-level Unweld or Weld as New Body"));
        }
        // New Component makes new bodies, whatever operation was staged.
        if p.get("operation").is_none()
            && let Some(map) = p.as_object_mut()
        {
            map.insert("operation".into(), json!("new_component"));
        }
    }
    match form.editing_feature {
        Some(id) => {
            let change = plan(&s.doc, id, &mut p, COMMIT_ID)?;
            commit_in_author(s, &p, &change)
        }
        None => construct(s, &p, COMMIT_ID, |s, p| commit_in_author(s, p, &Change::Stay(None))),
    }
}
fn commit_in_author(s: &mut Session, p: &Value, ownership: &super::extrude_component::Change) -> Result<Value> {
    if s.forms_prototype.as_ref().is_some_and(|f| f.tool_original.is_some()) {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    let args: params::Commit = parse(p)?;
    let form = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    if form.repair.is_some() {
        return Err(EngineError::Other("reattach the retained Form support and Apply before Finish".into()));
    }
    let tolerance = finish_fit_tolerance(s, args.tolerance)?;
    let mut definition = form.definition();
    pipe::recompute(s, &mut definition, form.authoring_component, form.editing_feature)?;
    if let Some(matching) = &definition.matching {
        definition = matching.recompute(&definition, &match_state(s)?, tolerance)?.0;
    }
    if let Some(profile) = &definition.profile {
        let (profile, cage) = profile.recompute(&definition, &match_state(s)?)?;
        definition.profile = Some(Box::new(profile));
        definition.cage = cage;
    }
    // A solid Form's cage is closed by Finish; the edits before it may leave openings.
    crate::doc::forms::check_result(&definition)?;
    if let Some(feature) = form.editing_feature.and_then(|id| s.doc.feature(id)) {
        let frame = if feature.component == s.active_component { s.active_component_frame() } else { s.doc.component_transform(feature.component) };
        let inverse = crate::doc::mat_inverse(&frame).ok_or_else(|| EngineError::Other("the Form component frame is not invertible".into()))?;
        definition.placement = crate::doc::forms::Placement::from_matrix(&crate::doc::mat_mul(&inverse, &definition.placement.matrix()))?;
        if let Some(matching) = &mut definition.matching {
            matching.transform_picks(&inverse);
        }
        if let Some(profile) = &mut definition.profile {
            profile.transform_picks(&inverse);
        }
        if let Some(pipe) = &mut definition.pipe {
            pipe.transform_picks(&inverse);
        }
    }
    let previous = form.editing_feature.and_then(|id| s.doc.feature(id)).and_then(|f| match &f.kind {
        crate::doc::FeatureKind::Form { tolerance, operation, targets, .. } => Some((tolerance.clone(), *operation, targets.clone())),
        _ => None,
    });
    let mut operation = args
        .operation
        .as_deref()
        .or(form.finish_options.operation.as_deref())
        .map(crate::doc::Operation::parse)
        .unwrap_or(Some(previous.as_ref().map_or(crate::doc::Operation::NewBody, |p| p.1)))
        .ok_or_else(|| {
            let asked: String = args.operation.as_deref().unwrap_or_default().chars().take(40).collect();
            crate::params::bad("form.prototype.commit", format!("`operation` `{asked}` is not new, join, cut, intersect or new_component"))
        })?;
    if definition.profile.is_some() {
        if args.operation.is_some() && operation != crate::doc::Operation::NewBody {
            return Err(EngineError::Other("Form Surface replaces its source face; choose New Body instead of a boolean operation".into()));
        }
        operation = crate::doc::Operation::NewBody;
    }
    if (!form.parts.is_empty() || !form.consumed.is_empty()) && operation != crate::doc::Operation::NewBody {
        return Err(EngineError::Other("object-level Unweld and Weld require standalone New Body Forms".into()));
    }
    let editing_feature = form.editing_feature;
    let welded_source = editing_feature.filter(|&id| refined_weld::attached(&s.doc, id));
    if let Some(id) = welded_source {
        refined_weld::check_source_edit(&s.doc, id, &definition, operation)?;
        if !form.parts.is_empty() || !form.consumed.is_empty() {
            return Err(EngineError::Other("remove the refined Weld before staging other objects with its Form source".into()));
        }
    }
    let parts = form.parts.clone();
    let author = form.authoring_component;
    let imported_name = form.imported.as_ref().map(|i| i.object.clone());
    let consumed = form.consumed.clone();
    for (&id, saved) in &consumed {
        if s.doc.feature(id) != Some(saved.as_ref()) {
            return Err(EngineError::Other("a Form selected for Weld changed; undo the weld and select it again".into()));
        }
    }
    let references = weld_references::prepare(s, &consumed)?;
    let refined_split = !parts.is_empty() && definition.hierarchy.as_ref().is_some_and(|h| h.has_detached_material());
    let refined_collapse = editing_feature.is_some() && definition.hierarchy.as_ref().is_some_and(|h| h.has_boundary_collapse());
    let fit_tolerance = args
        .tolerance
        .map(|v| format!("{v} mm").into())
        .or_else(|| form.finish_options.tolerance.as_ref().map(|text| text.clone().into()))
        .unwrap_or_else(|| previous.as_ref().map_or_else(|| crate::forms_prototype::DEFAULT_FINISH_TOLERANCE.into(), |p| p.0.clone()));
    let kind = crate::doc::FeatureKind::Form {
        definition: Box::new(definition),
        tolerance: fit_tolerance.clone(),
        operation,
        targets: if p.get("targets").is_none() {
            previous.map(|p| p.2).unwrap_or_default()
        } else {
            args.targets.into_iter().map(Into::into).collect()
        },
    };
    let recaptured = editing_feature
        .and_then(|id| s.doc.feature(id))
        .filter(|feature| form_attachment_changed(&feature.kind, &kind))
        .map(|feature| reattached_face_names(s, feature, &kind))
        .transpose()?;
    let before_replay =
        (recaptured.is_some() || welded_source.is_some() || refined_split || refined_collapse).then(|| (s.doc.clone(), s.model.clone()));
    for &id in consumed.keys() {
        s.doc_mut().delete_feature(id)?;
    }
    let mut result = if let Some(id) = editing_feature {
        let feature =
            s.doc_mut().features.iter_mut().find(|f| f.id == id).ok_or_else(|| EngineError::Other("the edited Form feature was removed".into()))?;
        feature.kind = kind;
        if let Some(names) = recaptured {
            feature.face_names = names;
        }
        // Moves the Form between components first: a Join or Cut leaving its component only
        // evaluates once it is back with its targets.
        super::extrude_component::apply(s, id, ownership, None, "form.prototype.commit")?;
        s.refresh();
        if let Some(error) = s.model.result(id).and_then(|r| r.error.as_ref()) {
            return Err(EngineError::Other(error.clone()));
        }
        json!({"feature":id})
    } else {
        let mut named = p.clone();
        if named.get("name").is_none()
            && let Some(imported_name) = imported_name
        {
            named["name"] = json!(imported_name);
        }
        pipe::add_feature(s, &named, kind, author)?
    };
    let mut made = Vec::new();
    for part in parts.values() {
        let kind = crate::doc::FeatureKind::Form {
            definition: Box::new(part.definition.as_ref().clone()),
            tolerance: fit_tolerance.clone(),
            operation: crate::doc::Operation::NewBody,
            targets: Vec::new(),
        };
        let child = pipe::add_feature(s, &json!({"name":part.name}), kind, author)?;
        made.push(child.get("feature").cloned().ok_or_else(|| EngineError::Other("new Form did not return its identity".into()))?);
    }
    if !made.is_empty() {
        result["parts"] = Value::Array(made);
    }
    let joined = result.get("feature").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("new Form did not return its identity".into()))?;
    references.apply(s, joined)?;
    if let Some((document, model)) = before_replay {
        let broken = super::edit::newly_broken_in_history(&document, &model, &s.doc, &s.model);
        if !broken.is_empty() {
            let operation = if refined_split {
                "finishing refined Unweld"
            } else if refined_collapse {
                "finishing refined Collapse"
            } else if welded_source.is_some() {
                "finishing the welded Form"
            } else {
                "reattaching the Form"
            };
            return Err(EngineError::Other(format!(
                "{operation} would break: {}",
                broken.into_iter().map(|(name, error)| format!("{name}: {error}")).collect::<Vec<_>>().join("; ")
            )));
        }
    }
    s.forms_prototype = None;
    Ok(result)
}
/// The width an inset is given: a share or millimetres, exactly one of them.
fn inset_width(args: &params::Topology) -> Result<solidcraft_feature_forms::inset::InsetWidth> {
    use solidcraft_feature_forms::inset::InsetWidth;
    match args.fraction {
        Some(fraction) if args.distance == 0.0 => Ok(InsetWidth::Share(fraction)),
        None if args.distance != 0.0 => Ok(InsetWidth::Length(args.distance)),
        _ => Err(crate::params::bad("form.prototype.topology", "Inset Faces takes either `fraction` or `distance` as its width, above 0")),
    }
}
fn topology(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let mut args: params::Topology = parse(p)?;
    let new_cap = matches!(&args.fill_mode, params::FillMode::NewCap);
    if new_cap && args.tool != "fill_hole" {
        return Err(EngineError::Other("New cap is a Fill Hole mode".into()));
    }
    if (args.fraction.is_some() || args.each) && args.tool != "inset_faces" {
        return Err(crate::params::bad(
            "form.prototype.topology",
            "`fraction` and `each` belong to Inset Faces; only the inset_faces tool takes them",
        ));
    }
    if args.picked && args.tool != "bridge" {
        return Err(crate::params::bad("form.prototype.topology", "`picked` joins only the picked edges in a Bridge; only the bridge tool takes it"));
    }
    if matches!(args.tool.as_str(), "extrude_faces" | "extrude_edges") && form(s)?.matching.is_some() {
        let state = match_state(s)?;
        let form = form(s)?;
        let displacement = solidcraft_kernel::api::Vec3::new(args.displacement[0], args.displacement[1], args.displacement[2]);
        if args.tool == "extrude_faces" {
            form.extrude_once_with_match(&state, &args.faces, &[], displacement)?;
        } else {
            form.extrude_once_with_match(&state, &[], &args.edges, displacement)?;
        }
        return Ok(form.inspect());
    }
    let hierarchy = s.forms_prototype.as_ref().and_then(|form| form.hierarchy.as_ref());
    if args.within.is_some() {
        if args.tool != "weld" {
            return Err(crate::params::bad("form.prototype.topology", "`within` is the Weld distance; only the weld tool takes it"));
        }
        if hierarchy.is_some() {
            return Err(EngineError::Other("Weld within a distance requires a base cage without local refinement".into()));
        }
    }
    if args.tool == "inset_faces" && hierarchy.is_some() {
        return Err(EngineError::Other("Inset Faces requires a base cage without local refinement or dissolved seams".into()));
    }
    let deleting_cap = hierarchy.filter(|_| args.tool == "delete_faces").and_then(|h| args.faces.iter().copied().find(|&id| h.is_quad_cap_face(id)));
    let refined_erase = args.tool == "erase_and_fill" && hierarchy.is_some();
    let refined_collapse = args.tool == "weld" && hierarchy.is_some();
    if hierarchy.is_some_and(|h| h.has_boundary_collapse())
        && matches!(args.tool.as_str(), "bridge" | "thicken" | "unweld" | "erase_and_fill" | "fill_hole" | "extrude_faces" | "extrude_edges")
    {
        return Err(EngineError::Other("this topology tool requires an untrimmed Form before Collapse".into()));
    }
    let qualified_tolerance = (deleting_cap.is_some() || refined_erase || refined_collapse || (args.tool == "fill_hole" && hierarchy.is_some()))
        .then(|| active_tolerance(s, args.tolerance))
        .transpose()?;
    let derived_edit_tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let form = form(s)?;
    if form.profile.is_some() {
        return Err(EngineError::Other("Form Surface keeps its fixed source boundary and guide grid".into()));
    }
    if args.tool == "delete_edges" {
        if !args.faces.is_empty() {
            return Err(EngineError::Other("Delete Edges takes edges and points; delete faces with Delete Faces".into()));
        }
        // The edges between the picked points go too. They are taken before mirroring, so a loop and
        // its mirror image stay apart even where they are neighbours. On a refined Form they are the
        // visible edges, not those of the finest cage.
        let cage = if form.hierarchy.is_some() { &form.logical } else { &form.cage };
        args.edges = cage.with_edges_between(&args.edges, &args.vertices);
    }
    if args.tool == "bevel_edges" {
        if form.hierarchy.is_some() {
            return Err(EngineError::Other("Bevel Edge requires a base cage without local refinement or dissolved seams".into()));
        }
        if !args.faces.is_empty() || !args.vertices.is_empty() {
            return Err(EngineError::Other("Bevel Edge takes edges; select the edges to bevel".into()));
        }
    }
    if args.tool == "add_face" {
        if form.hierarchy.is_some() {
            return Err(EngineError::Other("Add Face requires a base cage without local refinement or dissolved seams".into()));
        }
        if !args.faces.is_empty() || !args.edges.is_empty() {
            return Err(EngineError::Other("Add Face takes only points: 3 or 4 of them, in order around the new face".into()));
        }
        // The points go in the order picked, so they are not mirrored here as the other tools' are.
        let cage = match &form.symmetry {
            Some(symmetry) => form.cage.add_mirrored_face(&args.vertices, symmetry),
            None => form.cage.add_face(&args.vertices),
        }
        .map_err(|e| EngineError::Other(e.to_string()))?;
        // A new face keeps every point and its number, frozen points too.
        form.replace_cage(cage, None)?;
        return Ok(form.inspect());
    }
    if args.tool == "spin_edge" {
        if form.hierarchy.is_some() {
            return Err(EngineError::Other("Spin Edge requires a base cage without local refinement or dissolved seams".into()));
        }
        if !args.faces.is_empty() || !args.vertices.is_empty() {
            return Err(EngineError::Other("Spin Edge takes only edges".into()));
        }
        // A mirror image turns the other way, so the edges are not mirrored here as the other tools' are.
        let (cage, spun) = form.cage.spin_edges(&args.edges, form.symmetry.as_ref()).map_err(|e| EngineError::Other(e.to_string()))?;
        form.replace_cage(cage, None)?;
        let mut reply = form.inspect();
        reply["spun_edges"] = json!(spun);
        return Ok(reply);
    }
    if refined_collapse {
        let [first, second] = args.vertices.as_slice() else {
            return Err(EngineError::Other("select exactly two endpoints of one free side".into()));
        };
        if !args.edges.is_empty() || !args.faces.is_empty() {
            return Err(EngineError::Other("select only the two Collapse endpoints".into()));
        }
        let tolerance = qualified_tolerance.ok_or_else(|| EngineError::Other("missing refined Collapse tolerance".into()))?;
        form.collapse_boundary([*first, *second], tolerance)?;
        return Ok(form.inspect());
    }
    if let Some(cap) = deleting_cap {
        if args.faces != [cap] || !args.edges.is_empty() || !args.vertices.is_empty() {
            return Err(EngineError::Other("select only the quad cap face to delete it".into()));
        }
        let tolerance = qualified_tolerance.ok_or_else(|| EngineError::Other("missing quad cap removal tolerance".into()))?;
        form.delete_logical_faces_at_tolerance(&[cap], tolerance)?;
        return Ok(form.inspect());
    }
    if refined_erase {
        if !args.edges.is_empty() || !args.vertices.is_empty() {
            return Err(EngineError::Other("select only faces of one four-sided interior region to erase and fill".into()));
        }
        let tolerance = qualified_tolerance.ok_or_else(|| EngineError::Other("missing refined Erase and Fill tolerance".into()))?;
        form.erase_and_fill_logical(&args.faces, tolerance)?;
        return Ok(form.inspect());
    }
    if new_cap {
        let tolerance = qualified_tolerance.ok_or_else(|| EngineError::Other("New cap requires a refined Form".into()))?;
        if form.symmetry.is_some() || form.matching.is_some() {
            return Err(EngineError::Other("New cap requires a Form without Match or symmetry".into()));
        }
        if !args.faces.is_empty()
            || args.edges.len() > 256
            || args.vertices.len() > 256
            || args.edges.iter().any(|edge| edge[0] == edge[1])
            || args.edges.iter().map(|&[a, b]| [a.min(b), a.max(b)]).collect::<std::collections::BTreeSet<_>>().len() != args.edges.len()
            || args.vertices.iter().collect::<std::collections::BTreeSet<_>>().len() != args.vertices.len()
        {
            return Err(EngineError::Other("pick distinct edges or points on one four-sided opening for New cap".into()));
        }
        form.author_logical_cap(&args.edges, &args.vertices, tolerance)?;
        return Ok(form.inspect());
    }
    let preserve_topology = form.hierarchy.is_some() || form.symmetry.is_some();
    if preserve_topology && matches!(args.tool.as_str(), "extrude_faces" | "extrude_edges") {
        let displacement = solidcraft_kernel::api::Vec3::new(args.displacement[0], args.displacement[1], args.displacement[2]);
        if args.tool == "extrude_faces" {
            form.extrude_once(&args.faces, &[], displacement)?;
        } else {
            form.extrude_once(&[], &args.edges, displacement)?;
        }
        return Ok(form.inspect());
    }
    // Bridge and Weld mirror their picks themselves: what is joined depends on where the picks lie.
    // So Bridge runs here, ahead of the tools that get their picks mirrored, with symmetry or without.
    if args.tool == "bridge" {
        use solidcraft_feature_forms::topology_tools::{BridgeOptions, MAX_BRIDGE_SEGMENTS};
        if !(1..=MAX_BRIDGE_SEGMENTS).contains(&args.segments) {
            return Err(crate::params::bad(
                "form.prototype.topology",
                format!("`segments` must be a whole number from 1 to {MAX_BRIDGE_SEGMENTS}, not {}", args.segments),
            ));
        }
        if !(0.0..=1.0).contains(&args.blend) {
            return Err(crate::params::bad("form.prototype.topology", format!("`blend` must be a number from 0 to 1, not {}", args.blend)));
        }
        let options = BridgeOptions { segments: args.segments, offset: args.offset, blend: args.blend };
        if args.picked {
            if form.hierarchy.is_some() {
                return Err(EngineError::Other(
                    "a bridge between picked edges requires a base cage without local refinement or dissolved seams".into(),
                ));
            }
            if !args.vertices.is_empty() || !args.faces.is_empty() {
                return Err(EngineError::Other("a bridge between picked edges takes only edges".into()));
            }
            let cage = form.cage.bridge_edges(&args.edges, options, form.symmetry.as_ref()).map_err(|e| EngineError::Other(e.to_string()))?;
            // The new faces and points come last, so every point keeps its number.
            form.replace_cage(cage, None)?;
            return Ok(form.inspect());
        }
        form.bridge_boundaries(&args.edges, &args.vertices, options)?;
        return Ok(form.inspect());
    }
    // Weld within a distance has no symmetric version: it goes on to the refusal below.
    if let Some(symmetry) = form.symmetry.as_ref().filter(|_| args.tool == "weld" && args.within.is_none()) {
        let (cage, map) = form.cage.weld_symmetric_with_map(&args.vertices, symmetry).map_err(|e| EngineError::Other(e.to_string()))?;
        form.replace_cage(cage, Some(&map))?;
        return Ok(form.inspect());
    }
    if form.symmetry.is_some()
        && !matches!(
            args.tool.as_str(),
            "crease"
                | "uncrease"
                | "delete_faces"
                | "delete_edges"
                | "bevel_edges"
                | "dissolve"
                | "subdivide"
                | "fill_hole"
                | "erase_and_fill"
                | "thicken"
                | "inset_faces"
        )
    {
        return Err(EngineError::Other("disable symmetry before changing topology; mirrored topology edits are not implemented yet".into()));
    }
    if let Some(symmetry) = &form.symmetry {
        let mut edges = args.edges.clone();
        let mut vertices = args.vertices.clone();
        let image = |v| symmetry.image(v).map_err(|e| EngineError::Other(e.to_string()));
        for &[mut a, mut b] in &args.edges {
            for _ in 1..symmetry.order() {
                (a, b) = (image(a)?, image(b)?);
                edges.push([a, b]);
            }
        }
        for &v in &args.vertices {
            vertices.extend(symmetry.orbit(v).map_err(|e| EngineError::Other(e.to_string()))?);
        }
        edges.iter_mut().for_each(|e| e.sort_unstable());
        edges.sort_unstable();
        edges.dedup();
        vertices.sort_unstable();
        vertices.dedup();
        args.edges = edges;
        args.vertices = vertices;
    }
    args.faces = form.mirror_face_selection(&args.faces)?;
    if args.tool == "subdivide" {
        edit_with_derived_fit(form, derived_edit_tolerance, |form| form.refine(&args.faces, [2, 2]))?;
        return Ok(form.inspect());
    }
    if form.hierarchy.is_some() && matches!(args.tool.as_str(), "crease" | "uncrease") {
        edit_with_derived_fit(form, derived_edit_tolerance, |form| {
            form.hierarchical_creases(&args.edges, &args.vertices, if args.tool == "crease" { args.distance } else { 0.0 })
        })?;
        return Ok(form.inspect());
    }
    if args.tool == "delete_faces" && form.hierarchy.is_some() {
        edit_with_derived_fit(form, derived_edit_tolerance, |form| form.delete_logical_faces(&args.faces))?;
        return Ok(form.inspect());
    }
    if args.tool == "delete_edges" && form.hierarchy.is_some() {
        edit_with_derived_fit(form, derived_edit_tolerance, |form| form.delete_logical_edges(&args.edges, &args.vertices))?;
        return Ok(form.inspect());
    }
    if args.tool == "dissolve" {
        edit_with_derived_fit(form, derived_edit_tolerance, |form| form.dissolve_logical_edges(&args.edges))?;
        return Ok(form.inspect());
    }
    if let Some(tolerance) = qualified_tolerance {
        let single = match args.fill_mode {
            params::FillMode::Automatic => false,
            params::FillMode::Single => true,
            params::FillMode::Minimal | params::FillMode::ReducedStar | params::FillMode::NewCap => {
                return Err(EngineError::Other("refined Fill Hole supports Automatic, Single and New cap".into()));
            }
        };
        form.restore_logical_holes(&args.edges, &args.vertices, single, tolerance)?;
        return Ok(form.inspect());
    }
    if let Some(distance) = args.within {
        let (cage, map, count) = form.cage.weld_within_with_map(&args.vertices, distance).map_err(|e| EngineError::Other(e.to_string()))?;
        form.replace_cage(cage, Some(&map))?;
        return Ok(welded(form.inspect(), count));
    }
    let c = &form.cage;
    let d = form.local_vector(solidcraft_kernel::api::Vec3::new(args.displacement[0], args.displacement[1], args.displacement[2]));
    // Tools that drop points renumber the rest; their map carries the frozen points along.
    let renumbered = |(cage, map)| (cage, Some(map));
    let unchanged = |cage| (cage, None);
    let (cage, map) = match args.tool.as_str() {
        "extrude_faces" => c.extrude_faces_with_map(&args.faces, d).map(renumbered),
        "extrude_edges" => c.extrude_edges(&args.edges, d).map(unchanged),
        "delete_faces" => c.delete_faces_with_map(&args.faces).map(renumbered),
        "delete_edges" => c.delete_edges_with_map(&args.edges, &args.vertices).map(renumbered),
        // A bevel only adds points, so the others keep their numbers.
        "bevel_edges" => c.bevel_edges(&args.edges, args.distance).map(unchanged),
        "inset_faces" => {
            if !args.edges.is_empty() || !args.vertices.is_empty() {
                return Err(EngineError::Other("Inset Faces takes only faces".into()));
            }
            c.inset_faces(&args.faces, inset_width(&args)?, args.each).map(unchanged)
        }
        "fill_hole" => {
            let mut edges = args.edges.clone();
            if edges.is_empty() {
                for ring in c.boundary_loops().map_err(|e| EngineError::Other(e.to_string()))? {
                    if args.vertices.iter().any(|v| ring.contains(v))
                        && let (Some(&a), Some(&b)) = (ring.first(), ring.get(1))
                    {
                        edges.push([a, b]);
                    }
                }
            }
            let mode = match args.fill_mode {
                params::FillMode::Automatic => solidcraft_feature_forms::topology_tools::FillMode::Automatic,
                params::FillMode::Single => solidcraft_feature_forms::topology_tools::FillMode::Single,
                params::FillMode::Minimal => solidcraft_feature_forms::topology_tools::FillMode::Minimal,
                params::FillMode::ReducedStar => solidcraft_feature_forms::topology_tools::FillMode::Star,
                params::FillMode::NewCap => return Err(EngineError::Other("New cap requires a refined Form".into())),
            };
            c.fill_boundaries(&edges, mode).map(unchanged)
        }
        "erase_and_fill" => c.erase_and_fill_with_map(&args.faces).map(renumbered),
        "weld" => c.weld_with_map(&args.vertices).map(renumbered),
        "unweld" => c.unweld_with_map(&args.faces).map(renumbered),
        // The copy is solved for: back on its partners' images, so that symmetry is found again.
        "thicken" => c
            .thicken(args.distance, args.sharp)
            .and_then(|mut thick| {
                if let Some(symmetry) = &form.symmetry {
                    symmetry.align_copy(&mut thick, c.points.len())?;
                }
                Ok(thick)
            })
            .map(unchanged),
        "subdivide" => c.refined(1).map(unchanged),
        "crease" => c.with_creases(&args.edges, &args.vertices, args.distance).map(unchanged),
        "uncrease" => c.with_creases(&args.edges, &args.vertices, 0.0).map(unchanged),
        _ => {
            let asked: String = args.tool.chars().take(40).collect();
            return Err(crate::params::bad(
                "form.prototype.topology",
                format!("`tool` `{asked}` is not one of extrude_faces, extrude_edges, delete_faces, delete_edges, add_face, bevel_edges, dissolve, erase_and_fill, fill_hole, bridge, weld, unweld, thicken, inset_faces, spin_edge, subdivide, crease or uncrease"),
            ));
        }
    }
    .map_err(|e| EngineError::Other(e.to_string()))?;
    form.replace_cage(cage, map.as_ref())?;
    Ok(form.inspect())
}
fn symmetry(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let args: params::Symmetry = parse(p)?;
    let form = form(s)?;
    if args.axis.is_some() && form.hierarchy.as_ref().is_some_and(|h| h.has_boundary_collapse()) {
        return Err(EngineError::Other("symmetry requires an untrimmed Form before Collapse".into()));
    }
    form.set_symmetry(args.axis)?;
    Ok(form.inspect())
}
fn freeze(s: &mut Session, p: &Value) -> Result<Value> {
    let args: params::Freeze = parse(p)?;
    let form = form(s)?;
    form.freeze_points(&args.vertices, &args.edges, &args.faces, args.freeze, args.all)?;
    Ok(form.inspect())
}
fn make_symmetric(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    use crate::geom::PlaneGeom;
    use solidcraft_feature_forms::make_symmetric::MirrorKeep;
    const CMD: &str = "form.prototype.make_symmetric";
    let args: params::MakeSymmetric = parse(p)?;
    let (origin, normal) = match (args.axis, &args.plane) {
        (Some(axis), None) => form(s)?.own_axis(axis)?,
        (None, Some(_)) => {
            let reference = super::features::mirror_plane(s, p, CMD)?;
            let values = s.doc.evaluation_values();
            let picked = args.plane.as_ref().is_some_and(|plane| plane.0.get("face").is_some());
            let component = plane_component(s, &reference, picked);
            let frame = super::features::shown_frame(s, component);
            let plane =
                s.doc.resolve_plane_in(&values, &reference, 0, component, Some(&s.model.state())).map_err(|e| EngineError::Other(e.to_string()))?;
            (crate::doc::apply_point(&frame, plane.origin), crate::doc::apply_vector(&frame, plane.normal()))
        }
        _ => return Err(EngineError::Other("give exactly one of axis or plane".into())),
    };
    let keep = match args.keep {
        params::MirrorKeep::Positive => MirrorKeep::Positive,
        params::MirrorKeep::Negative => MirrorKeep::Negative,
        params::MirrorKeep::Average => MirrorKeep::Average,
    };
    let form = form(s)?;
    let report = form.make_symmetric(origin, normal, keep, args.tolerance.unwrap_or(0.01))?;
    let mut reply = form.inspect();
    reply["make_symmetric"] = symmetry_report(report);
    Ok(reply)
}
/// The component whose frame a plane is given in: none for coordinates, its own for a construction
/// plane, and the active one for an origin plane or a picked face (`picked`), which is read where
/// the active component shows it whether it is followed or fixed there.
fn plane_component(s: &Session, reference: &crate::doc::PlaneRef, picked: bool) -> u64 {
    use crate::doc::PlaneRef;
    match reference {
        PlaneRef::Construction { feature, placement: None } => s.doc.feature(feature.0).map_or(s.active_component, |f| f.component),
        PlaneRef::Custom { .. } | PlaneRef::Placed { .. } | PlaneRef::Datum { .. } if !picked => 0,
        _ => s.active_component,
    }
}
fn symmetry_report(report: solidcraft_feature_forms::make_symmetric::Report) -> Value {
    json!({
        "groups": report.groups,
        "fixed": report.fixed,
        "moved": report.moved,
        "largest_move": report.largest_move,
        "mismatched": report.mismatched,
        "deviation": report.deviation,
    })
}
fn make_circular(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    use solidcraft_feature_forms::make_symmetric::CircularKeep;
    let args: params::MakeCircular = parse(p)?;
    let max = solidcraft_feature_forms::MAX_SECTORS;
    if !(2..=max).contains(&args.sectors) {
        return Err(crate::params::bad(
            "form.prototype.make_circular",
            format!("`sectors` must be a whole number from 2 to {max}, not {}", args.sectors),
        ));
    }
    let (origin, direction) = match (args.axis, &args.line) {
        (Some(axis), None) => form(s)?.own_axis(axis)?,
        (None, Some(line)) => {
            // The origin of {origin, dir} may be length expressions, read with the design's parameters.
            let (origin, direction, _, _) = super::features::axis_line_exprs(s, &json!({ "axis": line.0 }), "form.prototype.make_circular")?;
            let origin = s.doc.eval_point(&origin).map_err(|e| EngineError::Other(e.to_string()))?;
            // X, Y and Z are the active component's axes where it is shown, as its origin planes
            // are for Make Symmetric. Any other axis comes back where it is shown already.
            if line.0.as_str().is_some_and(|name| ["x", "y", "z"].iter().any(|own| name.eq_ignore_ascii_case(own))) {
                let frame = super::features::shown_frame(s, s.active_component);
                (crate::doc::apply_point(&frame, origin), crate::doc::apply_vector(&frame, direction))
            } else {
                (origin, direction)
            }
        }
        _ => return Err(EngineError::Other("give exactly one of axis or line".into())),
    };
    let keep = match (args.keep, args.sector_point) {
        (params::CircularKeep::Average, None) => CircularKeep::Average,
        (params::CircularKeep::Sector, Some(point)) => CircularKeep::Sector(point),
        _ => return Err(EngineError::Other("keep `sector` goes with `sector_point`, a Form point off the axis whose sector is kept".into())),
    };
    let form = form(s)?;
    let report = form.make_circular(origin, direction, args.sectors, keep, args.tolerance.unwrap_or(0.01))?;
    let mut reply = form.inspect();
    reply["make_circular"] = symmetry_report(report);
    Ok(reply)
}
fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    edit_with_mode(s, p, false)
}
fn repair(s: &mut Session, p: &Value) -> Result<Value> {
    edit_with_mode(s, p, true)
}
fn edit_with_mode(s: &mut Session, p: &Value, retained: bool) -> Result<Value> {
    let args: params::Edit = parse(p)?;
    if s.active_sketch.is_some() {
        return Err(EngineError::Other("finish the active sketch before editing a Form".into()));
    }
    if let Some(form) = &s.forms_prototype {
        if form.editing_feature == Some(args.feature) {
            if form.repair.is_some() && !retained {
                return Err(EngineError::Other("this retained Form still requires explicit support repair".into()));
            }
            if retained {
                let error = form.repair.as_ref().ok_or_else(|| EngineError::Other("the Form is already open for normal editing".into()))?;
                return Ok(json!({"feature":args.feature,"error":error,"form":form.inspect()}));
            }
            return Ok(form.inspect());
        }
        return Err(EngineError::Other("finish or cancel the active Form before editing another feature".into()));
    }
    let feature = s.doc.features.iter().find(|f| f.id == args.feature).ok_or_else(|| EngineError::Other("no such feature".into()))?;
    let crate::doc::FeatureKind::Form { definition, tolerance, .. } = &feature.kind else {
        return Err(EngineError::Other("select a Form feature".into()));
    };
    let tolerance = crate::forms_prototype::finish_tolerance(s, tolerance)?;
    if retained && (definition.pipe.is_some() || (definition.profile.is_none() && definition.matching.is_none())) {
        return Err(EngineError::Other("retained support repair requires a saved Match or Surface".into()));
    }
    let levels = definition.cage.preview_level(3).map_err(|e| EngineError::Other(e.to_string()))?;
    let mut definition = definition.as_ref().clone();
    let mut pipe_segments = Vec::new();
    if let Some(pipe) = &definition.pipe {
        let (state, _, unframed) = pipe::state(s, feature.component, Some(feature.id))?;
        let model = crate::doc::forms::SourceModel::new(&s.doc, feature.component, &state, &unframed);
        if pipe.follow_path {
            let built = pipe.rebuild(&model)?;
            definition.cage = built.cage;
            pipe_segments = built.segments;
        } else {
            // Source annotations are optional for a retained sculpted cage.
            pipe_segments = pipe.rebuild(&model).map(|built| built.segments).unwrap_or_default();
        }
    }
    let saved = definition.clone();
    let association = (|| -> Result<()> {
        if let Some(matching) = &definition.matching {
            let before = s.model.state_before(feature.id);
            let state = crate::doc::state_in_frame(&s.doc, &before, feature.component)?;
            definition = matching.recompute(&definition, &state, tolerance)?.0;
        }
        if let Some(profile) = &definition.profile {
            let before = s.model.state_before(feature.id);
            let state = crate::doc::state_in_frame(&s.doc, &before, feature.component)?;
            let (profile, cage) = profile.recompute(&definition, &state)?;
            definition.profile = Some(Box::new(profile));
            definition.cage = cage;
        }
        Ok(())
    })();
    let repair_error = match association {
        Ok(()) if retained => return Err(EngineError::Other("the Form support currently resolves; use normal Edit Form".into())),
        Ok(()) => None,
        Err(error) if retained => {
            definition = saved;
            Some(error.to_string().chars().take(4096).collect::<String>())
        }
        Err(error) => return Err(error),
    };
    let authoring_component = feature.component;
    let authoring_path = if s.active_component == authoring_component { s.active_occurrence_path.clone() } else { None };
    let frame = if s.active_component == authoring_component { s.active_component_frame() } else { s.doc.component_transform(authoring_component) };
    definition.placement = crate::doc::forms::Placement::from_matrix(&crate::doc::mat_mul(&frame, &definition.placement.matrix()))?;
    if let Some(matching) = &mut definition.matching {
        matching.transform_picks(&frame);
    }
    if let Some(profile) = &mut definition.profile {
        profile.transform_picks(&frame);
    }
    if let Some(pipe) = &mut definition.pipe {
        pipe.transform_picks(&frame);
    }
    let mut form = crate::forms_prototype::Form::from_definition(definition, levels, Some(feature.id))?;
    form.repair = repair_error.clone();
    form.pipe_segments = pipe_segments;
    form.authoring_component = authoring_component;
    form.authoring_path = authoring_path;
    let reply = if let Some(error) = repair_error { json!({"feature":args.feature,"error":error,"form":form.inspect()}) } else { form.inspect() };
    s.forms_prototype = Some(Box::new(form));
    Ok(reply)
}
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    set_targets(s, p, crate::forms_prototype::FormTargetSpace::Control)
}

fn set_targets(s: &mut Session, p: &Value, space: crate::forms_prototype::FormTargetSpace) -> Result<Value> {
    let p: params::SetVertices = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let f = form(s)?;
    edit_with_derived_fit(f, tolerance, |form| form.apply_transform_targets(&p, space))?;
    Ok(f.inspect())
}
fn edit_with_derived_fit(
    form: &mut crate::forms_prototype::Form,
    tolerance: Option<f64>,
    edit: impl FnOnce(&mut crate::forms_prototype::Form) -> Result<()>,
) -> Result<()> {
    if let Some(tolerance) = tolerance.filter(|_| form.needs_fitted_transform()) {
        let mut candidate = form.clone();
        edit(&mut candidate)?;
        if candidate.source_revision() != form.source_revision() {
            crate::forms_prototype::qualify_derived_edit(&candidate, tolerance)?;
            *form = candidate;
        }
        Ok(())
    } else {
        edit(form)
    }
}
fn transform(s: &mut Session, p: &Value) -> Result<Value> {
    let p: params::Transform = parse(p)?;
    let tolerance = crate::forms_prototype::derived_edit_tolerance(s)?;
    let f = form(s)?;
    edit_with_derived_fit(f, tolerance, |f| f.transform(&p.matrix, p.checkpoint))?;
    Ok(f.inspect())
}
fn set_surface(s: &mut Session, p: &Value) -> Result<Value> {
    set_targets(s, p, crate::forms_prototype::FormTargetSpace::Surface)
}
/// Refuse, with `refusal`, a Form that is edited as a cut or a join of another body: tools that
/// stage other Forms need a Form of its own.
fn standalone(s: &Session, refusal: &str) -> Result<()> {
    let f = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    if let Some(id) = f.editing_feature
        && let Some(feature) = s.doc.feature(id)
        && !matches!(feature.kind, crate::doc::FeatureKind::Form { operation: crate::doc::Operation::NewBody, .. })
    {
        return Err(EngineError::Other(refusal.into()));
    }
    Ok(())
}
/// The other Form of a Weld or a Merge Edge: a staged part, or a saved standalone Form feature
/// as it is shown now, which comes with the feature as it is saved, to restore on Cancel.
/// `purpose` ends the refusal of a Form that cannot be taken ("to weld").
///
/// The record of a saved Form keeps the cage of its last Finish. A Form that follows a path or a
/// profile, or that has an opening matched to a support, is shown as its source is now, so its
/// cage is rebuilt here as the timeline rebuilds it: from the model before the feature, in the
/// frame of its component. The edges of the other Form are named by the numbers of the saved cage
/// and read against the rebuilt one. The two agree, because no generated Form with an open rim
/// changes its faces with its source: an extrusion with open ends has its segments by its layers
/// of faces whatever its profile, a pipe is closed at every free end, and a match moves
/// points and sharpens edges but keeps the faces.
///
/// A Form Surface is refused: it reshapes a face of its support and makes no body of its own, so
/// Finish would have no body to replace with the joined one. A Form with a matched opening is
/// taken when the join closes that opening, which only the join can tell: `weld_definition` and
/// `merge_edge_with` refuse it when the match would be gone with its opening still open.
fn other_form(
    s: &Session,
    other: params::FormObject,
    purpose: &str,
) -> Result<(crate::doc::forms::Definition, Option<std::sync::Arc<crate::doc::Feature>>)> {
    fn unbuilt(why: impl std::fmt::Display) -> EngineError {
        EngineError::Other(format!("the other Form cannot be rebuilt from its source: {why}"))
    }
    let current = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    let takeable = |definition: &crate::doc::forms::Definition| {
        if definition.profile.is_some() {
            return Err(EngineError::Other(format!(
                "the other Form is a Form Surface, which reshapes a face of its support and has no body of its own; select a standalone Form {purpose}"
            )));
        }
        Ok(())
    };
    match other {
        params::FormObject::Draft { part } => {
            let p = current.parts.get(&part).ok_or_else(|| EngineError::Other("no such staged Form".into()))?;
            takeable(&p.definition)?;
            Ok((p.definition.as_ref().clone(), None))
        }
        params::FormObject::Feature { feature } => {
            if current.editing_feature == Some(feature) || current.consumes(feature) || current.consumed.len() >= 16 {
                return Err(EngineError::Other(format!("select a different available Form {purpose}")));
            }
            let saved = s.doc.feature(feature).cloned().ok_or_else(|| EngineError::Other("no such Form feature".into()))?;
            let crate::doc::FeatureKind::Form { definition, tolerance, operation: crate::doc::Operation::NewBody, .. } = &saved.kind else {
                return Err(EngineError::Other("select another standalone Form feature".into()));
            };
            takeable(definition)?;
            let mut definition = definition.as_ref().clone();
            if definition.matching.is_some() || definition.pipe.as_ref().is_some_and(|pipe| pipe.follow_path) {
                let before = s.model.state_before(feature);
                let state = crate::doc::state_in_frame(&s.doc, &before, saved.component).map_err(unbuilt)?;
                if let Some(pipe) = &definition.pipe {
                    let model = crate::doc::forms::SourceModel::new(&s.doc, saved.component, &state, &before);
                    definition.cage = pipe.recompute(&definition.cage, &model).map_err(unbuilt)?;
                }
                if let Some(matching) = &definition.matching {
                    let tolerance = crate::forms_prototype::finish_tolerance(s, tolerance)?;
                    definition = matching.recompute(&definition, &state, tolerance).map_err(unbuilt)?.0;
                }
            }
            definition.placement = crate::doc::forms::Placement::from_matrix(&crate::doc::mat_mul(
                &s.doc.component_transform(saved.component),
                &definition.placement.matrix(),
            ))?;
            Ok((definition, Some(std::sync::Arc::new(saved))))
        }
    }
}
/// Take the other Form out of what Finish publishes: its cage is part of the edited Form now.
fn consume(f: &mut crate::forms_prototype::Form, other: params::FormObject, saved: Option<std::sync::Arc<crate::doc::Feature>>) -> Result<()> {
    match other {
        params::FormObject::Draft { part } => {
            f.parts.remove(&part);
        }
        params::FormObject::Feature { feature } => {
            let saved = saved.ok_or_else(|| EngineError::Other("missing original welded Form".into()))?;
            f.consumed.insert(feature, saved);
        }
    }
    Ok(())
}
/// The reply of Weld and Unweld: the Form, and that symmetry was on (`symmetric`) and is now off.
fn told_symmetry(f: &crate::forms_prototype::Form, symmetric: bool) -> Value {
    let mut reply = f.inspect();
    if symmetric && f.symmetry.is_none() {
        reply["symmetry_off"] = json!(true);
    }
    reply
}
fn unweld(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    standalone(s, "Weld and Unweld require standalone Forms")?;
    let args: params::Unweld = parse(p)?;
    let current = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    if current.editing_feature.is_some_and(|id| refined_weld::attached(&s.doc, id)) {
        return Err(EngineError::Other("remove the refined Weld before splitting its source".into()));
    }
    let tolerance = if current.hierarchy.is_some() { active_tolerance(s, None)? } else { 0.01 };
    let f = form(s)?;
    let symmetric = f.symmetry.is_some();
    f.unweld_parts(&args.edges, args.separate, args.name.as_deref().unwrap_or("Unwelded Form"), tolerance)?;
    Ok(told_symmetry(f, symmetric))
}
fn weld(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    standalone(s, "Weld and Unweld require standalone Forms")?;
    let args: params::Weld = parse(p)?;
    let (other, saved) = other_form(s, args.other, "to weld")?;
    let f = form(s)?;
    let symmetric = f.symmetry.is_some();
    let count = match (args.within, args.first_edge, args.second_edge) {
        (None, Some(first), Some(second)) => {
            f.weld_definition(&other, first, second)?;
            None
        }
        (Some(distance), None, None) => Some(f.weld_definition_within(&other, distance)?),
        _ => {
            return Err(crate::params::bad(
                "form.prototype.weld",
                "give first_edge and second_edge to join two openings, or within to join rim points by distance",
            ));
        }
    };
    consume(f, args.other, saved)?;
    let reply = told_symmetry(f, symmetric);
    Ok(match count {
        Some(count) => welded(reply, count),
        None => reply,
    })
}
/// The Form's reply with what a Weld within a distance joined.
fn welded(mut reply: Value, count: solidcraft_feature_forms::topology_tools::WeldCount) -> Value {
    reply["weld"] = json!(params::WeldReply { points: count.points, into: count.into });
    reply
}
fn detach_surface(s: &mut Session, p: &Value) -> Result<Value> {
    keeps_net(s)?;
    let _: params::Empty = parse(p)?;
    let f = form(s)?;
    f.detach_surface()?;
    Ok(f.inspect())
}
fn isolate(s: &mut Session, p: &Value) -> Result<Value> {
    let options: params::Isolate = parse(p)?;
    let f = form(s)?;
    f.isolated = options.isolated;
    Ok(f.inspect())
}
fn quality(s: &mut Session, p: &Value) -> Result<Value> {
    let p: params::Quality = parse(p)?;
    let f = form(s)?;
    f.quality(p.levels)?;
    Ok(f.inspect())
}
fn undo(s: &mut Session, _: &Value) -> Result<Value> {
    let f = raw_form(s)?;
    if f.tool_original.is_some() {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    f.history(false)?;
    Ok(f.inspect())
}
fn redo(s: &mut Session, _: &Value) -> Result<Value> {
    let f = raw_form(s)?;
    if f.tool_original.is_some() {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    f.history(true)?;
    Ok(f.inspect())
}
fn inspect(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(s.forms_prototype.as_ref().map_or_else(|| json!({"active":false}), |f| f.inspect()))
}
fn close(s: &mut Session, _: &Value) -> Result<Value> {
    s.forms_prototype = None;
    Ok(json!({"active":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn cancelled_form_command_restores_source_and_edit_history() {
        use crate::doc::progress::{Progress, watch};
        use std::sync::Arc;
        let mut session = Session::default();
        session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let initial = session.forms_prototype.as_ref().unwrap().definition();
        session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[0,0,1]]})).unwrap();
        let before = session.forms_prototype.as_ref().unwrap().inspect();
        let progress = Arc::new(Progress::default());
        progress.cancel();
        let reply = watch(progress, || session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[0,0,2]]})));
        assert!(matches!(reply, Err(EngineError::Cancelled(_))));
        assert_eq!(session.forms_prototype.as_ref().unwrap().inspect(), before);
        session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), initial);
        session.execute("form.prototype.redo", &json!({})).unwrap();
        let recovered = session.forms_prototype.as_ref().unwrap().inspect();
        assert_eq!(recovered["points"], before["points"]);
        assert_eq!(recovered["undo"], before["undo"]);
    }

    /// Every key a Form reply carries is one its output schema names, and the reply matches it:
    /// `repair` (the retained support that needs reattaching, null when there is none) was in
    /// every reply and not in the schema.
    #[test]
    fn a_form_reply_has_every_key_in_its_output_schema() {
        let mut s = Session::default();
        let reply = s.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let schema = output_schema_for::<params::Reply>();
        let schema = schema.as_value();
        let described: Vec<&String> = schema["properties"].as_object().map(|p| p.keys().collect()).unwrap_or_default();
        let undescribed: Vec<&String> = reply.as_object().into_iter().flat_map(|o| o.keys()).filter(|k| !described.contains(k)).collect();
        assert!(undescribed.is_empty(), "{undescribed:?} of {reply} are not in the schema's {described:?}");
        assert!(crate::schema::tests::conforms(schema, schema, &reply), "{reply}");
    }

    /// A Form started in a component that is deleted before it is finished is refused on Finish
    /// and stays open to cancel: it had made a feature in a component the design no longer has.
    #[test]
    fn finishing_a_form_whose_component_was_deleted_is_refused() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name":"Part"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
        s.execute("component.delete", &json!({"component":"Part"})).unwrap();
        let features = s.doc.features.len();
        let error = s.execute("form.prototype.commit", &json!({})).unwrap_err().to_string();
        assert!(error.contains("was deleted"), "{error}");
        assert_eq!(s.doc.features.len(), features, "no feature was made");
        assert!(s.doc.features.iter().all(|f| f.component == 0 || s.doc.components.iter().any(|c| c.id == f.component)));
        assert!(s.forms_prototype.is_some(), "the Form is still there to cancel");
        s.execute("form.prototype.close", &json!({})).unwrap();
        assert!(s.forms_prototype.is_none());
    }

    /// Create Form's two doors: `result` solid (the Model tab) and surface (the Surface tab) make
    /// one kind of body each from the same box cage, saved with the Form and opened again with it.
    #[test]
    fn a_form_finishes_as_the_solid_or_surface_its_entry_chose() {
        use crate::doc::forms::FormResult;
        let finish = |result: &str| {
            let mut s = Session::default();
            let reply = s
                .execute("form.prototype.create", &json!({"primitive":"box","dimensions":[10,10,10],"segments":[1,1,1],"levels":0,"result":result}))
                .unwrap();
            assert_eq!(reply["result"], result);
            let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
            let state = s.model.state();
            let body = state.bodies.iter().find(|b| b.feature == id).unwrap().body.clone();
            let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(id).unwrap().kind else { panic!() };
            let saved = definition.result;
            (s, id, body, saved)
        };
        let (_, _, solid, saved) = finish("solid");
        assert_eq!(saved, Some(FormResult::Solid));
        assert!(!solid.is_surface() && solid.validity().is_empty());
        let (mut s, id, surface, saved) = finish("surface");
        assert_eq!(saved, Some(FormResult::Surface));
        // The same six faces, closed, with nothing inside.
        assert!(surface.is_surface(), "a surface Form of a closed cage is a surface body");
        assert_eq!(surface.face_count(), solid.face_count());
        let (a, b) = (crate::doc::kernel::measure(&solid).unwrap().area, crate::doc::kernel::measure(&surface).unwrap().area);
        assert!((a - b).abs() <= 1e-6 * a, "{a} {b}");
        // Edit Form opens on what the Form makes, and the card's switch changes it.
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().result, Some(FormResult::Surface));
        let reply = s.execute("form.prototype.finish_options", &json!({"result":"solid"})).unwrap();
        assert_eq!(reply["result"], "solid");
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let state = s.model.state();
        let body = &state.bodies.iter().find(|b| b.feature == id).unwrap().body;
        assert!(!body.is_surface());
    }

    /// A solid Form may be opened and closed again a step at a time: only Finish needs the cage
    /// closed. A refined solid box with a face deleted in each of two sides fills the first
    /// opening while the second is still open, then the second, and finishes as the solid the
    /// unbroken box makes (the same volume).
    #[test]
    fn a_solid_form_fills_its_openings_one_at_a_time() {
        let create = json!({"primitive":"box","dimensions":[12,10,8],"segments":[1,1,1],"levels":0,"result":"solid"});
        let mut whole = Session::default();
        whole.execute("form.prototype.create", &create).unwrap();
        whole.execute("form.prototype.refine", &json!({"faces":[0,1],"counts":[4,4]})).unwrap();
        let id = whole.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let state = whole.model.state();
        let unbroken = crate::kernel::measure(&state.bodies.iter().find(|b| b.feature == id).unwrap().body).unwrap().volume;
        assert!(unbroken > 0.0);

        let mut s = Session::default();
        s.execute("form.prototype.create", &create).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0,1],"counts":[4,4]})).unwrap();
        let intact = s.forms_prototype.as_ref().unwrap().definition();
        let h = intact.hierarchy.as_ref().unwrap();
        // One leaf inside each refined side, away from the side's edges, so each leaves its own opening.
        let inner = |root: usize| {
            let leaves: Vec<_> = h.leaves.iter().enumerate().filter(|(_, l)| l.active && l.root == root).collect();
            let (lo, hi) = leaves.iter().fold((usize::MAX, 0), |(lo, hi), (_, l)| (lo.min(l.domain[2]), hi.max(l.domain[2])));
            let (lo_y, hi_y) = leaves.iter().fold((usize::MAX, 0), |(lo, hi), (_, l)| (lo.min(l.domain[3]), hi.max(l.domain[3])));
            leaves.iter().find(|(_, l)| l.domain[2] > lo && l.domain[2] < hi && l.domain[3] > lo_y && l.domain[3] < hi_y).unwrap().0
        };
        let removed = [inner(0), inner(1)];
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":removed})).unwrap();
        let fill_one = |s: &mut Session| {
            let hole = s.forms_prototype.as_ref().unwrap().definition();
            let h = hole.hierarchy.as_ref().unwrap();
            let rims = crate::doc::forms::match_openings(&hole.cage, Some(h)).unwrap();
            let rim = &rims[0];
            let rim_edges: std::collections::BTreeSet<_> =
                rim.iter().copied().zip(rim.iter().copied().cycle().skip(1)).take(rim.len()).map(|(a, b)| (a.min(b), a.max(b))).collect();
            let edge = h
                .layout()
                .unwrap()
                .paths
                .into_iter()
                .find(|(_, path)| path.windows(2).all(|pair| rim_edges.contains(&(pair[0].min(pair[1]), pair[0].max(pair[1])))))
                .unwrap()
                .0;
            s.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[edge]})).map(|_| rims.len())
        };
        assert_eq!(fill_one(&mut s).unwrap(), 2, "the first of two openings fills while the other is open");
        let one_open = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(crate::doc::forms::match_openings(&one_open.cage, Some(one_open.hierarchy.as_ref().unwrap())).unwrap().len(), 1);
        // Finish waits for the last one.
        let error = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap_err().to_string();
        assert!(error.contains("closed cage"), "{error}");
        assert_eq!(fill_one(&mut s).unwrap(), 1);
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), intact, "both fills give back the unbroken box");
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let state = s.model.state();
        let body = &state.bodies.iter().find(|b| b.feature == id).unwrap().body;
        assert!(!body.is_surface() && body.validity().is_empty());
        let volume = crate::kernel::measure(body).unwrap().volume;
        assert!((volume - unbroken).abs() <= 1e-6 * unbroken, "{volume} {unbroken}");
    }

    /// A quad cap deleted from a solid Form leaves the opening it closed: the deletion is an edit,
    /// so it goes through; Finish is what asks for the cage closed again.
    #[test]
    fn a_solid_form_s_quad_cap_can_be_deleted() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0,"result":"solid"})).unwrap();
        let edge: [usize; 2] = s.forms_prototype.as_ref().unwrap().logical.faces[10][..2].try_into().unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[10]})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[edge],"fill_mode":"new_cap","tolerance":0.05})).unwrap();
        let face = s.forms_prototype.as_ref().unwrap().definition().hierarchy.as_ref().unwrap().quad_cap_face().unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[face],"tolerance":0.05})).unwrap();
        let after = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(after.hierarchy.as_ref().unwrap().quad_cap_face(), None);
        assert_eq!(after.cage, before.cage);
        let error = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap_err().to_string();
        assert!(error.contains("closed cage"), "{error}");
    }

    /// A solid Form needs a closed cage: Finish of an open one names the openings and the switch,
    /// and leaves the Form open. A Form with no choice saved (every older design) makes a surface
    /// of it, as it always did.
    #[test]
    fn a_solid_form_with_openings_is_refused_and_an_older_one_keeps_its_meaning() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0,"result":"solid"})).unwrap();
        let error = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap_err().to_string();
        assert!(error.contains("closed cage") && error.contains("Surface"), "{error}");
        assert!(s.forms_prototype.is_some(), "the Form stays open to be fixed");
        s.execute("form.prototype.finish_options", &json!({"result":"surface"})).unwrap();
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.state().bodies.iter().find(|b| b.feature == id).unwrap().body.is_surface());

        let mut old = Session::default();
        let reply = old.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        assert!(reply["result"].is_null());
        let id = old.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let crate::doc::FeatureKind::Form { definition, .. } = &old.doc.feature(id).unwrap().kind else { panic!() };
        assert_eq!(definition.result, None);
        assert!(serde_json::to_value(definition.as_ref()).unwrap().get("result").is_none(), "nothing new is saved");
        assert!(old.model.state().bodies.iter().find(|b| b.feature == id).unwrap().body.is_surface());
    }

    /// Pull's reply and its preview's carry `pull`: the points moved and left, and how the Form
    /// stands against the target. The output schema names it and describes all of it, so a
    /// reply matches the schema and one with a verdict of no kind does not (`pull` was in
    /// neither schema).
    #[test]
    fn a_pull_reply_and_its_preview_match_their_output_schema() {
        let schema = output_schema_for::<params::Reply>();
        let schema = schema.as_value();
        assert!(schema["properties"].get("pull").is_some(), "{schema}");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"corner":[-10,-10,-10],"operation":"new","body_name":"Target"})).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"quadball","size":40,"levels":2})).unwrap();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        // Points alone 1 mm off the box, those that go at most 3 mm: the ones over the corners
        // (2.6 mm from them) go, the ones over the middles of the faces (10 mm) stay and are told.
        let preview =
            s.execute("form.prototype.tool.preview", &json!({"pull":{"body":"Target","offset":1.0,"max_distance":3.0,"clearance":false}})).unwrap();
        assert!(preview["pull"]["pulled"].as_u64().unwrap() > 0 && preview["pull"]["skipped"].as_u64().unwrap() > 0, "{}", preview["pull"]);
        assert_eq!(preview["pull"]["skipped_points"][0]["reason"], "out_of_reach", "{}", preview["pull"]);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        // Raised to keep the offset, with the search's counts; and a Form with a mirror, which
        // has more keys of its own.
        let raised = s.execute("form.prototype.pull", &json!({"body":"Target","offset":1.0})).unwrap();
        assert_eq!(raised["pull"]["clearance"]["verdict"], "kept", "{raised}");
        for reply in [&preview, &raised] {
            let described: Vec<&String> = schema["properties"].as_object().map(|p| p.keys().collect()).unwrap_or_default();
            let undescribed: Vec<&String> = reply.as_object().into_iter().flat_map(|o| o.keys()).filter(|k| !described.contains(k)).collect();
            assert!(undescribed.is_empty(), "{undescribed:?} of {reply} are not in the schema's {described:?}");
            assert!(crate::schema::tests::conforms(schema, schema, reply), "{reply}");
            let mut other = reply.clone();
            other["pull"]["clearance"]["verdict"] = json!("maybe");
            assert!(!crate::schema::tests::conforms(schema, schema, &other), "{}", other["pull"]);
        }
    }

    #[test]
    fn history_availability_tracks_real_edit_undo_redo_and_cancelled_tool_preview() {
        let mut s = Session::default();
        let available = |s: &Session| s.forms_prototype.as_ref().unwrap().history_available();
        s.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(available(&s), (false, false));
        assert!(s.execute("form.prototype.undo", &json!({})).is_err());
        assert_eq!(available(&s), (false, false));

        let point = original.cage.points[0];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[point.x,point.y,point.z+0.25]]})).unwrap();
        let edited = s.forms_prototype.as_ref().unwrap().definition();
        assert_ne!(edited, original);
        assert_eq!(available(&s), (true, false));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(available(&s), (false, true));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), edited);
        assert_eq!(available(&s), (true, false));
        s.execute("form.prototype.undo", &json!({})).unwrap();

        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        assert_eq!(available(&s), (false, true));
        s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"subdivide","faces":[0]}})).unwrap();
        assert_ne!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(available(&s), (true, false));
        // Stack availability preserves the existing UI meaning. A live tool
        // still owns its transaction and rejects Undo/Redo until Apply/Cancel.
        assert!(s.execute("form.prototype.undo", &json!({})).is_err());
        assert!(s.execute("form.prototype.redo", &json!({})).is_err());
        assert_eq!(available(&s), (true, false));
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(available(&s), (false, true));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), edited);
        assert_eq!(available(&s), (true, false));

        s.execute("form.prototype.undo", &json!({})).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[point.x,point.y,point.z+0.5]]})).unwrap();
        assert_eq!(available(&s), (true, false));
        assert!(s.execute("form.prototype.redo", &json!({})).is_err(), "a new edit discards the old redo branch");
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(available(&s), (false, true));
    }

    #[test]
    fn form_checking_reports_fit_and_independent_coverage_without_authoring_or_checkpoint_capture() {
        for primitive in ["face", "box", "sphere", "tube", "pipe"] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":primitive,"segments":[1,1,1],"levels":0})).unwrap();
            s.execute("edit.checkpoint", &json!({})).unwrap();
            assert!(s.checkpoints.last().unwrap().form.is_none());
            let before = s.forms_prototype.as_ref().unwrap().inspect();
            let document = s.doc.clone();
            let recovery = crate::recovery::capture_bytes(&s).unwrap();
            let undo = s.undo.len();
            let input = crate::forms_prototype::validation::Input::capture(&s).unwrap();
            let shared = input.clone();
            assert!(std::sync::Arc::ptr_eq(&input.source, &shared.source));
            assert!(std::sync::Arc::ptr_eq(&input.context, &shared.context));
            assert!(std::sync::Arc::ptr_eq(&input.context.document, &s.doc));
            assert!(std::sync::Arc::ptr_eq(&input.context.before, &s.model.state()));
            let queried = input.check(&params::Validate { tolerance: Some(0.01) }).unwrap();
            let reply: params::ValidationReply =
                serde_json::from_value(s.execute("form.prototype.validate", &json!({"tolerance":0.01})).unwrap()).unwrap();
            assert_eq!(json!(reply), json!(queried), "command and worker query must share the same validation policy");
            assert_eq!(reply.tolerance_mm, 0.01);
            assert_eq!(reply.staged_forms_not_checked, 0);
            if reply.stage == params::CheckStage::Complete {
                assert_eq!(reply.shape, Some(if primitive == "face" { params::CheckedShape::Surface } else { params::CheckedShape::Solid }));
                assert_eq!(reply.conversion.status, params::CheckStatus::Passed);
                assert!(reply.fit.as_ref().unwrap().sampled_deviation_mm.is_finite());
                // The kernel measures every seam between two patches; a one-patch face has none.
                let seams = reply.seams.as_ref().unwrap();
                assert_eq!(seams.message, None, "{primitive}");
                let measured: usize = seams.kinds.iter().map(|row| row.seams).sum();
                assert_eq!(measured > 0, primitive != "face", "{primitive}: {seams:?}");
            } else {
                // Unsupported fitted pole/atlas cases must report conversion
                // failure, never silently become passed record/SMLib checks.
                assert_eq!(reply.conversion.status, params::CheckStatus::Failed);
                assert_eq!(reply.record.status, params::CheckStatus::NotRun);
                assert_eq!(reply.smlib.status, params::CheckStatus::NotRun);
                assert!(reply.shape.is_none());
            }
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
            assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
            assert_eq!(s.undo.len(), undo);
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
            assert!(s.checkpoints.last().unwrap().form.is_none(), "a read-only Form check must not fill lazy checkpoint source snapshots");
        }
    }

    #[test]
    fn checking_never_conflates_unsupported_unrun_failed_and_passed_smlib_coverage() {
        use crate::doc::kernel::{SmlibCheck, Validity};
        use params::CheckStatus::{Failed, NotRun, NotSupported, Passed};
        for (smlib, expected) in [
            (None, NotRun),
            (Some(SmlibCheck::Valid), Passed),
            (Some(SmlibCheck::Invalid("invalid topology".into())), Failed),
            (Some(SmlibCheck::NotSupported("unsupported conversion".into())), NotSupported),
        ] {
            let (record, other) = validity_checks(Validity { record: Ok(()), smlib });
            assert_eq!(record.status, Passed);
            assert_eq!(other.status, expected);
        }
        let (record, other) = validity_checks(Validity { record: Err("bad pcurve".into()), smlib: Some(SmlibCheck::Valid) });
        assert_eq!(record.status, Failed);
        assert_eq!(record.message.as_deref(), Some("bad pcurve"));
        assert_eq!(other.status, Passed, "the independent verdict must not hide the record failure");
    }

    #[test]
    fn browser_form_check_uses_the_canonical_report_and_keeps_authored_state() {
        use crate::forms_prototype::validation::BrowserCheck;
        for primitive in ["face", "box", "sphere", "torus"] {
            let mut session = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
            session.execute("form.prototype.create", &json!({"primitive":primitive,"segments":[2,2,2],"levels":0})).unwrap();
            let form = session.forms_prototype.as_mut().unwrap();
            form.placement.origin = Vec3::new(4.0, -1.5, 2.25);
            form.parts.insert(
                42,
                crate::forms_prototype::Part { name: "Other Form".into(), definition: std::sync::Arc::new(form.definition()), levels: None },
            );
            let before = crate::recovery::capture_bytes(&session).unwrap();
            let report = session.execute("form.prototype.validate", &json!({"tolerance":0.05})).unwrap();
            let request = BrowserCheck::capture(&session, 0.05).unwrap().encode().unwrap();
            let response = BrowserCheck::run(&request).unwrap();
            let checked = BrowserCheck::decode_reply(&response).unwrap();
            assert_eq!(json!(checked), report);
            assert_eq!(checked.staged_forms_not_checked, 1);
            assert_eq!(crate::recovery::capture_bytes(&session).unwrap(), before);
        }
    }

    #[test]
    fn browser_form_check_replays_refinement_and_extrusion_without_authoring() {
        use crate::forms_prototype::validation::BrowserCheck;
        let mut session = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
        session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let check = |session: &mut Session, faces| {
            let form = session.forms_prototype.as_ref().unwrap();
            assert_eq!(form.cage.faces.len(), faces);
            assert_eq!(form.hierarchy.as_ref().unwrap().replay_face_bound(), Some(faces));
            let before = crate::recovery::capture_bytes(session).unwrap();
            let request = BrowserCheck::capture(session, 0.05).unwrap().encode().unwrap();
            let checked = BrowserCheck::decode_reply(&BrowserCheck::run(&request).unwrap()).unwrap();
            let canonical = session.execute("form.prototype.validate", &json!({"tolerance":0.05})).unwrap();
            assert_eq!(json!(checked), canonical);
            assert_eq!(canonical["conversion"]["status"], "passed");
            assert_eq!(crate::recovery::capture_bytes(session).unwrap(), before);
        };
        check(&mut session, 16);
        session.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[4],"displacement":[0,0,3]})).unwrap();
        check(&mut session, 20);
    }

    #[test]
    fn browser_form_check_refuses_unbounded_or_contextual_inputs_before_fitting() {
        use crate::forms_prototype::validation::BrowserCheck;
        let mut session = Session::default();
        session.execute("form.prototype.create", &json!({"primitive":"box","segments":[2,2,2],"levels":0})).unwrap();
        let request = BrowserCheck::capture(&session, 0.05).unwrap().encode().unwrap();
        let mut malformed: Value = serde_json::from_slice(&request).unwrap();
        malformed["tolerance"] = json!(-1);
        assert!(BrowserCheck::decode_reply(&BrowserCheck::run(&serde_json::to_vec(&malformed).unwrap()).unwrap()).is_err());
        assert!(BrowserCheck::decode_reply(&BrowserCheck::run(&vec![0; BrowserCheck::MAX_PAYLOAD + 1]).unwrap()).is_err());
        assert!(BrowserCheck::decode_reply(&vec![0; BrowserCheck::MAX_PAYLOAD + 1]).is_err());
        session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let refined = BrowserCheck::capture(&session, 0.05).unwrap().encode().unwrap();
        let mut forged: Value = serde_json::from_slice(&refined).unwrap();
        // A small terminal cage must not let a much larger hierarchy allocate
        // its evaluator before we discover that the two descriptions disagree.
        forged["definition"]["hierarchy"]["depth"] = json!(4);
        forged["definition"]["hierarchy"]["details"] = json!([[], [], [], [], []]);
        let refused = BrowserCheck::decode_reply(&BrowserCheck::run(&serde_json::to_vec(&forged).unwrap()).unwrap()).unwrap_err();
        assert!(refused.contains("needs the desktop CAD check"));
        let mut associated = Session::default();
        associated.execute("solid.box", &json!({"length":8,"width":8,"height":1,"body_name":"Support"})).unwrap();
        let support = &associated.model.state().body("Support").unwrap().body.clone();
        let top = (0..support.face_count()).find(|&i| support.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        associated.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2],"partition":false})).unwrap();
        assert!(!BrowserCheck::available(&associated));
        assert!(BrowserCheck::capture(&associated, 0.05).is_err());
        let mut too_many = Session::default();
        too_many.execute("form.prototype.create", &json!({"primitive":"face","segments":[16,16,1],"levels":0})).unwrap();
        let form = too_many.forms_prototype.as_mut().unwrap();
        form.cage.faces.push(vec![0, 1, 2, 3]);
        assert!(!BrowserCheck::available(&too_many));
    }

    #[test]
    fn form_checking_resolves_matched_support_and_rebuilt_surface_without_installing_them() {
        let (mut matched, _, _) = matched_extrusion_case(0, false);
        let before = crate::recovery::capture_bytes(&matched).unwrap();
        let queried = crate::forms_prototype::validation::Input::capture(&matched).unwrap().check(&params::Validate { tolerance: None }).unwrap();
        let reply: params::ValidationReply = serde_json::from_value(matched.execute("form.prototype.validate", &json!({})).unwrap()).unwrap();
        assert_eq!(json!(reply), json!(queried));
        assert_eq!(reply.stage, params::CheckStage::Complete);
        assert_eq!(reply.shape, Some(params::CheckedShape::Surface));
        assert_eq!(crate::recovery::capture_bytes(&matched).unwrap(), before);

        let mut surface = Session::default();
        surface.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,-1],"body_name":"Support"})).unwrap();
        let body = surface.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        surface.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2],"partition":false})).unwrap();
        let before = crate::recovery::capture_bytes(&surface).unwrap();
        let queried = crate::forms_prototype::validation::Input::capture(&surface).unwrap().check(&params::Validate { tolerance: None }).unwrap();
        let reply: params::ValidationReply = serde_json::from_value(surface.execute("form.prototype.validate", &json!({})).unwrap()).unwrap();
        assert_eq!(json!(reply), json!(queried));
        assert_eq!(reply.stage, params::CheckStage::Complete);
        assert_eq!(
            reply.shape,
            Some(params::CheckedShape::Solid),
            "Surface Finish checks the rebuilt source solid rather than just its displayed patch"
        );
        assert_eq!(reply.fit.as_ref().unwrap().basis, params::FitBasis::BoundaryAndGuideSamples);
        assert_eq!(crate::recovery::capture_bytes(&surface).unwrap(), before);

        let mut pipe = Session::default();
        pipe.execute("solid.box", &json!({"corner":[78,17,0],"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let author = pipe.execute("component.create", &json!({"name":"Pipe author","grounded":false})).unwrap();
        pipe.execute("occurrence.move", &json!({"occurrence":author["occurrence"],"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true}))
            .unwrap();
        pipe.execute("form.pipe", &json!({"body":"Support","edges":[0],"diameter":2})).unwrap();
        let component = pipe.forms_prototype.as_ref().unwrap().authoring_component;
        let another = pipe.doc_mut().add_occurrence(component, 0, crate::doc::IDENTITY).unwrap();
        let path = vec![another];
        pipe.forms_prototype.as_mut().unwrap().authoring_path = Some(path.clone());
        pipe.pending_moves.insert(another, crate::doc::rigid(Vec3::new(80.0, 20.0, 5.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2));
        pipe.active_component = component;
        pipe.active_occurrence_path = Some(path);
        let expected_frame = pipe.active_component_frame();
        pipe.active_component = 0;
        pipe.active_occurrence_path = None;
        let input = crate::forms_prototype::validation::Input::capture(&pipe).unwrap();
        assert_eq!(input.context.frame(), expected_frame, "stored author path and pending move must survive leaving that component");
        let before = crate::recovery::capture_bytes(&pipe).unwrap();
        let queried = input.check(&params::Validate { tolerance: Some(0.05) }).unwrap();
        let reply: params::ValidationReply =
            serde_json::from_value(pipe.execute("form.prototype.validate", &json!({"tolerance":0.05})).unwrap()).unwrap();
        assert_eq!(json!(reply), json!(queried));
        assert_ne!(reply.stage, params::CheckStage::Source, "the pipe support must resolve in its author's translated/rotated frame");
        assert_eq!(crate::recovery::capture_bytes(&pipe).unwrap(), before);
    }

    #[test]
    fn immutable_form_check_keeps_staged_scope_hierarchy_tolerance_and_pre_feature_state() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let staged = s.forms_prototype.as_ref().unwrap().definition();
        s.forms_prototype = Some(Box::new(
            crate::forms_prototype::Form::from_import(vec![("Active".into(), staged.clone(), 0), ("Staged".into(), staged, 0)]).unwrap(),
        ));
        s.execute("form.prototype.finish_options", &json!({"tolerance":"0.02 mm"})).unwrap();
        let input = crate::forms_prototype::validation::Input::capture(&s).unwrap();
        let before = crate::recovery::capture_bytes(&s).unwrap();
        let implicit = input.check(&params::Validate { tolerance: None }).unwrap();
        let explicit = input.check(&params::Validate { tolerance: Some(0.02) }).unwrap();
        assert_eq!(json!(implicit), json!(explicit));
        assert_eq!(explicit.staged_forms_not_checked, 1);
        assert_eq!(explicit.shape, Some(params::CheckedShape::Surface));
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), before);

        let mut edited = Session::default();
        edited.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":0})).unwrap();
        let feature = edited.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        edited.execute("form.edit", &json!({"feature":feature})).unwrap();
        let input = crate::forms_prototype::validation::Input::capture(&edited).unwrap();
        assert!(std::sync::Arc::ptr_eq(&input.context.before, &edited.model.state_before(feature)));
        let before = crate::recovery::capture_bytes(&edited).unwrap();
        let queried = input.check(&params::Validate { tolerance: None }).unwrap();
        assert_eq!(queried.tolerance_mm, 0.01);
        assert_eq!(crate::recovery::capture_bytes(&edited).unwrap(), before);
    }

    /// Finish and Check Form CAD without a tolerance fit at the app's Forms CAD tolerance (0.05 mm),
    /// as the Finish button does. At the 0.01 mm they used before, a box of 2 x 2 x 2 faces with one
    /// face extruded was refused after about 20 s: its best sampled fit is 0.0158 mm.
    #[test]
    fn finish_without_a_tolerance_fits_as_the_finish_button_does() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[80,40,30],"segments":[2,2,2]})).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[0],"displacement":[0,0,10]})).unwrap();
        let checked: params::ValidationReply = serde_json::from_value(s.execute("form.prototype.validate", &json!({})).unwrap()).unwrap();
        assert_eq!(checked.tolerance_mm, crate::forms_prototype::DEFAULT_FINISH_TOLERANCE_MM);
        assert_eq!(checked.tolerance_mm, 0.05);
        let fit = checked.fit.as_ref().expect("the extruded box fits at the default tolerance").sampled_deviation_mm;
        assert!(fit > 0.01 && fit <= 0.05, "{fit}");
        let id = s.execute("form.prototype.commit", &json!({})).unwrap()["feature"].as_u64().unwrap();
        match &s.doc.feature(id).unwrap().kind {
            crate::doc::FeatureKind::Form { tolerance, .. } => assert_eq!(tolerance.as_str(), "0.05 mm"),
            other => panic!("{other:?}"),
        }
        assert!(s.model.state().bodies.iter().any(|b| b.feature == id));
    }

    #[test]
    fn form_checking_refuses_hostile_tolerances_without_changing_the_live_source() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1]})).unwrap();
        let before = crate::recovery::capture_bytes(&s).unwrap();
        for parameters in
            [json!({"tolerance":0}), json!({"tolerance":-1}), json!({"tolerance":2}), json!({"tolerance":"0.01"}), json!({"unexpected":true})]
        {
            assert!(s.execute("form.prototype.validate", &parameters).is_err());
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), before);
        }
    }

    use solidcraft_kernel::api::Vec3;

    fn sculpted_dimension_fixture(levels: usize) -> Session {
        let mut session = Session::default();
        session.execute("form.prototype.create", &json!({"dimensions":[10,10,10],"segments":[1,1,1],"levels":levels})).unwrap();
        let point = session.forms_prototype.as_ref().unwrap().cage.points[0];
        session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[point.x-1.0,point.y+0.4,point.z+0.2]]})).unwrap();
        session
    }
    fn local_cad_dimension_bounds(form: &crate::forms_prototype::Form) -> crate::geom::Aabb3 {
        let mut definition = form.definition();
        definition.placement = Default::default();
        crate::doc::forms::convert(&definition, 0.02).unwrap().0.exact_bounds().unwrap()
    }

    #[test]
    fn sculpted_dimensions_use_exact_cad_extents_independently_of_preview_quality() {
        let mut results = Vec::new();
        for levels in [0, 3] {
            let mut session = sculpted_dimension_fixture(levels);
            let before = session.forms_prototype.as_ref().unwrap().definition();
            let bounds = local_cad_dimension_bounds(session.forms_prototype.as_ref().unwrap());
            let undo = session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
            session.execute("form.prototype.parameters", &json!({"dimensions":[14,10,10],"tolerance":0.02})).unwrap();
            let form = session.forms_prototype.as_ref().unwrap();
            let resized = local_cad_dimension_bounds(form);
            assert!((resized.size().x - 14.0).abs() <= 0.02, "{:?}", resized.size());
            assert!((resized.size().y - bounds.size().y).abs() <= 0.04);
            assert!((resized.size().z - bounds.size().z).abs() <= 0.04);
            assert!(resized.center().dist(bounds.center()) <= 0.04);
            assert_eq!(form.inspect()["undo"], undo + 1);
            results.push(form.definition());
            session.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), before);
            session.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(&session.forms_prototype.as_ref().unwrap().definition(), results.last().unwrap());
            assert!(session.doc.features.is_empty() && session.undo.is_empty());
        }
        assert_eq!(results[0], results[1], "preview tessellation must never change the authored dimension edit");
    }

    #[test]
    fn sculpted_dimensions_follow_the_placed_forms_local_axes() {
        use solidcraft_kernel::api::Vec3;
        let mut session = sculpted_dimension_fixture(1);
        let matrix = crate::doc::rigid(Vec3::new(30.0, -20.0, 8.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
        session.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
        let before = session.forms_prototype.as_ref().unwrap().definition();
        session.execute("form.prototype.parameters", &json!({"dimensions":[14,10,10],"tolerance":0.02})).unwrap();
        let form = session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.placement, before.placement);
        assert!((local_cad_dimension_bounds(form).size().x - 14.0).abs() <= 0.02);
        let world = crate::doc::forms::convert(&form.definition(), 0.02).unwrap().0.exact_bounds().unwrap();
        assert!((world.size().y - 14.0).abs() <= 0.02, "local X must be world Y after this placement");
        assert!((world.size().x - 14.0).abs() > 1.0);
        session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn refused_dimension_bounds_leave_the_form_and_its_history_unchanged() {
        let mut session = sculpted_dimension_fixture(1);
        let before = session.forms_prototype.as_ref().unwrap().inspect();
        for parameters in [json!({"dimensions":[1e20,10,10]}), json!({"dimensions":[14,10,10],"tolerance":0.0})] {
            assert!(session.execute("form.prototype.parameters", &parameters).is_err());
            assert_eq!(session.forms_prototype.as_ref().unwrap().inspect(), before);
        }
        let form = session.forms_prototype.as_mut().unwrap();
        let mut parameters = form.parameters.clone();
        parameters.dimensions[0] = 14.0;
        assert!(form.set_parameters(parameters.clone(), 0.02, |_| Err(EngineError::Other("exact bounds unavailable".into()))).is_err());
        assert_eq!(form.inspect(), before);
        assert!(
            form.set_parameters(parameters, 0.02, |definition| Ok(crate::forms_prototype::DimensionShape {
                definition: definition.clone(),
                bounds: crate::geom::Aabb3::EMPTY,
                match_report: None
            }))
            .is_err()
        );
        assert_eq!(form.inspect(), before);
    }

    #[test]
    fn blender_surface_export_evaluates_refinement_matching_profiles_and_staged_forms_without_finishing() {
        use solidcraft_kernel::api::Vec3;
        let path = std::env::temp_dir().join(format!(
            "solidcraft-form-surfaces-{}-{}.blend",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fn export(s: &mut Session, path: &std::path::Path, expected: usize) {
            let before = s.forms_prototype.as_ref().unwrap().inspect();
            let doc = s.doc.clone();
            let undo = s.undo.len();
            let reply = s.execute("form.blend.export", &json!({"path":path,"surface":true,"tolerance":0.05})).unwrap();
            assert_eq!(reply["surface"], true);
            assert_eq!(reply["objects"].as_array().unwrap().len(), expected);
            assert!(reply["objects"].as_array().unwrap().iter().all(|o| o["faces"].as_u64().unwrap() > 0 && o["levels"] == 0));
            assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
            assert_eq!(s.undo.len(), undo);
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
            let file = solidcraft_io::blend::read(&std::fs::read(path).unwrap()).unwrap();
            assert!(file.objects.is_empty());
            assert_eq!(file.rejected.len(), expected);
        }
        let mut refined = Session::default();
        refined.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1]})).unwrap();
        refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert!(refined.forms_prototype.as_ref().unwrap().hierarchy.is_some());
        assert!(refined.execute("form.blend.export", &json!({"path":path})).is_err());
        export(&mut refined, &path, 1);
        for profile in [false, true] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[-2,-3,0],"operation":"new","body_name":"Support"})).unwrap();
            let body = s.model.state().bodies[0].clone();
            let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
            if profile {
                s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
                let p = s.forms_prototype.as_ref().unwrap().control_positions()[4];
                s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[4],"positions":[[p.x,p.y,p.z+1.]]})).unwrap();
            } else {
                s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
                let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
                s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":1})).unwrap();
            }
            export(&mut s, &path, 1);
        }
        let mut staged = Session::default();
        staged.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1]})).unwrap();
        let form = staged.forms_prototype.as_ref().unwrap();
        let first = form.definition();
        let mut second = first.clone();
        second.placement.origin = Vec3::new(20., 0., 0.);
        staged.forms_prototype =
            Some(Box::new(crate::forms_prototype::Form::from_import(vec![("First".into(), first, 2), ("Second".into(), second, 2)]).unwrap()));
        export(&mut staged, &path, 2);
        staged.execute("form.prototype.close", &json!({})).unwrap();
        staged.execute("solid.box", &json!({"corner":[30,40,50],"length":10,"width":20,"height":30,"operation":"new"})).unwrap();
        let reply = staged.execute("form.blend.export", &json!({"path":path,"surface":true})).unwrap();
        assert_eq!(reply["objects"].as_array().unwrap().len(), 1);
        assert!(staged.forms_prototype.is_none());
        std::fs::remove_file(&path).unwrap();
        let _ = std::fs::remove_file(solidcraft_io::backup_path(&path));
    }
    /// A design holds the name of the .blend a Form came from, not the folders it was in (#44796),
    /// and one saved with the whole path loses it when it is opened.
    #[test]
    fn a_design_keeps_the_name_of_an_imported_blend_but_not_its_folder() {
        let folder = std::env::temp_dir().join(format!("solidcraft-blend-private-folder-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("cage.blend");
        let cage = solidcraft_feature_forms::primitives::Parameters { segments: [1; 3], dimensions: [4.; 3], ..Default::default() }.build().unwrap();
        let object = solidcraft_io::blend::Object { name: "Handle".into(), cage, levels: 2 };
        std::fs::write(&source, solidcraft_io::blend::write(&[object]).unwrap()).unwrap();
        let mut s = Session::default();
        s.execute("form.blend.import", &json!({"path":source})).unwrap();
        let record = s.forms_prototype.as_ref().unwrap().imported.clone().unwrap();
        assert_eq!((record.file.as_str(), record.object.as_str()), ("cage.blend", "Handle"), "before it is finished");
        s.execute("form.prototype.commit", &json!({})).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let saved = serde_json::to_string(s.doc.as_ref()).unwrap();
        let record = |file: &str| format!("{{\"file\":{},\"object\":\"Handle\"}}", json!(file));
        assert!(saved.contains(&record("cage.blend")) && !saved.contains("private-folder"), "{saved}");
        for path in ["C:/Users/someone/cage.blend", "C:\\Users\\someone\\cage.blend", "/home/someone/cage.blend", "cage.blend"] {
            let old = saved.replace(&record("cage.blend"), &record(path));
            let opened: crate::doc::Document = serde_json::from_str(&old).unwrap();
            assert_eq!(serde_json::to_string(&opened).unwrap(), saved, "{path}");
        }
    }
    #[test]
    fn blender_import_stages_independent_forms_and_export_retains_saved_source_and_world_frame() {
        use solidcraft_feature_forms::primitives::Parameters;
        use solidcraft_kernel::api::Vec3;
        let folder = std::env::temp_dir().join(format!(
            "solidcraft-blend-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let source = folder.join("source.blend");
        let destination = folder.join("export.blend");
        let cage = Parameters { segments: [1; 3], dimensions: [4.; 3], ..Default::default() }.build().unwrap();
        let mut second = cage.clone();
        for p in &mut second.points {
            *p += Vec3::new(12., 0., 0.);
        }
        let objects = vec![
            solidcraft_io::blend::Object { name: "Imported first".into(), cage: cage.clone(), levels: 2 },
            solidcraft_io::blend::Object { name: "Imported second".into(), cage: second, levels: 1 },
        ];
        std::fs::write(&source, solidcraft_io::blend::write(&objects).unwrap()).unwrap();
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1]})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().cage.clone();
        let import = s.execute("form.blend.import", &json!({"path":source})).unwrap();
        assert_eq!(import["objects"].as_array().unwrap().len(), 2);
        assert!(s.doc.features.is_empty());
        assert_eq!(s.forms_prototype.as_ref().unwrap().parts.len(), 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, original);
        assert!(s.forms_prototype.as_ref().unwrap().parts.is_empty());
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().parts.len(), 1);
        assert!(s.execute("form.blend.import", &json!({"path":source})).is_err());
        let export = s.execute("form.blend.export", &json!({"path":destination})).unwrap();
        assert!(export["bytes"].as_u64().unwrap() > 1000);
        let round = solidcraft_io::blend::read(&std::fs::read(&destination).unwrap()).unwrap();
        assert_eq!(round.objects.len(), 2);
        assert_eq!(round.objects.iter().map(|o| o.levels).collect::<Vec<_>>(), [2, 1]);
        let mut recovered = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        let export = recovered.execute("form.blend.export", &json!({"path":destination})).unwrap();
        assert_eq!(export["objects"][0]["levels"], 2);
        assert_eq!(export["objects"][1]["levels"], 1);
        assert_eq!(round.objects[0].cage.faces, cage.faces);
        s.execute("form.prototype.finish_options", &json!({"tolerance":"0.05 mm"})).unwrap();
        let finish = s.execute("form.prototype.commit", &json!({})).unwrap();
        assert_eq!(finish["parts"].as_array().unwrap().len(), 1);
        assert_eq!(s.doc.features.len(), 2);
        assert_eq!(s.doc.features[0].name, "Imported first");
        assert_eq!(s.doc.features[1].name, "Imported second");
        for f in &s.doc.features {
            assert!(s.model.result(f.id).unwrap().error.is_none());
            let crate::doc::FeatureKind::Form { tolerance, .. } = &f.kind else { panic!("imported Form") };
            assert_eq!(tolerance.as_str(), "0.05 mm", "every imported part uses the staged Finish tolerance");
        }
        let encoded = serde_json::to_vec(s.doc.as_ref()).unwrap();
        let saved: crate::doc::Document = serde_json::from_slice(&encoded).unwrap();
        let id = s.doc.features[0].id;
        let mut reopened = Session { doc: std::sync::Arc::new(saved), ..Default::default() };
        reopened.refresh();
        reopened.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().imported.as_ref().unwrap().object, "Imported first");
        reopened.execute("form.prototype.close", &json!({})).unwrap();
        reopened.execute("form.blend.export", &json!({"path":destination,"features":[id]})).unwrap();
        assert_eq!(solidcraft_io::blend::read(&std::fs::read(&destination).unwrap()).unwrap().objects.len(), 1);
        // A selected import is independent of unselected supported cages.
        reopened.execute("form.blend.import", &json!({"path":source,"objects":["Imported second"]})).unwrap();
        assert!(reopened.forms_prototype.as_ref().unwrap().parts.is_empty());
        reopened.execute("form.prototype.close", &json!({})).unwrap();
        assert_eq!(reopened.doc.features.len(), 2);
        std::fs::remove_file(&source).unwrap();
        std::fs::remove_file(&destination).unwrap();
        let _ = std::fs::remove_file(folder.join("export.blend.bak"));
        std::fs::remove_dir(folder).unwrap();
    }
    /// A sheet of 44 by 44 quads: 1936 faces, 7744 at level 1 and 30976 at level 2, more than the
    /// 30000 a preview may have. It opens at level 1, and the reply says so; the part staged
    /// beside it keeps its level 2.
    #[test]
    fn an_import_replies_with_the_level_its_first_form_opens_at() {
        let folder = std::env::temp_dir().join(format!(
            "solidcraft-form-level-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let mut text = String::from("o Sheet\n");
        for i in 0..45 * 45 {
            text.push_str(&format!("v {} {} 0\n", i % 45, i / 45));
        }
        for i in (0..44 * 45).filter(|i| i % 45 != 44) {
            text.push_str(&format!("f {} {} {} {}\n", i + 1, i + 2, i + 47, i + 46));
        }
        text.push_str("o Tile\nv 60 0 0\nv 61 0 0\nv 61 1 0\nv 60 1 0\nf 2026 2027 2028 2029\n");
        let cages = solidcraft_io::form_mesh::read(text.as_bytes(), "sheet.obj", 1.0, &[]).unwrap().objects;
        let (obj, blend) = (folder.join("sheet.obj"), folder.join("sheet.blend"));
        std::fs::write(&obj, text).unwrap();
        std::fs::write(&blend, solidcraft_io::blend::write(&cages).unwrap()).unwrap();
        for (command, path) in [("form.mesh.import", obj), ("form.blend.import", blend)] {
            let mut s = Session::default();
            let reply = s.execute(command, &json!({"path":path})).unwrap();
            let expected = json!([{"name":"Sheet","points":2025,"faces":1936,"levels":1},{"name":"Tile","points":4,"faces":1,"levels":2}]);
            assert_eq!(reply["objects"], expected, "{command}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().levels, 1, "{command}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn mesh_import_stages_obj_polygons_and_stl_triangles_as_forms_that_finish() {
        let folder = std::env::temp_dir().join(format!(
            "solidcraft-form-mesh-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        // A quad box and a pyramid (a quad base and four triangles), as an OBJ draws them.
        let obj = folder.join("cages.obj");
        std::fs::write(
            &obj,
            "o Box\nv 0 0 0\nv 8 0 0\nv 8 8 0\nv 0 8 0\nv 0 0 8\nv 8 0 8\nv 8 8 8\nv 0 8 8\n\
             f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n\
             o Pyramid\nv 20 0 0\nv 28 0 0\nv 28 8 0\nv 20 8 0\nv 24 4 6\nf 9 12 11 10\nf 9 10 13\nf 10 11 13\nf 11 12 13\nf 12 9 13\n",
        )
        .unwrap();
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1]})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().cage.clone();
        let reply = s.execute("form.mesh.import", &json!({"path":obj})).unwrap();
        assert_eq!(reply["objects"], json!([{"name":"Box","points":8,"faces":6,"levels":2},{"name":"Pyramid","points":5,"faces":5,"levels":2}]));
        assert_eq!(reply["rejected"], json!([]));
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.cage.faces.iter().all(|f| f.len() == 4), "the OBJ's quads stay quads");
        assert_eq!(form.imported.as_ref().unwrap().object, "Box");
        assert_eq!(form.parts.len(), 1);
        assert!(s.doc.features.is_empty());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, original);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        // Staged objects are finished or cancelled before another import.
        assert!(s.execute("form.mesh.import", &json!({"path":obj})).is_err());
        s.execute("form.prototype.finish_options", &json!({"tolerance":"0.05 mm"})).unwrap();
        s.execute("form.prototype.commit", &json!({})).unwrap();
        assert_eq!(s.doc.features.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Box", "Pyramid"]);
        for f in &s.doc.features {
            assert!(s.model.result(f.id).unwrap().error.is_none(), "{}", f.name);
        }
        // One named mesh only: the pyramid keeps its quad and its four triangles.
        let mut picked = Session::default();
        picked.execute("form.mesh.import", &json!({"path":obj,"objects":["Pyramid"]})).unwrap();
        let form = picked.forms_prototype.as_ref().unwrap();
        assert!(form.parts.is_empty());
        assert_eq!(form.cage.faces.iter().map(Vec::len).collect::<Vec<_>>(), [4, 3, 3, 3, 3]);
        // An STL octahedron in centimetres: eight triangle faces on six welded points, 10 mm out.
        let corner = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let mut positions = Vec::new();
        for (sx, sy, sz) in
            [(1., 1., 1.), (-1., 1., 1.), (-1., -1., 1.), (1., -1., 1.), (1., 1., -1.), (-1., 1., -1.), (-1., -1., -1.), (1., -1., -1.)]
        {
            let (a, b, c) = (corner(sx, 0., 0.), corner(0., sy, 0.), corner(0., 0., sz));
            positions.extend(if sx * sy * sz > 0.0 { [a, b, c] } else { [a, c, b] });
        }
        let triangles = (0..8u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
        let stl = folder.join("octahedron.stl");
        std::fs::write(&stl, solidcraft_io::stl_binary(&[solidcraft_geom::Mesh { positions, triangles, ..Default::default() }], "octahedron"))
            .unwrap();
        let mut s = Session::default();
        let reply = s.execute("form.mesh.import", &json!({"path":stl,"units":"cm"})).unwrap();
        assert_eq!(reply["objects"], json!([{"name":"octahedron","points":6,"faces":8,"levels":2}]));
        let points = s.forms_prototype.as_ref().unwrap().control_positions();
        let reach = points.iter().map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs())).fold(0.0, f64::max);
        assert!((reach - 10.0).abs() < 1e-5, "{reach}");
        s.execute("form.prototype.commit", &json!({})).unwrap();
        assert_eq!(s.doc.features.len(), 1);
        assert!(s.model.result(s.doc.features[0].id).unwrap().error.is_none(), "a cage of triangles finishes to CAD");
        // Refusals: a 3MF states its own unit, another kind of file is not a mesh, and a file
        // with no editable cage says why each mesh was left out.
        let mut s = Session::default();
        let refused = |s: &mut Session, p: Value| s.execute("form.mesh.import", &p).unwrap_err().to_string();
        assert_eq!(
            refused(&mut s, json!({"path":folder.join("x.3mf"),"units":"mm"})),
            "`units` applies to STL and OBJ files only: a 3MF file states its own"
        );
        assert_eq!(refused(&mut s, json!({"path":folder.join("x.step")})), "choose an OBJ, STL or 3MF file");
        let fan = folder.join("fan.obj");
        std::fs::write(&fan, "o Fan\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 -1 0\nv 0 0 1\nf 1 2 3\nf 2 1 4\nf 1 2 5\n").unwrap();
        assert_eq!(
            refused(&mut s, json!({"path":fan})),
            "no supported control cages: Fan: not an editable cage: subdivision: nonmanifold edge or inconsistent winding"
        );
        assert!(s.forms_prototype.is_none());
        // A named mesh that is refused says why.
        let pair = folder.join("pair.obj");
        std::fs::write(
            &pair,
            "o Good\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no Fan\nv 5 0 0\nv 6 0 0\nv 5 1 0\nv 5 -1 0\nv 5 0 1\nf 4 5 6\nf 5 4 7\nf 4 5 8\n",
        )
        .unwrap();
        assert_eq!(
            refused(&mut s, json!({"path":pair,"objects":["Good","Fan"]})),
            "each selected object must identify one supported mesh: Fan: not an editable cage: subdivision: nonmanifold edge or inconsistent winding"
        );
        // More meshes than one import takes: the way on is to name some.
        let many = folder.join("many.obj");
        let text: String =
            (0..17).map(|k| format!("o T{k}\nv {k} 0 0\nv {k}.5 0 0\nv {k} 1 0\nf {} {} {}\n", 3 * k + 1, 3 * k + 2, 3 * k + 3)).collect();
        std::fs::write(&many, text).unwrap();
        assert_eq!(refused(&mut s, json!({"path":many})), "the file has 17 meshes; name up to 16 of them in `objects`");
        s.execute("form.mesh.import", &json!({"path":many,"objects":["T3","T16"]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().parts.len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }
    /// A closed mesh with a second shell inside it, wound inwards (a hollow part as an STL holds
    /// it): what Finish makes of the cage.
    #[test]
    fn a_mesh_with_an_inner_shell_finishes_to_a_body_with_a_cavity() {
        let folder = std::env::temp_dir().join(format!(
            "solidcraft-form-mesh-cavity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        // A cube of edge `size` centred on the origin, outward or inward, as twelve triangles.
        let cube = |size: f64, inward: bool| {
            let h = size / 2.0;
            let positions: Vec<Vec3> = (0..8)
                .map(|i| Vec3::new(if i & 1 == 1 { h } else { -h }, if i & 2 == 2 { h } else { -h }, if i & 4 == 4 { h } else { -h }))
                .collect();
            let outward: [[u32; 3]; 12] =
                [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
            let triangles = outward.iter().map(|&[a, b, c]| if inward { [a, c, b] } else { [a, b, c] }).collect();
            solidcraft_geom::Mesh { positions, triangles, ..Default::default() }
        };
        let finish = |name: &str, meshes: &[solidcraft_geom::Mesh]| {
            let path = folder.join(format!("{name}.stl"));
            std::fs::write(&path, solidcraft_io::stl_binary(meshes, name)).unwrap();
            let mut s = Session::default();
            s.execute("form.mesh.import", &json!({"path":path})).unwrap();
            let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
            let state = s.model.state();
            let bodies: Vec<_> = state.bodies.iter().filter(|b| b.feature == id).collect();
            assert_eq!(bodies.len(), 1, "{name}: one body");
            crate::kernel::measure(&bodies[0].body).unwrap().volume
        };
        let outer = finish("outer", &[cube(10.0, false)]);
        let inner = finish("inner", &[cube(4.0, false)]);
        let hollow = finish("hollow", &[cube(10.0, false), cube(4.0, true)]);
        assert!(inner > 0.0 && outer > inner, "{outer} {inner}");
        assert!((hollow - (outer - inner)).abs() <= 1e-3 * outer, "hollow {hollow}, outer {outer}, inner {inner}");
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn pipe_sources_and_rigid_offsets_use_the_author_component_frame_once() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        let origin = Vec3::new(78.0, 17.0, 0.0);
        let base = s
            .execute("solid.box", &json!({"corner":[78,17,0],"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let edges: Vec<_> = mesh
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.first().is_some_and(|p| p.dist(origin) < 1e-8) || e.last().is_some_and(|p| p.dist(origin) < 1e-8))
            .map(|(i, _)| i)
            .collect();
        let author = s.execute("component.create", &json!({"name":"Pipe author","grounded":false})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":author["occurrence"],"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true}))
            .unwrap();
        s.execute("form.pipe", &json!({"body":"Support","edges":edges,"diameter":2})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().control_positions();
        let feature = s.execute("form.prototype.commit", &json!({"name":"Pipe","tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        assert_eq!(s.doc.feature(feature).unwrap().component, author["component"].as_u64().unwrap());
        assert_eq!(s.model.state().body("Support").unwrap().component, 0);
        let saved = s.model.saved(&s.doc).unwrap();
        s.model = crate::doc::Model::adopt(&s.doc, &saved).unwrap();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let reopened = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(reopened.len(), original.len());
        assert!(reopened.iter().zip(&original).all(|(a, b)| a.dist(*b) < 1e-6));
        let translation = [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [3, 0, 0, 1]];
        s.execute("form.prototype.transform", &json!({"matrix":translation})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        if let crate::doc::FeatureKind::Box { width, .. } = &mut s.doc_mut().feature_mut(base).unwrap().kind {
            *width = "25 mm".into();
        }
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let positions = form.control_positions();
        let max_x = positions.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let max_y = positions.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((max_x - 101.0).abs() < 1e-5 && (max_y - 42.0).abs() < 1e-5, "{max_x}, {max_y}");
        assert!(form.pipe.as_ref().unwrap().follow_path);
    }
    #[test]
    fn pipe_path_preview_saved_recompute_sculpt_freeze_and_regeneration_are_undoable() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        let base = s.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        let mesh = s.model.state().body("Support").unwrap().mesh();
        let edges: Vec<_> = mesh
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.first().is_some_and(|p| p.len() < 1e-8) || e.last().is_some_and(|p| p.len() < 1e-8))
            .map(|(i, _)| i)
            .collect();
        let request = json!({"body":"Support","edges":edges,"diameter":2});
        s.execute("form.prototype.create", &json!({"size":2,"segments":[1,1,1],"levels":2})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"pipe":request})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().pipe.is_some());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.pipe", &request).unwrap();
        let pipe_before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.pipe", &json!({"curves":["Curve1"],"edges":edges})).unwrap_err();
        assert!(error.to_string().contains("select one sketch path or one body's edges"));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), pipe_before);
        let translation = [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 3, 1]];
        s.execute("form.prototype.transform", &json!({"matrix":translation})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path);
        let feature = s.execute("form.prototype.commit", &json!({"name":"Pipe","tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        assert_eq!(s.model.state().bodies.len(), 2);
        if let crate::doc::FeatureKind::Box { length, .. } = &mut s.doc_mut().feature_mut(base).unwrap().kind {
            *length = "30 mm".into();
        } else {
            panic!("box")
        }
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let saved = s.model.saved(&s.doc).unwrap();
        s.model = crate::doc::Model::adopt(&s.doc, &saved).unwrap();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.control_positions().iter().any(|p| p.x > 29.9));
        let p = f.control_positions()[0] + Vec3::Z * 0.1;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(!s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path);
        let sculpt = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), sculpt);
        assert!(s.execute("form.pipe", &json!({"diameter":3})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), sculpt);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"pipe":{"diameter":3,"regenerate":true}})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().follow_path);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), sculpt);
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        if let crate::doc::FeatureKind::Box { length, .. } = &mut s.doc_mut().feature_mut(base).unwrap().kind {
            *length = "40 mm".into();
        }
        s.refresh();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), sculpt);
    }
    #[test]
    fn form_surface_in_a_placed_component_replaces_the_root_source_in_its_own_frame() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        let base = s
            .execute("solid.box", &json!({"corner":[78,17,0],"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let component = s.execute("component.create", &json!({"name":"Surface author","grounded":false})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence":component["occurrence"],"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true}))
            .unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
        let p = s.forms_prototype.as_ref().unwrap().surface.vertices[4] + Vec3::Z;
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[4],"positions":[[p.x,p.y,p.z]]})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.model.state().body("Support").unwrap().component, 0);
        assert_eq!(s.doc.feature(feature).unwrap().component, component["component"].as_u64().unwrap());
        let bounds = s.model.state().body("Support").unwrap().body.exact_bounds().unwrap();
        assert!((bounds.min.x - 78.0).abs() < 1e-6 && (bounds.min.y - 17.0).abs() < 1e-6 && bounds.min.z.abs() < 1e-6, "{bounds:?}");
        assert!((bounds.max.x - 88.0).abs() < 1e-6 && (bounds.max.y - 27.0).abs() < 1e-6 && bounds.max.z > 2.0, "{bounds:?}");
        if let crate::doc::FeatureKind::Box { height, .. } = &mut s.doc_mut().feature_mut(base).unwrap().kind {
            *height = "3 mm".into();
        } else {
            panic!("expected Box");
        }
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        let saved = s.model.saved(&s.doc).unwrap();
        s.model = crate::doc::Model::adopt(&s.doc, &saved).unwrap();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.control_positions()[4].dist(Vec3::new(83.0, 22.0, 4.0)) < 1e-6);
        assert!(form.profile.as_ref().unwrap().boundary().iter().all(|&i| (form.control_positions()[i].z - 3.0).abs() < 1e-6));
    }
    fn retained_support_fixture(surface: bool) -> (Session, u64, usize) {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
        if surface {
            s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
            let points = &s.forms_prototype.as_ref().unwrap().cage.points;
            let a = points[5] + solidcraft_kernel::api::Vec3::new(0.0, 0.0, 0.4);
            let b = points[6] + solidcraft_kernel::api::Vec3::new(0.0, 0.0, 0.15);
            s.execute("form.prototype.set_vertices", &json!({"vertices":[5,6],"positions":[[a.x,a.y,a.z],[b.x,b.y,b.z]]})).unwrap();
        } else {
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
            let center = s.forms_prototype.as_ref().unwrap().cage.points.iter().position(|p| p.x.abs() < 1e-8 && p.y.abs() < 1e-8).unwrap();
            s.execute("form.prototype.set_vertices", &json!({"vertices":[center],"positions":[[0,0,2]]})).unwrap();
            let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
            s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":0,"tolerance":0.01})).unwrap();
        }
        let feature = s.execute("form.prototype.commit", &json!({"name":"Retained","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.execute("form.repair", &json!({"feature":feature})).is_err(), "healthy support uses ordinary Edit");
        assert!(s.forms_prototype.is_none());
        let crate::doc::FeatureKind::Form { definition, .. } = &mut s.doc_mut().feature_mut(feature).unwrap().kind else { panic!("Form fixture") };
        let definition = definition.as_mut();
        let source = if surface { &mut definition.profile.as_mut().unwrap().source } else { &mut definition.matching.as_mut().unwrap().source };
        let crate::doc::forms::SupportRef::Face { body, .. } = source else { panic!("face support") };
        *body = "Missing retained support".into();
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_some());
        (s, feature, top)
    }
    fn saved_form_source(s: &Session, id: u64) -> crate::doc::forms::Definition {
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(id).unwrap().kind else { panic!("Form fixture") };
        definition.as_ref().clone()
    }
    #[test]
    fn genuine_suppressed_support_reattachment_finishes_with_new_face_names_and_kept_consumers() {
        for surface in [false, true] {
            let mut s = Session::default();
            let request = |name| json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":name,"operation":"new"});
            let lost = s.execute("solid.box", &request("LostSupport")).unwrap()["feature"].as_u64().unwrap();
            let replacement = s.execute("solid.box", &request("RepairSupport")).unwrap()["feature"].as_u64().unwrap();
            let body = s.model.state().body("LostSupport").unwrap().body.clone();
            let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
            if surface {
                s.execute("form.surface", &json!({"body":"LostSupport","face":top,"segments":[3,2],"partition":false})).unwrap();
                let points = &s.forms_prototype.as_ref().unwrap().cage.points;
                let a = points[5] + Vec3::new(0.03, -0.04, 0.4);
                let b = points[6] + Vec3::new(-0.02, 0.01, 0.15);
                s.execute("form.prototype.set_vertices", &json!({"vertices":[5,6],"positions":[[a.x,a.y,a.z],[b.x,b.y,b.z]]})).unwrap();
            } else {
                s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
                let center = s.forms_prototype.as_ref().unwrap().cage.points.iter().position(|p| p.x.abs() + p.y.abs() < 1e-8).unwrap();
                s.execute("form.prototype.set_vertices", &json!({"vertices":[center],"positions":[[0,0,2]]})).unwrap();
                let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
                s.execute("form.prototype.match", &json!({"body":"LostSupport","face":top,"edge":edge,"order":0})).unwrap();
            }
            let id = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
            let source = saved_form_source(&s, id);
            let names_before = s.doc.feature(id).unwrap().face_names.clone();
            assert!(names_before.iter().any(|n| n.starts_with(&format!("F{lost}:"))));
            // Retain an actual healthy incoming whole-body consumer, without
            // undoing it before Finish. Its identity and source body must survive.
            let child = s.execute("solid.move", &json!({"bodies":["RepairSupport"],"translate":[0,0,0.5]})).unwrap()["feature"].as_u64().unwrap();
            let child_before = s.doc.feature(child).unwrap().clone();
            assert!(s.model.result(child).unwrap().error.is_none());
            let logical_face = {
                let state = s.model.state_before(child);
                state
                    .bodies
                    .iter()
                    .find_map(|body| {
                        let names = crate::doc::naming::face_names(body);
                        let index = names.iter().position(|name| name.starts_with(&format!("F{id}:")))?;
                        let at = crate::doc::naming::face_spot(body, index)?.point;
                        Some(crate::doc::construct::GeoRef::Face { at, name: Some(names[index].clone()), body: None })
                    })
                    .unwrap()
            };
            let logical_pick = logical_face.picked_point(&s.model.state_before(child)).unwrap();
            s.execute("timeline.suppress", &json!({"feature":lost,"suppressed":true})).unwrap();
            assert!(s.model.result(id).unwrap().error.is_some());
            assert!(s.model.result(child).unwrap().error.is_none());
            assert_eq!(saved_form_source(&s, id), source);
            let document = serde_json::to_value(s.doc.as_ref()).unwrap();
            assert!(s.execute("form.edit", &json!({"feature":id})).is_err());
            s.execute("form.repair", &json!({"feature":id})).unwrap();
            s.execute("form.prototype.tool.begin", &json!({})).unwrap();
            let preview = if surface {
                json!({"surface":{"body":"RepairSupport","face":top,"segments":[3,2],"partition":false,"reattach":{"swap":false,"reverse_u":false,"reverse_v":false}}})
            } else {
                json!({"matching":{"body":"RepairSupport","face":top,"edge":opening(&source.cage),"order":0}})
            };
            s.execute("form.prototype.tool.preview", &preview).unwrap();
            s.execute("form.prototype.tool.apply", &json!({})).unwrap();
            let repaired = s.forms_prototype.as_ref().unwrap().definition();
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
            assert!(s.forms_prototype.as_ref().unwrap().repair.is_some());
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
            s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
            assert!(s.model.result(id).unwrap().error.is_none());
            assert!(s.model.result(child).unwrap().error.is_none());
            assert_eq!(s.doc.feature(child), Some(&child_before));
            let feature = s.doc.feature(id).unwrap();
            assert_eq!(feature.face_names.len(), names_before.len());
            assert!(feature.face_names.iter().all(|name| name.starts_with(&format!("F{replacement}:"))), "{:?}", feature.face_names);
            assert!(logical_face.picked_point(&s.model.state_before(child)).unwrap().dist(logical_pick) < 1e-7);
            assert_eq!(form_support(&saved_form_source(&s, id)).unwrap().body().as_ref(), "RepairSupport");
            if surface {
                // Surface replaces its selected source and retains that body's
                // ownership; it does not retarget the suppressed body's identity.
                assert!(s.model.state().body("LostSupport").is_none());
                assert_eq!(s.model.state().body("RepairSupport").unwrap().feature, replacement);
            }
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
            assert_eq!(s.doc.feature(id).unwrap().face_names, names_before);
            s.execute("edit.redo", &json!({})).unwrap();
            let encoded = serde_json::to_vec(s.doc.as_ref()).unwrap();
            let document: crate::doc::Document = serde_json::from_slice(&encoded).unwrap();
            let mut reopened = Session { doc: std::sync::Arc::new(document), ..Default::default() };
            reopened.refresh();
            assert!(reopened.model.result(id).unwrap().error.is_none());
            assert!(reopened.model.result(child).unwrap().error.is_none());
            assert_eq!(reopened.doc.feature(child), Some(&child_before));
            reopened.execute("form.edit", &json!({"feature":id})).unwrap();
            assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), repaired);
        }
    }
    #[test]
    fn reattachment_refuses_a_newly_broken_selected_source_face_consumer_atomically() {
        let mut s = Session::default();
        let request = |name| json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":name,"operation":"new"});
        let lost = s.execute("solid.box", &request("LostSupport")).unwrap()["feature"].as_u64().unwrap();
        let replacement = s.execute("solid.box", &request("RepairSupport")).unwrap()["feature"].as_u64().unwrap();
        let body = s.model.state().body("LostSupport").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        s.execute("form.surface", &json!({"body":"LostSupport","face":top,"segments":[3,2],"partition":false})).unwrap();
        let points = &s.forms_prototype.as_ref().unwrap().cage.points;
        let a = points[5] + Vec3::new(0.03, -0.04, 0.4);
        let b = points[6] + Vec3::new(-0.02, 0.01, 0.15);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[5,6],"positions":[[a.x,a.y,a.z],[b.x,b.y,b.z]]})).unwrap();
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let state = s.model.state();
        let selected = crate::doc::forms::SupportRef::face(state.body("RepairSupport").unwrap(), top).unwrap();
        let crate::doc::forms::SupportRef::Face { name, pick, .. } = selected else { panic!("face") };
        assert!(name.starts_with(&format!("F{replacement}:")));
        // This is a genuine, initially supported analytic-face consumer. A
        // curved NURBS cap cannot silently become its analytic plane/cylinder.
        let consumer = s
            .execute(
                "construct.axis.normal_to_face",
                &json!({
                    "face":{"type":"face","at":[pick.x,pick.y,pick.z],"name":name},
                    "point":{"point":[pick.x,pick.y,pick.z]},"name":"Replacement plane normal"
                }),
            )
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        assert!(s.model.result(consumer).unwrap().error.is_none());
        s.execute("timeline.suppress", &json!({"feature":lost,"suppressed":true})).unwrap();
        assert!(s.model.result(id).unwrap().error.is_some());
        assert!(s.model.result(consumer).unwrap().error.is_none());
        s.execute("form.repair", &json!({"feature":id})).unwrap();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"surface":{"body":"RepairSupport","face":top,"segments":[3,2],"partition":false,"reattach":{"swap":false,"reverse_u":false,"reverse_v":false}}})).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let document = serde_json::to_value(s.doc.as_ref()).unwrap();
        let draft = s.forms_prototype.as_ref().unwrap().definition();
        let error = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap_err().to_string();
        assert!(error.contains("reattaching the Form would break"), "{error}");
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), draft);
        assert!(s.model.result(consumer).unwrap().error.is_none());
        s.execute("form.prototype.close", &json!({})).unwrap();
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
    }
    #[test]
    fn a_moved_legacy_support_certificate_keeps_existing_named_faces_on_noop_finish() {
        let mut s = Session::default();
        let base = s.execute("solid.box", &json!({"length":12,"width":8,"height":2,"body_name":"Support","operation":"new"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let movement = s.execute("solid.move", &json!({"bodies":["Support"],"translate":[0,0,0]})).unwrap()["feature"].as_u64().unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2]})).unwrap();
        let points = &s.forms_prototype.as_ref().unwrap().cage.points;
        let a = points[5] + Vec3::new(0.03, -0.04, 0.4);
        let b = points[6] + Vec3::new(-0.02, 0.01, 0.15);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[5,6],"positions":[[a.x,a.y,a.z],[b.x,b.y,b.z]]})).unwrap();
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        // A source-only old-format record has no chart certificate yet. Its
        // existing face references remain authoritative as the source moves.
        let crate::doc::FeatureKind::Form { definition, .. } = &mut s.doc_mut().feature_mut(id).unwrap().kind else { panic!("Form") };
        definition.profile.as_mut().unwrap().chart = None;
        s.refresh();
        let legacy = s.doc.feature(id).unwrap().kind.clone();
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let mut upgraded = legacy.clone();
        let crate::doc::FeatureKind::Form { definition, .. } = &mut upgraded else { panic!("Form") };
        **definition = s.forms_prototype.as_ref().unwrap().definition();
        assert!(definition.profile.as_ref().unwrap().chart.is_some());
        assert!(!form_attachment_changed(&legacy, &upgraded));
        for hint in upgraded.face_points_mut() {
            *hint += Vec3::new(7.0, -4.0, 9.0);
        }
        assert!(!form_attachment_changed(&legacy, &upgraded), "lookup hints do not change named support identity");
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let names = s.doc.feature(id).unwrap().face_names.clone();
        s.execute(
            "timeline.redefine",
            &json!({"feature":base,"command":"solid.box","params":{"length":12,"width":8,"height":3,"body_name":"Support","operation":"new"}}),
        )
        .unwrap();
        s.execute(
            "timeline.redefine",
            &json!({"feature":movement,"command":"solid.move","params":{"bodies":["Support"],"translate":[7,-4,9],"axis":[1,0,0],"angle":90}}),
        )
        .unwrap();
        assert!(s.model.result(id).unwrap().error.is_none());
        let old = s.doc.feature(id).unwrap().kind.clone();
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let edited = s.forms_prototype.as_ref().unwrap().definition();
        let crate::doc::FeatureKind::Form { definition, .. } = &old else { panic!("Form") };
        let mut changed = old.clone();
        let crate::doc::FeatureKind::Form { definition: changed_definition, .. } = &mut changed else { panic!("Form") };
        **changed_definition = edited;
        assert!(!form_attachment_changed(&old, &changed));
        assert_eq!(form_support(definition).unwrap().body().as_ref(), "Support");
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        assert!(s.model.result(id).unwrap().error.is_none());
        assert_eq!(s.doc.feature(id).unwrap().face_names, names);
        // Coincident picks do not make different named bodies or faces the same
        // attachment; test the semantic trigger independently of numeric picks.
        let mut changed = s.doc.feature(id).unwrap().kind.clone();
        let crate::doc::FeatureKind::Form { definition, .. } = &mut changed else { panic!("Form") };
        let crate::doc::forms::SupportRef::Face { name, .. } = &mut definition.profile.as_mut().unwrap().source else { panic!("face") };
        name.push_str("-different-face");
        assert!(form_attachment_changed(&s.doc.feature(id).unwrap().kind, &changed));
    }
    #[test]
    fn retained_support_repair_is_explicit_cancelable_and_recoverable_without_document_mutation() {
        for surface in [false, true] {
            let (mut s, feature, _) = retained_support_fixture(surface);
            let document = serde_json::to_value(s.doc.as_ref()).unwrap();
            let source = saved_form_source(&s, feature);
            assert!(s.execute("form.edit", &json!({"feature":feature})).is_err());
            assert!(s.forms_prototype.is_none());
            let opened = s.execute("form.repair", &json!({"feature":feature})).unwrap();
            assert!(!opened["error"].as_str().unwrap().is_empty());
            let form = s.forms_prototype.as_ref().unwrap();
            assert_eq!(form.definition(), source);
            let marker = form.repair.clone();
            assert!(s.execute("form.edit", &json!({"feature":feature})).is_err());
            assert!(s.execute("form.prototype.commit", &json!({})).is_err());
            assert!(s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[0,0,9]]})).is_err());
            assert!(s.execute("form.prototype.create", &json!({})).is_err());
            s.execute("form.prototype.tool.begin", &json!({})).unwrap();
            assert!(s.execute("form.prototype.tool.apply", &json!({})).is_err());
            assert!(s.execute("form.prototype.tool.preview", &json!({"project":{"tool":"flatten","vertices":[0,1,2]}})).is_err());
            let encoded = crate::forms_prototype::draft::Draft::capture(s.forms_prototype.as_ref().unwrap(), false).encode().unwrap();
            let (recovered, dirty) = crate::forms_prototype::draft::Draft::restore(&s, &encoded).unwrap();
            assert!(!dirty);
            assert_eq!(recovered.definition(), source);
            assert_eq!(recovered.repair, marker);
            assert!(!recovered.has_tool_preview());
            let mut recovered_session = s.scratch();
            recovered_session.forms_prototype = Some(Box::new(recovered));
            assert!(recovered_session.execute("form.prototype.commit", &json!({})).is_err());
            s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
            assert_eq!(s.forms_prototype.as_ref().unwrap().repair, marker);
            s.execute("form.prototype.close", &json!({})).unwrap();
            assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        }
    }
    #[test]
    fn retained_match_reattaches_transactionally_and_persists_after_apply_undo_redo_and_finish() {
        let (mut s, feature, top) = retained_support_fixture(false);
        let saved = saved_form_source(&s, feature);
        let document = serde_json::to_value(s.doc.as_ref()).unwrap();
        s.execute("form.repair", &json!({"feature":feature})).unwrap();
        let edge = opening(&saved.cage);
        let preview = json!({"matching":{"body":"Support","face":top,"edge":edge,"order":0,"tolerance":0.01}});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        // Autosave retains the accepted unresolved source, never a staged replacement.
        let draft = crate::forms_prototype::draft::Draft::capture(s.forms_prototype.as_ref().unwrap(), false).encode().unwrap();
        let (recovered, _) = crate::forms_prototype::draft::Draft::restore(&s, &draft).unwrap();
        assert_eq!(recovered.definition(), saved);
        assert!(recovered.repair.is_some());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), saved);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let repaired = s.forms_prototype.as_ref().unwrap().definition();
        assert!(s.forms_prototype.as_ref().unwrap().repair.is_none());
        assert_ne!(repaired.matching, saved.matching);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), saved);
        assert!(s.forms_prototype.as_ref().unwrap().repair.is_some());
        assert!(s.execute("form.prototype.commit", &json!({})).is_err());
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().repair.is_none());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), repaired);
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let encoded = serde_json::to_vec(s.doc.as_ref()).unwrap();
        let document: crate::doc::Document = serde_json::from_slice(&encoded).unwrap();
        let mut reopened = Session { doc: std::sync::Arc::new(document), ..Default::default() };
        reopened.refresh();
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), repaired);
    }
    #[test]
    fn retained_reattachment_preview_rejects_changed_upstream_source_until_requalified() {
        let (mut s, feature, top) = retained_support_fixture(true);
        s.execute("form.repair", &json!({"feature":feature})).unwrap();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = json!({"surface":{"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false,"reattach":{"swap":false,"reverse_u":false,"reverse_v":false}}});
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        let candidate = s.forms_prototype.as_ref().unwrap().definition();
        let crate::doc::FeatureKind::Box { height, .. } = &mut s.doc_mut().features[0].kind else { panic!("Box") };
        *height = "2 mm".into();
        s.refresh();
        assert!(s.execute("form.prototype.tool.apply", &json!({})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), candidate);
        assert!(s.forms_prototype.as_ref().unwrap().repair.is_some());
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let repaired = s.forms_prototype.as_ref().unwrap();
        assert!(repaired.repair.is_none());
        assert!(repaired.profile.as_ref().unwrap().rest.iter().all(|p| (p.z - 1.0).abs() < 1e-9));
        for (index, height) in [(5, 0.4), (6, 0.15)] {
            assert!((repaired.cage.points[index].z - 1.0 - height).abs() < 1e-9);
        }
    }
    #[test]
    fn retained_surface_all_eight_explicit_mappings_preserve_sculpt_frames_and_cad_cell_identity() {
        use solidcraft_kernel::api::Vec3;
        let (mut template, feature, top) = retained_support_fixture(true);
        // Two independent, asymmetric three-dimensional sculpt vectors on an
        // unequal grid. These are retained source data, not a geometric oracle.
        let crate::doc::FeatureKind::Form { definition, .. } = &mut template.doc_mut().feature_mut(feature).unwrap().kind else { panic!("Form") };
        let source = definition.as_mut();
        source.profile.as_mut().unwrap().partition = true;
        source.cage.points[5] += Vec3::new(0.03, -0.04, 0.0);
        source.cage.points[6] += Vec3::new(-0.02, 0.01, 0.0);
        template.refresh();
        let retained = saved_form_source(&template, feature);
        let original_document = serde_json::to_value(template.doc.as_ref()).unwrap();
        let old = retained.profile.as_ref().unwrap();
        let old_u = (old.rest[1] - old.rest[0]).normalized().unwrap();
        let old_v = (old.rest[4] - old.rest[0]).normalized().unwrap();
        let old_n = old_u.cross(old_v).normalized().unwrap();
        for bits in 0..8 {
            let swap = bits & 4 != 0;
            let reverse_u = bits & 1 != 0;
            let reverse_v = bits & 2 != 0;
            let mut s = template.scratch();
            s.execute("form.repair", &json!({"feature":feature})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), retained);
            s.execute("form.prototype.tool.begin", &json!({})).unwrap();
            s.execute("form.prototype.tool.preview",&json!({"surface":{"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":true,"reattach":{"swap":swap,"reverse_u":reverse_u,"reverse_v":reverse_v}}})).unwrap_or_else(|e|panic!("mapping {bits}: {e}"));
            let repaired = s.forms_prototype.as_ref().unwrap().definition();
            let profile = repaired.profile.as_ref().unwrap();
            assert_eq!(repaired.cage.faces, retained.cage.faces, "logical face IDs/winding stay retained");
            assert_eq!(profile.segments, [3, 2]);
            let state = match_state(&s).unwrap();
            let support = state.body("Support").unwrap();
            let face = crate::kernel::face_geometry(&support.body, top).unwrap();
            let span = crate::kernel::face_parameter_span(&support.body, top).unwrap();
            let eval = |u: f64, v: f64| face.surface.eval(span[0][0] + u * (span[0][1] - span[0][0]), span[1][0] + v * (span[1][1] - span[1][0])).0;
            // Native planar derivatives establish the expected physical frame
            // independently of Profile's finite-difference grid_frame helper.
            let native_u = (eval(1.0, 0.0) - eval(0.0, 0.0)).normalized().unwrap() * if reverse_u { -1.0 } else { 1.0 };
            let native_v = (eval(0.0, 1.0) - eval(0.0, 0.0)).normalized().unwrap() * if reverse_v { -1.0 } else { 1.0 };
            let (new_u, new_v) = if swap { (native_v, native_u) } else { (native_u, native_v) };
            let new_n = new_u.cross(new_v).normalized().unwrap();
            let parity = if swap ^ reverse_u ^ reverse_v { -1.0 } else { 1.0 };
            assert!((new_n.dot(old_n) - parity).abs() < 1e-9, "mapping {bits} has a known handedness");
            let boundary = old.boundary();
            for j in 0..=2 {
                for i in 0..=3 {
                    let logical = [i as f64 / 3.0, j as f64 / 2.0];
                    let mut uv = if swap { [logical[1], logical[0]] } else { logical };
                    if reverse_u {
                        uv[0] = 1.0 - uv[0];
                    }
                    if reverse_v {
                        uv[1] = 1.0 - uv[1];
                    }
                    let index = j * 4 + i;
                    let rest = eval(uv[0], uv[1]);
                    assert!(profile.rest[index].dist(rest) < 1e-9, "mapping {bits}, guide {index} native correspondence");
                    let delta = retained.cage.points[index] - old.rest[index];
                    let expected = if boundary.contains(&index) {
                        rest
                    } else {
                        rest + new_u * delta.dot(old_u) + new_v * delta.dot(old_v) + new_n * delta.dot(old_n)
                    };
                    assert!(repaired.cage.points[index].dist(expected) < 1e-9, "mapping {bits}, guide {index} physical sculpt vector");
                    assert!(((repaired.cage.points[index] - rest).len() - delta.len()).abs() < 1e-9);
                }
            }
            let fit = profile.fit(&state, &repaired.cage, &repaired.placement, 0.01).unwrap_or_else(|e| panic!("mapping {bits} fit: {e}"));
            assert!(fit.farthest <= 0.01);
            assert!(
                !fit.solid.is_surface() && fit.solid.shell_count() == 1 && fit.solid.validity().is_empty(),
                "mapping {bits} must sew as one valid solid"
            );
            let roots = fit.patch_roots.as_ref().unwrap_or_else(|| panic!("mapping {bits} lost a qualified rectangular CAD grid"));
            let mut sorted = roots.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..6).collect::<Vec<_>>(), "mapping {bits} retains all six logical CAD cells");
            for (native, &logical) in roots.iter().enumerate() {
                let geometry = crate::kernel::face_geometry(&fit.patch, native).unwrap();
                let corners: Vec<_> = geometry.loops.iter().flatten().map(|edge| edge.at(0.0).unwrap().0).collect();
                for &vertex in &retained.cage.faces[logical] {
                    let expected = repaired.placement.point(repaired.cage.points[vertex]);
                    assert!(
                        corners.iter().any(|point| point.dist(expected) <= 0.01),
                        "mapping {bits}, native cell {native} incorrectly names logical cell {logical}"
                    );
                }
            }
            assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), original_document, "preview must not rewrite accepted source");
            s.execute("form.prototype.tool.apply", &json!({})).unwrap();
            s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap_or_else(|e| panic!("mapping {bits} Finish: {e}"));
            assert!(s.model.result(feature).unwrap().error.is_none());
            let document: crate::doc::Document = serde_json::from_value(serde_json::to_value(s.doc.as_ref()).unwrap()).unwrap();
            let mut reopened = Session { doc: std::sync::Arc::new(document), ..Default::default() };
            reopened.refresh();
            reopened.execute("form.edit", &json!({"feature":feature})).unwrap_or_else(|e| panic!("mapping {bits} source-only reopen: {e}"));
            assert_eq!(
                reopened.forms_prototype.as_ref().unwrap().definition(),
                repaired,
                "mapping {bits} must reopen without rotating, resetting or inverting saved source"
            );
            assert_eq!(saved_form_source(&template, feature), retained);
            assert_eq!(serde_json::to_value(template.doc.as_ref()).unwrap(), original_document);
        }
    }
    #[test]
    fn retained_surface_uses_explicit_fixed_density_mapping_and_preserves_both_sculpt_offsets() {
        use solidcraft_kernel::api::Vec3;
        let (mut s, feature, top) = retained_support_fixture(true);
        let saved = saved_form_source(&s, feature);
        let old_profile = saved.profile.as_ref().unwrap();
        s.execute("form.repair", &json!({"feature":feature})).unwrap();
        assert!(
            s.execute(
                "form.surface",
                &json!({"body":"Support","face":top,"segments":[3,2],"reattach":{"swap":false,"reverse_u":false,"reverse_v":false}})
            )
            .is_err()
        );
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        assert!(s.execute("form.prototype.tool.preview", &json!({"surface":{"body":"Support","face":top,"segments":[3,2]}})).is_err());
        assert!(
            s.execute(
                "form.prototype.tool.preview",
                &json!({"surface":{"body":"Support","face":top,"segments":[2,2],"reattach":{"swap":false,"reverse_u":false,"reverse_v":false}}})
            )
            .is_err()
        );
        let preview = json!({"surface":{"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false,"reattach":{"swap":true,"reverse_u":true,"reverse_v":false}}});
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        let current = s.forms_prototype.as_ref().unwrap();
        let profile = current.profile.as_ref().unwrap();
        assert_eq!(current.cage.faces, saved.cage.faces);
        assert_eq!(profile.segments, [3, 2]);
        // Independently evaluate the explicitly requested swapped/reversed native chart.
        let source_state = match_state(&s).unwrap();
        let source = source_state.body("Support").unwrap();
        let geometry = crate::kernel::face_geometry(&source.body, top).unwrap();
        let span = crate::kernel::face_parameter_span(&source.body, top).unwrap();
        for j in 0..=2 {
            for i in 0..=3 {
                let uv = [1.0 - j as f64 / 2.0, i as f64 / 3.0];
                let expected =
                    geometry.surface.eval(span[0][0] + uv[0] * (span[0][1] - span[0][0]), span[1][0] + uv[1] * (span[1][1] - span[1][0])).0;
                assert!(profile.rest[j * 4 + i].dist(expected) < 1e-9);
            }
        }
        for (index, height) in [(5, 0.4), (6, 0.15)] {
            let before = saved.cage.points[index] - old_profile.rest[index];
            let after = current.cage.points[index] - profile.rest[index];
            assert!((before.len() - height).abs() < 1e-9);
            assert!((after.len() - height).abs() < 1e-9, "sculpt length must survive explicit reattachment");
            assert!(after.dot(Vec3::Z) > 0.0, "this orientation keeps the top face normal");
        }
        let repaired = current.definition();
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), saved);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), saved);
        assert!(s.forms_prototype.as_ref().unwrap().repair.is_some());
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), repaired);
        s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let document: crate::doc::Document = serde_json::from_value(serde_json::to_value(s.doc.as_ref()).unwrap()).unwrap();
        let mut reopened = Session { doc: std::sync::Arc::new(document), ..Default::default() };
        reopened.refresh();
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), repaired);
    }
    #[test]
    fn independent_form_keeps_the_sculpt_and_unlocks_topology_without_replacing_the_support() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let base = s.model.state().bodies[0].body.clone();
        let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2]})).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[4],"positions":[[5,5,3]]})).unwrap();
        let attached = s.forms_prototype.as_ref().unwrap().definition();
        assert!(s.execute("form.prototype.refine", &json!({"faces":[0]})).is_err());
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        assert!(s.execute("form.prototype.detach_surface", &json!({})).is_err());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert!(s.execute("form.prototype.isolate", &json!({"isolated":1})).is_err());
        let isolated = s.execute("form.prototype.isolate", &json!({"isolated":true})).unwrap();
        assert_eq!(isolated["isolated"], true);
        assert!(s.body_visible("Support"));
        let result = s.execute("form.prototype.detach_surface", &json!({})).unwrap();
        assert_eq!(result["isolated"], true);
        assert!(result["profile"].is_null());
        assert!(s.execute("form.prototype.detach_surface", &json!({})).is_err());
        let free = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(free.cage, attached.cage);
        assert_eq!(free.placement, attached.placement);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), attached);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), free);
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().hierarchy.is_some());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 2);
        assert!(state.body("Support").unwrap().body.same_shape(&base));
        assert!(state.bodies.iter().any(|b| b.feature == id && b.body.is_surface()));
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let reopened = s.forms_prototype.as_ref().unwrap();
        assert!(!reopened.isolated);
        assert_eq!(reopened.definition(), free);
    }
    #[test]
    fn prepared_form_edits_keep_an_isolation_change_made_while_they_computed() {
        use crate::forms_prototype::FormTargetSpace;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face"})).unwrap();
        let isolated = |s: &Session| s.forms_prototype.as_ref().unwrap().isolated;
        let target = |z: f64| json!({"vertices":[0],"positions":[[-21,-20,z]]});
        // A prepared transform, whether it moves a point or changes nothing.
        for (z, edits) in [(1.0, true), (1.0, false)] {
            let show_only = !isolated(&s);
            let prepared = s.prepare_form_transform(FormTargetSpace::Control, target(z)).unwrap().compute().unwrap();
            s.execute("form.prototype.isolate", &json!({"isolated":show_only})).unwrap();
            let (changed, reply) = s.accept_form_transform(prepared).unwrap();
            assert_eq!(changed, edits);
            assert_eq!(reply["isolated"], show_only);
            assert_eq!(isolated(&s), show_only);
        }
        assert!(!isolated(&s));
        // A computed command.
        let prepared = s.scratch().compute_commands(&[("form.prototype.set_vertices".into(), target(2.0))], None).unwrap();
        s.execute("form.prototype.isolate", &json!({"isolated":true})).unwrap();
        let replies = s.accept_commands(prepared).unwrap();
        assert_eq!(replies[0].1["isolated"], true);
        assert!(isolated(&s));
        assert_eq!(s.forms_prototype.as_ref().unwrap().control_positions()[0].z, 2.0);
        // The computed command's own choice is the newer one.
        let prepared = s.scratch().compute_commands(&[("form.prototype.isolate".into(), json!({"isolated":false}))], None).unwrap();
        let replies = s.accept_commands(prepared).unwrap();
        assert_eq!(replies[0].1["isolated"], false);
        assert!(!isolated(&s));
    }
    #[test]
    fn undoing_an_independent_form_restores_the_finish_operation_it_replaced() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let base = s.model.state().bodies[0].body.clone();
        let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        let operation = |s: &Session| s.forms_prototype.as_ref().unwrap().finish_options.operation.clone();
        s.execute("form.prototype.create", &json!({"primitive":"box","size":4})).unwrap();
        let primitive = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.finish_options", &json!({"operation":"cut"})).unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2]})).unwrap();
        assert_eq!(operation(&s).as_deref(), Some("cut"));
        let free = s.execute("form.prototype.detach_surface", &json!({})).unwrap();
        assert_eq!(free["finish_options"]["operation"], "new");
        let attached = s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(attached["finish_options"]["operation"], "cut");
        // The independent form stays on New Body each time it comes back, also from an autosave.
        let free = s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(free["finish_options"]["operation"], "new");
        let mut recovered = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        for s in [&mut s, &mut recovered] {
            assert_eq!(operation(s).as_deref(), Some("new"));
            s.execute("form.prototype.undo", &json!({})).unwrap();
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), primitive);
            assert_eq!(operation(s).as_deref(), Some("cut"));
        }
        // Finish without an operation takes the staged one.
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(matches!(s.doc.feature(id).unwrap().kind, crate::doc::FeatureKind::Form { operation: crate::doc::Operation::Cut, .. }));
        // With no operation staged, Undo returns to none.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[2,2]})).unwrap();
        assert_eq!(operation(&s), None);
        s.execute("form.prototype.detach_surface", &json!({})).unwrap();
        let mut recovered = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        for s in [&mut s, &mut recovered] {
            assert_eq!(operation(s).as_deref(), Some("new"));
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(operation(s), None);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(operation(s).as_deref(), Some("new"));
        }
    }

    #[test]
    fn form_surface_guides_keep_the_rim_preview_cancel_and_saved_editing() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let base = s.model.state().bodies[0].body.clone();
        let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"size":2,"segments":[1,1,1]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"surface":{"body":"Support","face":top}})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().profile.is_some());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let original = f.control_positions();
        let ids: Vec<_> = (0..original.len()).collect();
        let positions: Vec<_> = original.iter().map(|p| [p.x, p.y, p.z + 1.0]).collect();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":ids,"positions":positions})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!((f.cage.points[4].z - original[4].z - 1.0).abs() < 1e-9);
        assert!(f.profile.as_ref().unwrap().boundary().iter().all(|&i| f.cage.points[i] == original[i]));
        let source = f.definition();
        assert!(s.execute("form.prototype.refine", &json!({"faces":[0]})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(!s.model.state().bodies[0].body.is_surface());
        let saved = s.model.saved(&s.doc).unwrap();
        s.model = crate::doc::Model::adopt(&s.doc, &saved).unwrap();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, source.cage);
        assert!(s.forms_prototype.as_ref().unwrap().profile.is_some());
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.model.state().bodies[0].body.same_shape(&base));
    }
    #[test]
    fn matched_open_tools_cap_for_join_and_cut_and_reopen_without_changing_the_source_cage() {
        use solidcraft_kernel::api::Vec3;
        for operation in ["join", "cut"] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"corner":[-1,-1,-2],"length":2,"width":2,"height":2,"body_name":"Support","operation":"new"})).unwrap();
            let body = s.model.state().bodies[0].clone();
            let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
            s.execute("form.prototype.create", &json!({"dimensions":[2,2,2],"segments":[3,3,3],"levels":2})).unwrap();
            let cage = &s.forms_prototype.as_ref().unwrap().cage;
            let z = if operation == "join" { -1.0 } else { 1.0 };
            let faces: Vec<_> =
                cage.faces.iter().enumerate().filter(|(_, f)| f.iter().all(|&i| (cage.points[i].z - z).abs() < 1e-9)).map(|(i, _)| i).collect();
            s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
            if operation == "cut" {
                // The pocket leaves the source's side walls immediately. A
                // straight, coincident wall needs trimming and is tested below.
                let cage = &s.forms_prototype.as_ref().unwrap().cage;
                let vertices: Vec<_> = cage.points.iter().enumerate().filter(|(_, p)| p.z < 1.0 - 1e-9).map(|(i, _)| i).collect();
                let positions: Vec<_> = vertices
                    .iter()
                    .map(|&i| {
                        let p = cage.points[i];
                        [p.x * 0.7, p.y * 0.7, 1.0 + (p.z - 1.0) * 0.75]
                    })
                    .collect();
                s.execute("form.prototype.set_vertices", &json!({"vertices":vertices,"positions":positions})).unwrap();
            }
            let matrix = crate::doc::rigid(Vec3::Z * if operation == "join" { 1.0 } else { -1.0 }, Vec3::ZERO, Vec3::Z, 0.0);
            s.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
            let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
            s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":1,"adjacent_faces":true})).unwrap();
            let source = s.forms_prototype.as_ref().unwrap().definition();
            let mut commit = json!({"name":"Matched tool","operation":operation,"tolerance":0.01});
            if operation == "join" {
                commit["targets"] = json!(["Support"]);
            }
            let reply = s.execute("form.prototype.commit", &commit).unwrap();
            let feature = reply["feature"].as_u64().unwrap();
            assert!(s.model.result(feature).unwrap().warning.is_none(), "{operation}: {:?}", s.model.result(feature).unwrap().warning);
            if operation == "join" {
                let mut document = s.doc.as_ref().clone();
                let linked = document.add_component(Some("Linked support"), 0).unwrap();
                let local = document.add_component(Some("Local part"), 0).unwrap();
                document.features[0].component = linked;
                document.feature_mut(feature).unwrap().component = local;
                let own = document
                    .add_feature(
                        crate::doc::FeatureKind::Box {
                            corner: crate::doc::point_expr(Vec3::new(20.0, 0.0, 0.0)),
                            length: "2".into(),
                            width: "2".into(),
                            height: "2".into(),
                            operation: crate::doc::Operation::NewBody,
                            centred: false,
                            turn: None,
                        },
                        None,
                    )
                    .unwrap();
                let own = document.feature_mut(own).unwrap();
                own.component = local;
                own.body_names = vec!["Support".into()];
                let own = document.features.pop().unwrap();
                document.features.insert(1, own);
                let mut model = crate::doc::Model::new();
                model.evaluate(&document);
                let error = model.result(feature).unwrap().error.as_ref().unwrap();
                assert!(error.contains("ambiguous") && error.contains("Linked support"), "{error}");
                assert_eq!(model.state().bodies.len(), 2);
                assert!((crate::kernel::measure(&model.state().body("Support").unwrap().body).unwrap().volume - 8.0).abs() < 1e-8);
            }
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1);
            let result = &state.bodies[0].body;
            assert!(!result.is_surface() && result.validity().is_empty());
            let volume = crate::kernel::measure(result).unwrap().volume;
            assert!(if operation == "join" { volume > 8.1 } else { volume > 0.0 && volume < 7.9 }, "{operation}: {volume}");
            let saved = s.model.saved(&s.doc).unwrap();
            s.model = crate::doc::Model::adopt(&s.doc, &saved).unwrap();
            let pattern =
                s.execute("solid.pattern.rectangular", &json!({"features":["Matched tool"],"dir1":[1,0,0],"count1":2,"spacing1":5})).unwrap();
            let pattern = pattern["feature"].as_u64().unwrap();
            assert!(s.model.result(pattern).unwrap().error.is_none());
            let patterned = s.model.state();
            assert_eq!(patterned.bodies.len(), 1, "Form pattern must retain the source operation");
            let patterned_volume = crate::kernel::measure(&patterned.bodies[0].body).unwrap().volume;
            let expected = if operation == "join" { 2.0 * volume - 8.0 } else { volume };
            assert!((patterned_volume - expected).abs() < 0.02, "{operation} pattern: {patterned_volume}, expected {expected}");
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("form.edit", &json!({"feature":feature})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().cage, source.cage);
            assert!(s.forms_prototype.as_ref().unwrap().matching.as_ref().unwrap().adjacent_faces);
            s.execute("form.prototype.close", &json!({})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(s.doc.features.len(), 1);
            assert!((crate::kernel::measure(&s.model.state().bodies[0].body).unwrap().volume - 8.0).abs() < 1e-8);
        }
    }
    #[test]
    fn a_closed_form_cut_that_misses_its_target_keeps_the_form_separately() {
        let mut session = Session::default();
        session.execute("solid.box", &json!({"corner":[40,40,40],"length":10,"width":10,"height":10,"body_name":"Stock"})).unwrap();
        session.execute("form.prototype.create", &json!({"primitive":"box","size":8,"segments":[1,1,1]})).unwrap();
        let finish = session.execute("form.prototype.commit", &json!({"operation":"cut","targets":["Stock"],"tolerance":0.05})).unwrap();
        let id = finish["feature"].as_u64().unwrap();
        let result = session.model.result(id).unwrap();
        assert!(result.warning.as_ref().is_some_and(|warning| warning.contains("Form kept separately")));
        let bodies = &result.state.bodies;
        assert_eq!(bodies.len(), 2);
        assert!(bodies.iter().any(|b| b.name == "Stock"));
        assert!(bodies.iter().any(|b| b.feature == id && b.is_closed()));
    }

    #[test]
    fn a_closed_form_cut_can_remove_its_complete_target() {
        let mut session = Session::default();
        session.execute("solid.box", &json!({"corner":[-0.5,-0.5,-0.5],"length":1,"width":1,"height":1,"body_name":"Stock"})).unwrap();
        session.execute("form.prototype.create", &json!({"primitive":"box","size":20,"segments":[1,1,1]})).unwrap();
        let finish = session.execute("form.prototype.commit", &json!({"operation":"cut","targets":["Stock"],"tolerance":0.05})).unwrap();
        let id = finish["feature"].as_u64().unwrap();
        let result = session.model.result(id).unwrap();
        assert!(result.error.is_none(), "{:?}", result.error);
        assert_eq!(result.warning.as_deref(), Some("the cut removes all of `Stock`"));
        assert!(result.state.bodies.is_empty());
        session.execute("edit.undo", &json!({})).unwrap();
        assert!(session.model.state().body("Stock").is_some());
        session.execute("edit.redo", &json!({})).unwrap();
        assert!(session.model.state().bodies.is_empty());
    }

    #[test]
    fn a_closed_form_can_cut_multiple_solid_targets() {
        let mut session = Session::default();
        for (name, x) in [("Left", -3.0), ("Right", 2.0)] {
            session.execute("solid.box", &json!({"corner":[x,0.6,-12],"length":1,"width":1,"height":10,"body_name":name})).unwrap();
        }
        session.execute("form.prototype.create", &json!({"primitive":"box","size":12,"segments":[2,2,2],"levels":2})).unwrap();
        let reply = session.execute("form.prototype.commit", &json!({"operation":"cut","targets":["Left","Right"],"tolerance":0.05})).unwrap();
        let result = session.model.result(reply["feature"].as_u64().unwrap()).unwrap();
        assert!(result.error.is_none() && result.warning.is_none(), "{:?}", result.warning);
        assert_eq!(result.state.bodies.len(), 2);
        for name in ["Left", "Right"] {
            let body = result.state.body(name).unwrap();
            let volume = crate::kernel::measure(&body.body).unwrap().volume;
            assert!(body.is_closed() && (0.0..10.0).contains(&volume), "{name}: {volume}");
        }
    }

    #[test]
    fn an_import_refuses_only_invalid_names_it_would_store_for_staged_parts() {
        let mut session = Session::default();
        session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let definition = session.forms_prototype.as_ref().unwrap().definition();
        for bad in [String::new(), "x".repeat(257), "bad\0name".into()] {
            assert!(crate::forms_prototype::Form::from_import(vec![(bad.clone(), definition.clone(), 0)]).is_ok());
            let error = crate::forms_prototype::Form::from_import(vec![("Active".into(), definition.clone(), 0), (bad, definition.clone(), 0)])
                .err()
                .unwrap();
            assert!(error.to_string().contains("invalid imported Form object name"));
        }
    }

    #[test]
    fn a_matched_cut_trims_coincident_form_walls_and_conserves_volume() {
        use crate::kernel::history::BodyHistory;
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner":[-1,-1,-2],"length":2,"width":2,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let base = s.model.state().bodies[0].clone();
        let top = (0..base.body.face_count()).find(|&i| base.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"dimensions":[2,2,2],"segments":[3,3,3],"levels":2})).unwrap();
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        let faces: Vec<_> =
            cage.faces.iter().enumerate().filter(|(_, f)| f.iter().all(|&i| (cage.points[i].z - 1.0).abs() < 1e-9)).map(|(i, _)| i).collect();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
        s.execute("form.prototype.transform", &json!({"matrix":crate::doc::rigid(-Vec3::Z,Vec3::ZERO,Vec3::Z,0.0)})).unwrap();
        let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":1,"adjacent_faces":true})).unwrap();
        let definition = s.forms_prototype.as_ref().unwrap().definition();
        let (skin, _) = crate::doc::forms::convert(&definition, 0.01).unwrap();
        let mesh = skin.mesh(&crate::doc::kernel::MeshTolerance::chord(0.01)).unwrap();
        let free: Vec<_> = mesh.edge_faces.iter().enumerate().filter_map(|(i, faces)| (faces.len() == 1).then_some(i)).collect();
        let picks: Vec<_> = crate::kernel::edge_geometry(&skin, &free).unwrap().iter().map(|curve| curve.at(0.5).unwrap().0).collect();
        let cap = crate::kernel::patch_edges_on_face(&skin, &picks, &base.body, top, 0.001).unwrap();
        let cutter = crate::kernel::stitch(&[&skin, &cap], 0.001).unwrap();
        let cutter_volume = crate::kernel::measure(&cutter).unwrap().volume;
        let trimmed =
            crate::kernel::replace_matched_face(&base.body, top, &skin, true, 0.001).unwrap().expect("coincident walls trimmed in their planes");
        assert!(!trimmed.is_surface() && trimmed.shell_count() == 1 && trimmed.validity().is_empty());
        trimmed.history().unwrap().check(&trimmed, &[&base.body, &skin]).unwrap();
        let kept = crate::kernel::measure(&trimmed).unwrap().volume;
        assert!((kept + cutter_volume - 8.0).abs() < 0.003, "exact wall trimming conserves volume: {kept} + {cutter_volume}");
        assert!((crate::kernel::measure(&base.body).unwrap().volume - 8.0).abs() < 1e-10, "the support remains untouched");
        let feature = s.execute("form.prototype.commit", &json!({"operation":"cut","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let evaluated = s.model.result(feature).unwrap();
        assert!(evaluated.warning.is_none() && evaluated.error.is_none(), "{evaluated:?}");
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let remaining = state.body("Support").unwrap();
        assert!(!remaining.body.is_surface() && remaining.body.validity().is_empty());
        let volume = remaining.measure().unwrap().volume;
        assert!(volume > 0.0 && (volume + cutter_volume - 8.0).abs() < 0.003, "{volume} + {cutter_volume} mmÂ³");
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().matching.as_ref().unwrap().adjacent_faces);
    }
    #[test]
    fn open_or_disjoint_combinations_keep_the_base_and_editable_form_with_a_warning() {
        for primitive in ["face", "box"] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"corner":[20,20,0],"length":2,"width":2,"height":2,"body_name":"Support","operation":"new"})).unwrap();
            let before = s.model.state().bodies[0].body.clone();
            s.execute("form.prototype.create", &json!({"primitive":primitive,"size":2,"segments":[1,1,1],"levels":2})).unwrap();
            let feature = s.execute("form.prototype.commit", &json!({"operation":"join","targets":["Support"],"tolerance":0.01})).unwrap()["feature"]
                .as_u64()
                .unwrap();
            assert!(s.model.result(feature).unwrap().warning.is_some());
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 2);
            assert!(state.body("Support").unwrap().body.same_shape(&before));
            s.execute("form.edit", &json!({"feature":feature})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().parameters.kind, primitive);
        }
    }
    #[test]
    fn matched_dimensions_install_the_qualified_source_and_preserve_the_fixed_seam() {
        fn fixed_seam(body: &crate::kernel::Body) {
            let edges: std::collections::BTreeSet<_> = (0..body.face_count())
                .flat_map(|face| crate::kernel::face_boundaries(body, face).unwrap().into_iter().flatten())
                .filter_map(|edge| edge.neighbor.is_none().then_some(edge.edge))
                .collect();
            assert!(!edges.is_empty(), "the matched sheet must retain its free rim");
            for edge in crate::kernel::edge_geometry(body, &edges.into_iter().collect::<Vec<_>>()).unwrap() {
                for i in 0..=8 {
                    let point = edge.at(i as f64 / 8.0).unwrap().0;
                    assert!(point.z.abs() <= 0.0011, "the CAD seam moved off the fixed support: {point:?}");
                    let side = (point.x.abs() - 2.0).abs().min((point.y.abs() - 3.0).abs());
                    assert!(
                        side <= 0.0011 && point.x.abs() <= 2.0011 && point.y.abs() <= 3.0011,
                        "the CAD seam moved off the support's rectangular rim: {point:?}"
                    );
                }
            }
        }
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length":4,"width":6,"height":1,"corner":[-2,-3,-1],"operation":"new","body_name":"Support"})).unwrap();
        let support = session.model.state().bodies[0].clone();
        let top = (0..support.body.face_count()).find(|&face| support.body.planar_face(face).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
        session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":1})).unwrap();
        let centre = session.forms_prototype.as_ref().unwrap().cage.points.iter().position(|p| p.x.abs() < 1e-9 && p.y.abs() < 1e-9).unwrap();
        session.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[0,0,2]]})).unwrap();
        let edge = opening(&session.forms_prototype.as_ref().unwrap().cage);
        session.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":0,"tolerance":0.01})).unwrap();
        let before = session.forms_prototype.as_ref().unwrap().definition();
        let initial_body = crate::doc::forms::convert(&before, 0.01).unwrap().0;
        fixed_seam(&initial_body);
        let height = initial_body.exact_bounds().unwrap().size().z;
        assert!(height > 0.1);
        let target = height + 1.0;
        assert!((target - before.parameters.dimensions[2]).abs() > 0.01);
        let undo = session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        session.execute("form.prototype.parameters", &json!({"dimensions":[4,6,target],"tolerance":0.01})).unwrap();
        let form = session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], undo + 1);
        assert!(form.match_report.as_ref().unwrap().position_mm <= 0.001);
        let installed = form.definition();
        let installed_body = crate::doc::forms::convert(&installed, 0.01).unwrap().0;
        fixed_seam(&installed_body);
        assert!((installed_body.exact_bounds().unwrap().size().z - target).abs() <= 0.01);
        let state = match_state(&session).unwrap();
        let (solved, report) = installed.matching.as_ref().unwrap().recompute(&installed, &state, 0.01).unwrap();
        assert!(report.position_mm <= 0.001);
        assert!(
            solved.cage.points.iter().zip(&installed.cage.points).all(|(a, b)| a.dist(*b) <= 1e-6),
            "the installed source must already satisfy the support solve"
        );
        let solved_body = crate::doc::forms::convert(&solved, 0.01).unwrap().0;
        fixed_seam(&solved_body);
        assert!((solved_body.exact_bounds().unwrap().size().z - target).abs() <= 0.01);

        // The fixed four-millimetre rim makes a two-millimetre X extent impossible.
        let inspect = session.forms_prototype.as_ref().unwrap().inspect();
        assert!(session.execute("form.prototype.parameters", &json!({"dimensions":[2,6,target],"tolerance":0.01})).is_err());
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), installed);
        assert_eq!(session.forms_prototype.as_ref().unwrap().inspect(), inspect);
        session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), before);
        session.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), installed);
        let feature = session.execute("form.prototype.commit", &json!({"operation":"new","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let computed = session.execute("timeline.compute_all", &json!({})).unwrap();
        assert_eq!(computed["errors"], 0);
        let state = session.model.state();
        let body = &state.bodies.iter().find(|body| body.feature == feature).unwrap().body;
        assert!((body.exact_bounds().unwrap().size().z - target).abs() <= 0.01, "saved source recomputation must retain the qualified CAD extent");
        fixed_seam(body);
    }

    #[test]
    fn associative_match_preview_cancel_history_and_upstream_recompute() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        let support = s
            .execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[-2,-3,0],"operation":"new","body_name":"Support"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let body = s.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let edge = opening(&original.cage);
        let params = json!({"body":body.name,"face":top,"edge":edge,"order":1});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let reply = s.execute("form.prototype.tool.preview", &json!({"matching":params})).unwrap();
        assert!(reply["match_report"]["position_mm"].as_f64().unwrap() <= 0.001);
        assert!(s.forms_prototype.as_ref().unwrap().matching.is_some());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
        // Face-to-wire selection retains the exact B-rep boundary identities,
        // independent of whichever display plans have already been prepared.
        let expected_edges = crate::kernel::face_boundaries(&body.body, top)
            .unwrap()
            .into_iter()
            .flatten()
            .map(|boundary| boundary.edge)
            .collect::<std::collections::BTreeSet<_>>();
        let names = crate::doc::naming::edge_names(&body);
        let expected_names = expected_edges.iter().map(|&i| names[i].clone()).collect::<std::collections::BTreeSet<_>>();
        for quality in [crate::doc::display_quality::DisplayQuality::Coarse, crate::doc::display_quality::DisplayQuality::Ultra] {
            assert!(body.plan_mesh_at(quality).is_some());
            let mut wire_params = params.clone();
            wire_params["wire_from_face"] = json!(true);
            s.execute("form.prototype.tool.begin", &json!({})).unwrap();
            s.execute("form.prototype.tool.preview", &json!({"matching":wire_params})).unwrap();
            let source = &s.forms_prototype.as_ref().unwrap().matching.as_ref().unwrap().source;
            let crate::doc::forms::SupportRef::Wire { edges, .. } = source else { panic!("face boundary did not become an exact support wire") };
            assert_eq!(edges.iter().map(|edge| edge.name.clone()).collect::<std::collections::BTreeSet<_>>(), expected_names);
            s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        }
        s.execute("form.prototype.match", &params).unwrap();
        let matched = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), matched);
        let feature = s.execute("form.prototype.commit", &json!({"operation":"new","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        if let crate::doc::FeatureKind::Box { length, height, .. } = &mut s.doc_mut().features.iter_mut().find(|f| f.id == support).unwrap().kind {
            *length = "8 mm".into();
            *height = "10 mm".into();
        } else {
            panic!("support is not a Box");
        }
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 2);
        let form = state.bodies.iter().find(|b| b.feature == feature).unwrap();
        let bounds = form.body.outline_bounds();
        assert!((bounds.min.x + 2.0).abs() < 0.002 && (bounds.max.x - 6.0).abs() < 0.002);
        assert!((bounds.min.z - 10.0).abs() < 0.002 && (bounds.max.z - 10.0).abs() < 0.002);
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().surface.mesh.positions.iter().all(|p| (p.z - 10.0).abs() < 0.002));
    }
    #[test]
    fn matching_refined_symmetric_form_preserves_leaf_identity_and_reopens() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":4,"width":6,"height":1,"corner":[-2,-3,-0.875],"operation":"new","body_name":"Support"})).unwrap();
        let body = s.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let h = original.hierarchy.as_ref().unwrap();
        let edge = opening(&original.cage);
        let matched = s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":1})).unwrap();
        assert!(matched["match_report"]["position_mm"].as_f64().unwrap() <= 0.001);
        assert!(matched["match_report"]["tangent_deg"].as_f64().unwrap() <= 0.1);
        let definition = s.forms_prototype.as_ref().unwrap().definition();
        let updated = definition.hierarchy.as_ref().unwrap();
        assert_eq!(updated.base, h.base);
        assert_eq!(updated.leaves, h.leaves);
        assert_eq!(updated.controls, h.controls);
        assert_eq!(updated.evaluate().unwrap(), definition.cage);
        assert_eq!(definition.symmetry, original.symmetry);
        definition.symmetry.as_ref().unwrap().validate_reflection(&definition.cage).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().logical.faces, h.layout().unwrap().faces);
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.hierarchy.as_ref().unwrap().leaves, h.leaves);
        assert_eq!(form.hierarchy.as_ref().unwrap().controls, h.controls);
        form.symmetry.as_ref().unwrap().validate_reflection(&form.cage).unwrap();
        let ring = solidcraft_feature_forms::matching::opening(&form.cage, edge).unwrap();
        assert!(ring.iter().all(|&v| (form.surface.vertices[v].z - 0.125).abs() < 0.002));
    }
    /// Match's `order` and Surface's `continuity` take the continuity words every other command
    /// takes (`g1`, either case) as well as the numbers the design keeps, and both make the same
    /// Form; anything else is refused with the words it takes.
    #[test]
    fn form_continuity_takes_its_word_or_its_number() {
        let support = || {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":4,"width":6,"height":1,"corner":[-2,-3,-1],"body_name":"Support"})).unwrap();
            let body = s.model.state().bodies[0].body.clone();
            let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
            (s, top)
        };
        let matched = |order: Value| {
            let (mut s, top) = support();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
            let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
            s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":order})).map(|_| {
                let form = s.forms_prototype.as_ref().unwrap().definition();
                (form.matching.as_ref().unwrap().config.order, form.cage)
            })
        };
        let by_number = matched(json!(1)).unwrap();
        assert_eq!(by_number.0, 1);
        assert_eq!(matched(json!("g1")).unwrap(), by_number);
        assert_eq!(matched(json!("G1")).unwrap(), by_number);
        let surfaced = |continuity: Value| {
            let (mut s, top) = support();
            s.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":continuity,"partition":false}))
                .map(|_| s.forms_prototype.as_ref().unwrap().profile.as_ref().unwrap().continuity)
        };
        assert_eq!(surfaced(json!("g1")).unwrap(), 1);
        assert_eq!(surfaced(json!(0)).unwrap(), surfaced(json!("g0")).unwrap());
        for bad in [json!("tangent"), json!(-1), json!(true)] {
            let error = matched(bad.clone()).unwrap_err().to_string();
            assert!(error.contains("g0, g1 or g2"), "{bad}: {error}");
        }
    }
    #[test]
    fn refining_a_matched_opening_rebinds_its_original_curve_coordinates() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":4,"width":6,"height":1,"corner":[-2,-3,-1],"body_name":"Support"})).unwrap();
        let body = s.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":1})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        let matched = before.matching.as_ref().unwrap();
        let old_ring = solidcraft_feature_forms::matching::opening(&before.cage, matched.config.edge).unwrap();
        let count = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let reply = s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert_eq!(reply["undo"].as_u64(), Some(count + 1));
        assert!(reply["match_report"]["position_mm"].as_f64().unwrap() <= 0.001);
        let refined = s.forms_prototype.as_ref().unwrap().definition();
        let rebound = refined.matching.as_ref().unwrap();
        let new_ring = solidcraft_feature_forms::matching::opening(&refined.cage, rebound.config.edge).unwrap();
        assert_eq!(new_ring.len(), old_ring.len() * 2);
        assert_eq!(rebound.crease_ancestors.len(), 1);
        for (&id, coordinate) in old_ring.iter().zip(&matched.coordinates) {
            let index = new_ring.iter().position(|&v| v == id).unwrap();
            assert_eq!(&rebound.coordinates[index], coordinate);
        }
        assert_eq!(rebound.source, matched.source);
        assert_eq!(refined.hierarchy.as_ref().unwrap().evaluate().unwrap(), refined.cage);
        refined.symmetry.as_ref().unwrap().validate_reflection(&refined.cage).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), refined);
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().matching.as_ref().unwrap().coordinates, rebound.coordinates);
    }
    #[test]
    fn base_edge_extrusion_reports_the_translated_rim_for_repeated_polygon_edits() {
        for sides in [4, 5] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":1})).unwrap();
            let mut definition = s.forms_prototype.as_ref().unwrap().definition();
            definition.cage = solidcraft_feature_forms::Cage {
                points: (0..sides)
                    .map(|i| {
                        let angle = std::f64::consts::TAU * i as f64 / sides as f64;
                        solidcraft_kernel::api::Vec3::new(4.0 * angle.det_cos(), 4.0 * angle.det_sin(), 0.0)
                    })
                    .collect(),
                faces: vec![(0..sides).collect()],
                ..Default::default()
            };
            s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 1, None).unwrap()));
            let mut edge = [0, 1];
            for step in 1..=2 {
                let before = s.forms_prototype.as_ref().unwrap().definition();
                s.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,1],"checkpoint":true})).unwrap();
                let form = s.forms_prototype.as_ref().unwrap();
                assert_eq!(form.cage.faces.len(), before.cage.faces.len() + 1);
                assert_eq!(form.extruded_edges().len(), 1);
                let rim = form.extruded_edges()[0];
                assert!(!rim.iter().any(|v| edge.contains(v)));
                assert!(rim.iter().all(|&v| (form.cage.points[v].z - step as f64).abs() < 1e-9));
                assert_eq!(form.inspect()["undo"], step);
                edge = rim;
            }
        }
    }
    #[test]
    fn matched_form_reopen_and_finish_resolve_saved_and_staged_fit_tolerances() {
        let (mut session, _, _) = matched_extrusion_case(0, false);
        let id = session.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        session.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(active_tolerance(&session, None).unwrap(), 0.05);
        session.forms_prototype.as_mut().unwrap().finish_options.tolerance = Some("0.075 mm".into());
        assert_eq!(active_tolerance(&session, None).unwrap(), 0.075);
        assert_eq!(active_tolerance(&session, Some(0.1)).unwrap(), 0.1);
        session.execute("form.prototype.commit", &json!({})).unwrap();
        let crate::doc::FeatureKind::Form { tolerance, .. } = &session.doc.feature(id).unwrap().kind else { panic!("saved Form") };
        assert_eq!(tolerance.as_str(), "0.075 mm");
        let crate::doc::FeatureKind::Form { tolerance, .. } = &mut std::sync::Arc::make_mut(&mut session.doc).feature_mut(id).unwrap().kind else {
            panic!("saved Form")
        };
        *tolerance = "missing_fit_budget".into();
        let document = session.doc.clone();
        assert!(session.execute("form.edit", &json!({"feature":id})).is_err(), "reopening must resolve the saved fit expression");
        assert!(session.forms_prototype.is_none());
        assert_eq!(session.doc, document);
    }

    fn matched_extrusion_case(order: usize, refined: bool) -> (Session, usize, usize) {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,-1],"body_name":"Support"})).unwrap();
        let body = s.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":2})).unwrap();
        if refined {
            s.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
        }
        let form = s.forms_prototype.as_ref().unwrap();
        let ring = crate::doc::forms::match_openings(&form.cage, form.hierarchy.as_ref()).unwrap().remove(0);
        s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[ring[0],ring[1]],"order":order})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let interior = form.logical.faces.iter().position(|f| !f.is_empty() && f.iter().all(|v| !ring.contains(v))).unwrap();
        let rim = form.logical.faces.iter().position(|f| f.iter().any(|v| ring.contains(v))).unwrap();
        (s, interior, rim)
    }
    #[test]
    fn derived_matched_extrusion_feedback_keeps_the_opening_and_never_authors_state() {
        for order in [0, 1, 2] {
            for refined in [false, true] {
                let (s, face, _) = matched_extrusion_case(order, refined);
                let form = s.forms_prototype.as_ref().unwrap();
                let before = form.inspect();
                let document = s.doc.clone();
                let recovery = crate::recovery::capture_bytes(&s).unwrap();
                let response = form.prepare_extrusion_preview(&[face], &[], solidcraft_kernel::api::Vec3::Z * 0.2, true).unwrap();
                let a = response.preview(solidcraft_kernel::api::Vec3::Z * 0.2).unwrap();
                let b = response.preview(solidcraft_kernel::api::Vec3::Z * 0.8).unwrap();
                let middle = response.preview(solidcraft_kernel::api::Vec3::Z * 0.5).unwrap();
                assert_ne!(a.mesh.positions, b.mesh.positions);
                assert_eq!(a.mesh.triangles, b.mesh.triangles);
                for ((a, b), middle) in a.mesh.positions.iter().zip(&b.mesh.positions).zip(&middle.mesh.positions) {
                    assert!(((*a + *b) * 0.5).dist(*middle) < 1e-7);
                }
                assert!(b.mesh.normals.iter().all(|normal| normal.is_finite()));
                let target = solidcraft_kernel::api::Vec3::new(0.12, -0.09, 0.8);
                let extrapolated = response.preview(target).unwrap();
                let direct = form.prepare_extrusion_preview(&[face], &[], target, true).unwrap().preview(target).unwrap();
                for (actual, expected) in extrapolated.mesh.positions.iter().zip(&direct.mesh.positions) {
                    assert!(actual.dist(*expected) < 1e-7, "feedback must agree with an independent application of the shared topology operation");
                }
                let ring = crate::doc::forms::match_openings(&form.cage, form.hierarchy.as_ref()).unwrap().remove(0);
                let mut seams = 0;
                for (edge, path) in form.surface.boundaries.iter().filter(|(edge, _)| ring.contains(&edge[0]) && ring.contains(&edge[1])) {
                    let current = b.boundaries.iter().find(|(other, _)| other == edge).unwrap();
                    assert_eq!(&current.1, path, "a pending extrusion cannot move its accepted support opening");
                    seams += 1;
                }
                assert!(seams > 0);
                assert!(response.preview(solidcraft_kernel::api::Vec3::new(f64::NAN, 0.0, 0.0)).is_err());
                assert_eq!(form.inspect(), before);
                assert_eq!(s.doc, document);
                assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
            }
        }
    }
    #[test]
    fn extruding_matched_interior_faces_preserves_the_seam_and_one_drag_checkpoint() {
        for order in [0, 1, 2] {
            let (mut s, interior, rim) = matched_extrusion_case(order, false);
            let before = s.forms_prototype.as_ref().unwrap().definition();
            let depth = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
            let mut numeric = s.scratch();
            for (checkpoint, z) in [(true, 0.2), (false, 1.0)] {
                let reply =
                    s.execute("form.prototype.extrude_drag", &json!({"faces":[interior],"displacement":[0,0,z],"checkpoint":checkpoint})).unwrap();
                assert_eq!(reply["undo"], depth + 1);
                assert!(reply["match_report"]["position_mm"].as_f64().unwrap() <= 0.001);
                if order > 0 {
                    assert!(reply["match_report"]["tangent_deg"].as_f64().unwrap() <= 0.1);
                }
                if order == 2 {
                    assert!(reply["match_report"]["curvature_relative"].as_f64().unwrap() <= 0.01);
                }
            }
            let after = s.forms_prototype.as_ref().unwrap().definition();
            assert_eq!(after.cage.faces.len(), before.cage.faces.len() + 4);
            assert!(after.cage.points.iter().any(|p| p.z > 0.5), "the cap must retain the extrusion");
            assert_eq!(after.matching.as_ref().unwrap().coordinates, before.matching.as_ref().unwrap().coordinates);
            assert_eq!(after.matching.as_ref().unwrap().source, before.matching.as_ref().unwrap().source);
            assert_eq!(after.hierarchy.as_ref().unwrap().evaluate().unwrap(), after.cage);
            let accepted = s.forms_prototype.as_ref().unwrap().inspect();
            assert!(s.execute("form.prototype.extrude_drag", &json!({"faces":[rim],"displacement":[0,0,2],"checkpoint":false})).is_err());
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), accepted);
            numeric.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[interior],"displacement":[0,0,1]})).unwrap();
            assert_eq!(numeric.forms_prototype.as_ref().unwrap().definition(), after);
            assert!(numeric.execute("form.prototype.extrude_drag", &json!({"faces":[interior],"displacement":[0,0,2],"checkpoint":false})).is_err());

            let recovered = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
            assert_eq!(recovered.forms_prototype.as_ref().unwrap().definition(), after);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
            let state = match_state(&s).unwrap();
            let (definition, report) = after.matching.as_ref().unwrap().recompute(&after, &state, 0.01).unwrap();
            s.forms_prototype.as_mut().unwrap().refresh_match_preview(definition, report).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], depth + 1, "release qualification belongs to the drag");
        }
    }
    #[test]
    fn matched_extrusion_rejects_opening_changes_atomically_and_keeps_its_source_after_reopen() {
        use solidcraft_kernel::api::Vec3;
        let (mut s, interior, rim) = matched_extrusion_case(1, true);
        let before = s.forms_prototype.as_ref().unwrap().definition();
        let old = s.forms_prototype.as_ref().unwrap().inspect();
        let edge = before.matching.as_ref().unwrap().config.edge;
        for params in [
            json!({"tool":"extrude_faces","faces":[rim],"displacement":[0,0,1]}),
            json!({"tool":"extrude_edges","edges":[edge],"displacement":[0,0,1]}),
        ] {
            assert!(s.execute("form.prototype.topology", &params).is_err());
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), old);
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        }
        assert!(s.execute("form.prototype.extrude_drag", &json!({"faces":[rim],"displacement":[0,0,1]})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), old);
        s.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[interior],"displacement":[0,0,0.5]})).unwrap();
        let after = s.forms_prototype.as_ref().unwrap().definition();
        let saved_hierarchy = serde_json::to_value(after.hierarchy.as_ref().unwrap()).unwrap();
        let operation = &saved_hierarchy["extrusions"][0];
        let cells: Vec<_> = operation["cells"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group.as_array().unwrap())
            .map(|cell| cell.as_u64().unwrap() as usize)
            .collect();
        let displacement = Vec3::Z * 0.5;
        let replay = solidcraft_feature_forms::stable_extrusion::faces(&before.cage, &cells, displacement).unwrap();
        assert_eq!(replay.cage.faces, after.cage.faces);
        assert!(replay.cap.iter().any(|(source, cap)| source != cap), "the fixture must have new cap controls");
        for (&source, &cap) in &replay.cap {
            assert!(
                after.cage.points[cap].dist(before.cage.points[source] + displacement) <= 1e-6,
                "the original extrusion must retain its displacement"
            );
        }
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let source_definition = |session: &Session| match &session.doc.feature(feature).unwrap().kind {
            crate::doc::FeatureKind::Form { definition, .. } => definition.as_ref().clone(),
            _ => panic!("expected the persisted Form source"),
        };
        let saved_source = source_definition(&s);
        assert!(s.model.result(feature).unwrap().error.is_none());
        assert_eq!(s.model.state().bodies.len(), 2);
        let package = s.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&package).unwrap());
        assert_eq!(source_definition(&reopened), saved_source, "source reopening must be exact");
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(source_definition(&reopened), saved_source, "resolving the edit must not rewrite persisted source");
        let restored = reopened.forms_prototype.as_ref().unwrap();
        assert_eq!(restored.matching.as_ref().unwrap().coordinates, before.matching.as_ref().unwrap().coordinates);
        assert_eq!(serde_json::to_value(restored.hierarchy.as_ref().unwrap()).unwrap()["extrusions"], saved_hierarchy["extrusions"]);
        assert_eq!(restored.hierarchy.as_ref().unwrap().leaves, after.hierarchy.as_ref().unwrap().leaves);
        assert!(reopened.execute("form.prototype.extrude_drag", &json!({"faces":[interior],"displacement":[0,0,2],"checkpoint":false})).is_err());
        reopened.execute("form.prototype.close", &json!({})).unwrap();

        if let crate::doc::FeatureKind::Box { height, .. } = &mut reopened.doc_mut().features[0].kind {
            *height = "1.5 mm".into();
        } else {
            panic!("expected Box support");
        }
        reopened.refresh();
        assert!(reopened.model.result(feature).unwrap().error.is_none());
        assert_eq!(source_definition(&reopened), saved_source, "support refresh must not rewrite persisted source");
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(source_definition(&reopened), saved_source, "opening a resolved edit must leave its authored source exact");
        let form = reopened.forms_prototype.as_ref().unwrap();
        let ring = crate::doc::forms::match_openings(&form.cage, form.hierarchy.as_ref()).unwrap().remove(0);
        assert!(ring.iter().all(|&v| (form.surface.vertices[v].z - 0.5).abs() <= 0.001));
        assert_eq!(form.matching.as_ref().unwrap().coordinates, before.matching.as_ref().unwrap().coordinates);
        let resolved_hierarchy = serde_json::to_value(form.hierarchy.as_ref().unwrap()).unwrap();
        assert_eq!(resolved_hierarchy["extrusions"].as_array().unwrap().len(), saved_hierarchy["extrusions"].as_array().unwrap().len());
        for (resolved, authored) in resolved_hierarchy["extrusions"].as_array().unwrap().iter().zip(saved_hierarchy["extrusions"].as_array().unwrap())
        {
            for key in ["level", "cells", "edges", "first_vertex", "delta", "face_offsets", "edge_offsets"] {
                assert_eq!(resolved[key], authored[key], "resolved operation descriptor {key}");
            }
        }
        assert_eq!(form.hierarchy.as_ref().unwrap().leaves, after.hierarchy.as_ref().unwrap().leaves);
        assert_eq!(form.hierarchy.as_ref().unwrap().evaluate().unwrap(), form.cage);
        for (&source, &cap) in &replay.cap {
            assert!(form.cage.points[cap].dist(after.cage.points[cap]) <= 1e-6, "the support solve must retain unaffected free cap controls");
            if source != cap {
                assert!(
                    (form.cage.points[cap] - form.cage.points[source]).dist(after.cage.points[cap] - after.cage.points[source]) <= 1e-6,
                    "the wall must retain the authored source-to-cap displacement"
                );
            }
        }
        let state = match_state(&reopened).unwrap();
        let resolved = form.definition();
        let mut repeated = resolved.clone();
        for _ in 0..3 {
            let (next, report) = repeated.matching.as_ref().unwrap().recompute(&repeated, &state, 0.01).unwrap();
            assert!(report.position_mm <= 0.001 && report.tangent_deg <= 0.1);
            assert_eq!(next.cage.faces, resolved.cage.faces);
            assert_eq!(next.cage.points.len(), resolved.cage.points.len());
            for (actual, expected) in next.cage.points.iter().zip(&resolved.cage.points) {
                assert!(actual.dist(*expected) <= 1e-6, "repeated support recomputation must not accumulate geometric drift");
            }
            assert_eq!(next.hierarchy.as_ref().unwrap().evaluate().unwrap(), next.cage);
            repeated = next;
        }
        assert_eq!(source_definition(&reopened), saved_source, "pure recomputation must preserve the full persisted authoring source");
    }
    #[test]
    fn matching_a_trimmed_opening_keeps_the_hidden_subdivision_stencil() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":2,"height":1,"corner":[-1,-1,-1],"operation":"new","body_name":"Support"})).unwrap();
        let body = s.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[6,6,1],"segments":[3,3,1],"levels":2})).unwrap();
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        let center = cage.faces.iter().position(|f| f.iter().all(|&v| cage.points[v].x.abs() < 1.01 && cage.points[v].y.abs() < 1.01)).unwrap();
        let hidden = (0..cage.faces.len()).filter(|&f| f != center).collect::<Vec<_>>();
        s.execute("form.prototype.refine", &json!({"faces":[center],"counts":[2,2]})).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":hidden})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let h = original.hierarchy.as_ref().unwrap();
        let rings = crate::doc::forms::match_openings(&original.cage, Some(h)).unwrap();
        assert_eq!(rings.len(), 1);
        let edge = [rings[0][0], rings[0][1]];
        assert!(solidcraft_feature_forms::matching::opening(&original.cage, edge).is_err(), "the selected edge is an evaluator interior");
        for order in [0, 2] {
            let reply = s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":order})).unwrap();
            assert!(reply["match_report"]["position_mm"].as_f64().unwrap() <= 0.001);
            if order == 2 {
                assert!(reply["match_report"]["tangent_deg"].as_f64().unwrap() <= 0.1);
                assert!(reply["match_report"]["curvature_relative"].as_f64().unwrap() <= 0.01);
            }
            let matched = s.forms_prototype.as_ref().unwrap().definition();
            assert_eq!(matched.hierarchy.as_ref().unwrap().leaves, h.leaves);
            assert_eq!(matched.cage.faces, original.cage.faces);
            let (cad, report) = crate::doc::forms::convert(&matched, 0.01).unwrap();
            assert!(cad.is_surface());
            let bounds = cad.outline_bounds();
            assert!(bounds.min.dist(Vec3::new(-1.0, -1.0, 0.0)) < 0.002);
            assert!(bounds.max.dist(Vec3::new(1.0, 1.0, 0.0)) < 0.002);
            assert!(report.patch_roots.iter().all(|&id| h.leaves[id].active));
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
    }
    #[test]
    fn matching_respects_mirrored_controls_and_rejects_an_incompatible_support() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        for (name, x) in [("Support", -2), ("Offset", -1)] {
            s.execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[x,-3,0],"operation":"new","body_name":name})).unwrap();
        }
        let state = s.model.state();
        let top = |name: &str| {
            let body = &state.body(name).unwrap().body;
            (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap()
        };
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let edge = opening(&original.cage);
        let reply = s.execute("form.prototype.match", &json!({"body":"Support","face":top("Support"),"edge":edge,"order":1})).unwrap();
        assert!(reply["match_report"]["position_mm"].as_f64().unwrap() <= 0.001);
        assert!(reply["match_report"]["tangent_deg"].as_f64().unwrap() <= 0.1);
        let matched = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(matched.symmetry, original.symmetry);
        matched.symmetry.as_ref().unwrap().validate_reflection(&matched.cage).unwrap();
        assert!(s.execute("form.prototype.match", &json!({"body":"Offset","face":top("Offset"),"edge":edge,"order":1})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), matched);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), matched);
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let reopened = s.forms_prototype.as_ref().unwrap();
        assert_eq!(reopened.symmetry, matched.symmetry);
        reopened.symmetry.as_ref().unwrap().validate_reflection(&reopened.cage).unwrap();
        assert!(reopened.surface.mesh.positions.iter().all(|p| (p.z - 8.0).abs() < 0.002));
    }
    #[test]
    fn matching_support_picks_and_recomputation_use_the_authoring_component_frame() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        let support = s
            .execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[78,17,0],"body_name":"Support","operation":"new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let body = s.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let created = s.execute("component.create", &json!({"name":"Matched panel","grounded":false})).unwrap();
        let component = created["component"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence":created["occurrence"],"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true}))
            .unwrap();
        let frame = s.doc.component_transform(component);
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[6,4,1],"segments":[2,2,2],"levels":2})).unwrap();
        s.execute("form.prototype.transform", &json!({"matrix":frame})).unwrap();
        let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.match", &json!({"body":body.name,"face":top,"edge":edge,"order":1})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"operation":"new","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.doc.feature(feature).unwrap().component, component);
        if let crate::doc::FeatureKind::Box { height, .. } = &mut s.doc_mut().features.iter_mut().find(|f| f.id == support).unwrap().kind {
            *height = "10 mm".into();
        } else {
            panic!("expected Box");
        }
        s.refresh();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.surface.mesh.positions.iter().all(|p| (p.z - 10.0).abs() < 0.002));
        assert!(form.surface.mesh.positions.iter().all(|p| p.x >= 77.998 && p.x <= 82.002 && p.y >= 16.998 && p.y <= 23.002));
    }
    fn opening(cage: &solidcraft_feature_forms::Cage) -> [usize; 2] {
        let ring = cage.boundary_loops().unwrap().remove(0);
        [ring[0], ring[1]]
    }
    fn seam(cage: &solidcraft_feature_forms::Cage) -> Vec<[usize; 2]> {
        let f = &cage.faces[0];
        f.iter().copied().zip(f.iter().copied().cycle().skip(1)).take(f.len()).map(|(a, b)| [a, b]).collect()
    }
    #[test]
    fn refined_collapse_uses_the_normal_tool_and_keeps_qualified_edits_atomic() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","size":8,"spans":1,"levels":2})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        s.execute("form.prototype.finish_options", &json!({"tolerance":"0.05 mm"})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let initial = source.hierarchy.as_ref().unwrap().layout().unwrap();
        let leaf = &initial.faces[1];
        let picks = [leaf[3], leaf[0]];
        let before = s.doc.to_json();
        let params = json!({"topology":{"tool":"weld","vertices":picks,"tolerance":0.05}});
        for apply in [false, true] {
            s.execute("form.prototype.tool.begin", &json!({})).unwrap();
            s.execute("form.prototype.tool.preview", &params).unwrap();
            let edited = s.forms_prototype.as_ref().unwrap();
            let site = edited.hierarchy.as_ref().unwrap().validated_boundary_collapse().unwrap().unwrap();
            assert_eq!(edited.logical.faces[site.face], site.boundary);
            assert_eq!(edited.logical.faces[site.retained_neighbor], initial.faces[site.retained_neighbor]);
            assert_eq!(edited.cage, source.cage);
            assert!(edited.selectable_control(site.point));
            assert!(picks.iter().all(|&id| !edited.selectable_control(id)));
            assert_eq!(s.doc.to_json(), before);
            let command = if apply { "form.prototype.tool.apply" } else { "form.prototype.tool.cancel" };
            s.execute(command, &json!({})).unwrap();
            if !apply {
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
            }
        }
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let neighbor = leaf[1];
        let local = form.cage.points[neighbor];
        let old = form.definition();
        let target = local + Vec3::Z * 0.5;
        let params = json!({"vertices":[neighbor],"positions":[[target.x,target.y,target.z]]});
        assert!(s.execute("form.prototype.set_vertices", &params).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), old);
        let prepared = s.prepare_form_transform(crate::forms_prototype::FormTargetSpace::Control, params).unwrap();
        assert!(prepared.compute().is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), old);
        let before_refusal = s.forms_prototype.as_ref().unwrap().inspect();
        let projection = json!({
            "tool":"flatten","points":"control","vertices":[neighbor,leaf[2]],
            "direction":[0,0,1],"origin":[0,0,0.5]
        });
        assert!(s.execute("form.prototype.project", &projection).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before_refusal);
        let target = local + Vec3::X * 0.125;
        let params = json!({"vertices":[neighbor],"positions":[[target.x,target.y,target.z]]});
        let prepared = s.prepare_form_transform(crate::forms_prototype::FormTargetSpace::Control, params).unwrap().compute().unwrap();
        assert!(s.accept_form_transform(prepared).unwrap().0);
        assert_ne!(s.forms_prototype.as_ref().unwrap().definition(), old);

        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.model.state().bodies[0].body.edge_count(), 6);
        let saved = s.doc.to_json();
        let mut reopened = Session::new(crate::doc::Document::from_json(&saved).unwrap());
        reopened.refresh();
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().logical.faces[1].len(), 3);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), saved);
    }

    /// A closed box cage, refined on its bottom and top, sculpted; Unweld cuts it at its middle ring
    /// 4..8 into the lower half (points 0..8) and the upper half (points 4..12).
    fn refined_unweld_source() -> crate::doc::forms::Definition {
        use crate::doc::forms::{Definition, Placement};
        use solidcraft_feature_forms::{Cage, hierarchy::Hierarchy, primitives::Parameters};
        use solidcraft_kernel::api::Vec3;
        let mut points = Vec::new();
        for z in [-5.0, 0.0, 5.0] {
            for (x, y) in [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)] {
                points.push(Vec3::new(x, y, z));
            }
        }
        let mut faces = Vec::new();
        for ring in [0, 4] {
            for i in 0..4 {
                let a = ring + i;
                let b = ring + (i + 1) % 4;
                faces.push(vec![a, b, b + 4, a + 4]);
            }
        }
        faces.extend([vec![3, 2, 1, 0], vec![8, 9, 10, 11]]);
        let mut h =
            Hierarchy::new(Cage { points, faces, ..Default::default() }).unwrap().subdivide(&[8], [2, 2]).unwrap().subdivide(&[9], [4, 4]).unwrap();
        let cage = h.evaluate().unwrap();
        let centers: Vec<_> =
            h.controls.iter().filter(|&(&i, &birth)| birth == 1 && cage.points[i].x == 0. && cage.points[i].y == 0.).map(|(&id, _)| id).collect();
        assert_eq!(centers.len(), 2);
        h.add_deltas(&centers, &[Vec3::Z * 0.25, Vec3::Z * 0.35]).unwrap();
        Definition {
            cage: h.evaluate().unwrap(),
            hierarchy: Some(h.clone()),
            placement: Placement { origin: Vec3::new(2., -3., 4.), ..Default::default() },
            parameters: Parameters { kind: "box".into(), dimensions: [8., 8., 10.], ..Default::default() },
            matching: None,
            pipe: None,
            profile: None,
            imported: None,
            symmetry: None,
            frozen: Default::default(),
            result: None,
        }
    }
    #[test]
    fn refined_unweld_hands_each_half_the_frozen_points_it_keeps() {
        let source = refined_unweld_source();
        let mut s = Session::new(crate::doc::Document::new("Refined Unweld"));
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(source, 2, None).unwrap()));
        let first = s.execute("form.prototype.commit", &json!({"name":"Original","tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        s.execute("form.edit", &json!({"feature":first})).unwrap();
        // A bottom corner, a seam point and a top corner.
        s.execute("form.prototype.freeze", &json!({"vertices":[0, 4, 8]})).unwrap();
        let points = s.forms_prototype.as_ref().unwrap().cage.points.clone();
        s.execute("form.prototype.unweld", &json!({"edges":[[4, 5], [5, 6], [6, 7], [7, 4]],"name":"Upper"})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let other = &f.parts.values().next().unwrap().definition;
        assert_eq!(f.frozen, [0, 4].into());
        assert_eq!(other.frozen, [4, 8].into());
        for id in [0, 4] {
            assert_eq!(f.cage.points[id], points[id]);
        }
    }
    #[test]
    fn match_rebinding_inside_an_edit_cannot_move_frozen_points() {
        let (mut s, interior, _) = matched_extrusion_case(2, true);
        let (insert, _, _) = insert_records(s.forms_prototype.as_ref().unwrap(), interior);
        let edits = [
            ("form.prototype.refine", json!({"faces":[interior],"counts":[2,2]})),
            ("form.prototype.extrude_drag", json!({"faces":[interior],"displacement":[0,0,1],"checkpoint":true})),
            ("form.prototype.insert_points", insert),
        ];
        // Point 0 of one level on both sides of the edit.
        let corner = |s: &Session| s.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().evaluate_at_depth(1).unwrap().points[0];
        // While the rim lies on its support, rebinding Match leaves it there, so these edits go through.
        for (name, args) in &edits {
            let mut kept = s.scratch();
            kept.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
            let before = corner(&kept);
            kept.execute(name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(corner(&kept), before, "{name}");
            assert_eq!(kept.forms_prototype.as_ref().unwrap().frozen, [0].into(), "{name}");
        }
        // Pull the rim corner 0.5 mm off the support. Rebinding Match in a later edit puts it back.
        let p = corner(&s);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x, p.y, p.z + 0.5]]})).unwrap();
        let pulled = corner(&s);
        for (name, args) in &edits {
            let mut free = s.scratch();
            free.execute(name, args).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!((corner(&free).dist(pulled) - 0.5).abs() < 1e-6, "{name}: {:?}", corner(&free));
        }
        s.execute("form.prototype.freeze", &json!({"vertices":[0]})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().inspect();
        for (name, args) in &edits {
            let error = s.execute(name, args).unwrap_err().to_string();
            assert_eq!(error, "this edit would move frozen points 0; unfreeze them first", "{name}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), source, "{name}");
        }
    }
    #[test]
    fn refined_unweld_previews_two_exact_skins_and_finishes_one_independent_split() {
        use crate::doc::{Document, FeatureKind};
        let source = refined_unweld_source();

        let mut s = Session::new(Document::new("Refined Unweld"));
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(source, 2, None).unwrap()));
        let first = s.execute("form.prototype.commit", &json!({"name":"Original","tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(!s.model.state().bodies[0].body.is_surface());
        let original = s.doc.to_json();
        s.execute("form.edit", &json!({"feature":first})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let edges = [[4, 5], [5, 6], [6, 7], [7, 4]];
        assert!(s.execute("form.prototype.unweld", &json!({"edges":edges,"separate":false})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        let preview = json!({"unweld":{"edges":edges,"name":"Second half"}});
        for apply in [false, true] {
            s.execute("form.prototype.tool.begin", &json!({})).unwrap();
            s.execute("form.prototype.tool.preview", &preview).unwrap();
            let edited = s.forms_prototype.as_ref().unwrap();
            assert_eq!(edited.cage, source.cage);
            assert!(edited.hierarchy.as_ref().unwrap().has_detached_material());
            assert_eq!(edited.parts.len(), 1);
            let other = edited.parts.values().next().unwrap();
            assert_eq!(other.definition.cage, source.cage);
            assert!(other.definition.hierarchy.as_ref().unwrap().has_detached_material());
            assert_eq!(s.doc.to_json(), original);
            let command = if apply { "form.prototype.tool.apply" } else { "form.prototype.tool.cancel" };
            s.execute(command, &json!({})).unwrap();
            if !apply {
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
                assert!(s.forms_prototype.as_ref().unwrap().parts.is_empty());
            }
        }
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        assert!(s.forms_prototype.as_ref().unwrap().parts.is_empty());
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let second = s.execute("form.prototype.commit", &json!({})).unwrap()["parts"][0].as_u64().unwrap();
        assert_ne!(first, second);
        let completed = s.doc.to_json();
        let reopened = Document::from_json(&completed).unwrap();
        let mut reopened = Session::new(reopened);
        reopened.refresh();
        let st = reopened.model.state();
        assert_eq!(st.bodies.len(), 2);
        assert!(st.bodies.iter().all(|body| body.body.is_surface() && crate::doc::kernel::validity(&body.body).ok()));
        for (id, count) in [(first, 8), (second, 20)] {
            let FeatureKind::Form { definition, tolerance, .. } = &reopened.doc.feature(id).unwrap().kind else { panic!("saved Form part") };
            assert_eq!(tolerance.as_str(), "0.05 mm");
            let half = definition.hierarchy.as_ref().unwrap();
            assert_eq!(half.details, source.hierarchy.as_ref().unwrap().details);
            assert_eq!(half.layout().unwrap().faces.iter().filter(|face| !face.is_empty()).count(), count);
            assert_eq!(st.bodies.iter().find(|body| body.feature == id).unwrap().body.face_count(), count);
        }
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), original);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), completed);
    }

    #[test]
    fn unweld_and_draft_weld_stage_objects_and_restore_complete_editor_history() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let edges = seam(&original.cage);
        let document = serde_json::to_value(s.doc.as_ref()).unwrap();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"unweld":{"edges":edges}})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().parts.len(), 1);
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(s.forms_prototype.as_ref().unwrap().parts.is_empty());
        s.execute("form.prototype.unweld", &json!({"edges":edges})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let part = *f.parts.keys().next().unwrap();
        let first = opening(&f.cage);
        let second = opening(&f.parts[&part].definition.cage);
        assert_eq!(f.inspect()["undo"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(s.forms_prototype.as_ref().unwrap().parts.is_empty());
        s.execute("form.prototype.redo", &json!({})).unwrap();
        s.execute("form.prototype.weld", &json!({"other":{"kind":"draft","part":part},"first_edge":first,"second_edge":second})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage, original.cage);
        assert!(f.parts.is_empty());
        assert_eq!(f.inspect()["undo"], 2);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().parts.len(), 1);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, original.cage);
        s.execute("form.prototype.close", &json!({})).unwrap();
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
    }
    /// The Form's points, sorted, to compare cages numbered differently.
    fn sorted_points(cage: &solidcraft_feature_forms::Cage) -> Vec<[f64; 3]> {
        let mut points: Vec<_> = cage.points.iter().map(|&p| <[f64; 3]>::from(p)).collect();
        points.sort_by(|a, b| a.partial_cmp(b).unwrap());
        points
    }
    /// A 10 mm box of one segment (8 points, 6 faces), cut around its first face and kept in one
    /// Form: the top face and the open box, 12 points, their two rims at the same places.
    fn cut_box() -> (Session, crate::doc::forms::Definition) {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.unweld", &json!({"edges":seam(&original.cage),"separate":false})).unwrap();
        let cut = &s.forms_prototype.as_ref().unwrap().cage;
        assert_eq!((cut.points.len(), cut.faces.len(), cut.boundary_loops().unwrap().len()), (12, 6, 2));
        (s, original)
    }
    #[test]
    fn weld_within_a_distance_joins_rim_points_in_one_undo_step_and_previews_its_count() {
        let (mut s, original) = cut_box();
        let cut = s.forms_prototype.as_ref().unwrap().definition();
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let weld = json!({"tool":"weld","within":0.01});
        // The preview tells what it joins; Cancel leaves the Form as it was.
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = s.execute("form.prototype.tool.preview", &json!({"topology":weld})).unwrap();
        assert_eq!(preview["weld"], json!({"points":8,"into":4}));
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), cut);
        let reply = s.execute("form.prototype.topology", &weld).unwrap();
        assert_eq!(reply["weld"], json!({"points":8,"into":4}));
        let f = s.forms_prototype.as_ref().unwrap();
        let welded = f.definition();
        assert_eq!((welded.cage.points.len(), welded.cage.faces.len()), (8, 6));
        assert!(welded.cage.boundary_loops().unwrap().is_empty());
        assert_eq!(sorted_points(&welded.cage), sorted_points(&original.cage));
        assert_eq!(f.inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), cut);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), welded);
    }
    #[test]
    fn weld_within_a_distance_refuses_without_changing_the_form() {
        let (mut s, _) = cut_box();
        // The top face lifted 1 mm off the open box.
        let cut = s.forms_prototype.as_ref().unwrap().cage.clone();
        let alone = |v: &usize| cut.faces.iter().filter(|g| g.contains(v)).count() == 1;
        let top = cut.faces.iter().find(|f| f.iter().all(alone)).unwrap().clone();
        let lifted: Vec<_> = top.iter().map(|&v| [cut.points[v].x, cut.points[v].y, cut.points[v].z + 1.0]).collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":top,"positions":lifted})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().inspect();
        let refused = |s: &mut Session, p: Value| {
            let error = s.execute("form.prototype.topology", &p).unwrap_err().to_string();
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), source, "{error}");
            error
        };
        // Nothing within 0.5 mm.
        let error = refused(&mut s, json!({"tool":"weld","within":0.5}));
        assert!(error.ends_with("no two points on open rims, other than points of one face, lie within 0.5 mm of each other"), "{error}");
        // Within 15 mm each top corner also reaches the open box's points beside its partner
        // (sqrt(10^2 + 1^2) = 10.05 mm) and across from it (sqrt(10^2 + 10^2 + 1^2) = 14.18 mm), so
        // corners of one face would join each other.
        let error = refused(&mut s, json!({"tool":"weld","within":15.0}));
        assert!(
            error.contains("welding within 15 mm would join points ") && error.ends_with(", which lie on one face; set a smaller distance"),
            "{error}"
        );
        // One pair alone would leave the two pieces touching at a single point.
        let partner = |v: usize| (0..cut.points.len()).find(|&w| w != v && cut.points[w] == cut.points[v]).unwrap();
        let error = refused(&mut s, json!({"tool":"weld","within":1.0,"vertices":[top[0], partner(top[0])]}));
        assert!(error.contains("welding the points within 1 mm would not leave a valid cage (unused or nonmanifold vertex)"), "{error}");
        let error = refused(&mut s, json!({"tool":"crease","within":1.0,"edges":[[top[0], top[1]]],"distance":2.0}));
        assert!(error.contains("`within` is the Weld distance; only the weld tool takes it"), "{error}");
        // All four pairs at 1 mm join midway.
        let reply = s.execute("form.prototype.topology", &json!({"tool":"weld","within":1.0})).unwrap();
        assert_eq!(reply["weld"], json!({"points":8,"into":4}));
        let welded = &s.forms_prototype.as_ref().unwrap().cage;
        assert!(top.iter().all(|&v| welded.points.contains(&(cut.points[v] + solidcraft_kernel::api::Vec3::Z * 0.5))));
        // A refined Form keeps its own Weld, Collapse.
        let mut refined = Session::default();
        refined.execute("form.prototype.create", &json!({"primitive":"plane","size":8,"spans":1,"levels":2})).unwrap();
        refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let error = refined.execute("form.prototype.topology", &json!({"tool":"weld","within":1.0})).unwrap_err().to_string();
        assert!(error.contains("Weld within a distance requires a base cage without local refinement"), "{error}");
    }
    #[test]
    fn weld_of_another_form_within_a_distance_consumes_it_in_one_undo_step() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.unweld", &json!({"edges":seam(&original.cage)})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let part = *f.parts.keys().next().unwrap();
        let (half, undo) = (f.definition(), f.inspect()["undo"].as_u64().unwrap());
        let other = json!({"kind":"draft","part":part});
        for p in [json!({"other":other}), json!({"other":other,"within":0.01,"first_edge":opening(&half.cage),"second_edge":[0, 1]})] {
            let error = s.execute("form.prototype.weld", &p).unwrap_err().to_string();
            assert!(error.contains("give first_edge and second_edge to join two openings, or within to join rim points by distance"), "{error}");
        }
        let reply = s.execute("form.prototype.weld", &json!({"other":other,"within":0.01})).unwrap();
        assert_eq!(reply["weld"], json!({"points":8,"into":4}));
        let f = s.forms_prototype.as_ref().unwrap();
        let joined = f.definition();
        assert_eq!((joined.cage.points.len(), joined.cage.faces.len(), f.parts.len()), (8, 6, 0));
        assert_eq!(sorted_points(&joined.cage), sorted_points(&original.cage));
        assert_eq!(f.inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.definition(), f.parts.len()), (half, 1));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), joined);
    }
    #[test]
    fn weld_of_another_form_within_a_distance_carries_frozen_points_to_their_new_numbers() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[20,10,1],"segments":[2,1,1],"levels":0})).unwrap();
        let plane = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((plane.cage.points.len(), plane.cage.faces.len()), (6, 2));
        // Face 1 detached within this Form: it gets its own copies of the two middle points, so
        // two points of this Form lie at the middle of its lower rim.
        s.execute("form.prototype.topology", &json!({"tool":"unweld","faces":[1]})).unwrap();
        let cut = s.forms_prototype.as_ref().unwrap().cage.clone();
        assert_eq!(cut.points.len(), 8);
        let (low, high) = cut.points.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)));
        let right = cut.points.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        // The upper right corner, far from the weld, frozen.
        let corner = (0..cut.points.len()).find(|&v| cut.points[v].x == right && cut.points[v].y == high).unwrap();
        s.execute("form.prototype.freeze", &json!({"vertices":[corner]})).unwrap();
        // The other Form: the plane moved down by its height, its upper rim on this Form's lower one.
        let mut other = plane.clone();
        other.cage.points.iter_mut().for_each(|p| p.y -= high - low);
        let f = s.forms_prototype.as_mut().unwrap();
        f.parts.insert(77, crate::forms_prototype::Part { name: "Other".into(), definition: std::sync::Arc::new(other), levels: None });
        let reply = s.execute("form.prototype.weld", &json!({"other":{"kind":"draft","part":77},"within":0.01})).unwrap();
        // Its three upper rim points join the four lower rim points of this Form: 7 into 3; the
        // middle one joins both middle points of this Form, so one point of this Form drops out.
        assert_eq!(reply["weld"], json!({"points":7,"into":3}));
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points.len(), 10);
        // The frozen corner did not move; it keeps its place under its new number, one lower when
        // the dropped middle copy came before it.
        let moved = (0..f.cage.points.len()).find(|&v| f.cage.points[v] == cut.points[corner]).unwrap();
        assert_eq!(f.frozen, std::collections::BTreeSet::from([moved]));
    }
    #[test]
    fn weld_of_another_form_within_a_distance_refuses_to_change_a_matched_opening() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = s.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
        let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":edge,"order":0,"tolerance":0.01})).unwrap();
        // The matched plate of 2 x 2 quads made an L of three by taking out the quad at its
        // (2, 3) corner: the L's rim has eight points as the plate's had, and the match holds
        // it by an edge on the side away from the notch.
        let f = s.forms_prototype.as_mut().unwrap();
        let plate = f.cage.clone();
        let corner = plate.points.iter().position(|p| (p.x - 2.0).abs() < 1e-9 && (p.y - 3.0).abs() < 1e-9).unwrap();
        let notch = plate.faces.iter().position(|face| face.contains(&corner)).unwrap();
        f.cage = plate.delete_faces(&[notch]).unwrap();
        let ring = f.cage.boundary_loops().unwrap().remove(0);
        assert_eq!((f.cage.points.len(), ring.len()), (8, 8));
        let away = |v: usize| f.cage.points[v].x < -1.0;
        let held = (0..8).map(|n| [ring[n], ring[(n + 1) % 8]]).find(|&[a, b]| away(a) && away(b)).unwrap();
        f.matching.as_mut().unwrap().config.edge = held;
        // The other Form is the quad that fills the notch: three of its corners join the L's,
        // which keep their numbers, and the rim again has eight points, one of them new.
        let filler = solidcraft_feature_forms::Cage {
            points: plate.faces[notch].iter().map(|&v| plate.points[v]).collect(),
            faces: vec![vec![0, 1, 2, 3]],
            ..Default::default()
        };
        let other = crate::doc::forms::Definition { cage: filler, matching: None, ..f.definition() };
        f.parts.insert(78, crate::forms_prototype::Part { name: "Filler".into(), definition: std::sync::Arc::new(other), levels: None });
        let before = f.cage.clone();
        let error = s.execute("form.prototype.weld", &json!({"other":{"kind":"draft","part":78},"within":0.01})).unwrap_err().to_string();
        assert!(error.contains("changing a matched opening's topology requires matching the new opening again"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.points, before.points);
    }
    /// A 40 mm box of 2 x 2 x 2 segments, mirrored about YZ: 26 points and 24 faces. The ring of 8
    /// edges at z = 0 crosses the mirror plane, so each part beside it is mirrored about YZ itself,
    /// with 12 faces and 9 + 8 = 17 points. The ring at x = 0 lies in the mirror plane: neither part
    /// beside it is mirrored. Another Form continues the mirror when its points and its faces do.
    /// Where the result is not mirrored, Weld and Unweld still go through, turn symmetry off and
    /// reply so; they once turned it off without a word.
    #[test]
    fn weld_and_unweld_keep_symmetry_or_turn_it_off_and_say_so() {
        use solidcraft_kernel::api::Vec3;
        let ring = |s: &Session, axis: usize| -> Vec<[usize; 2]> {
            let cage = &s.forms_prototype.as_ref().unwrap().cage;
            cage.edges().unwrap().into_iter().filter(|e| e.iter().all(|&v| <[f64; 3]>::from(cage.points[v])[axis] == 0.0)).collect()
        };
        let mirrored = |definition: &crate::doc::forms::Definition| {
            let symmetry = definition.symmetry.as_ref().expect("symmetry stays on");
            assert_eq!(symmetry.own_plane(), Some(0));
            symmetry.validate_reflection(&definition.cage).unwrap();
            for (i, &j) in symmetry.partners.iter().enumerate() {
                let p = definition.cage.points[i];
                assert!(definition.cage.points[j].dist(Vec3::new(-p.x, p.y, p.z)) < 1e-9);
            }
        };
        let sorted = |cage: &solidcraft_feature_forms::Cage| {
            let mut points: Vec<_> = cage.points.iter().map(|&p| <[f64; 3]>::from(p)).collect();
            points.sort_by(|a, b| a.partial_cmp(b).unwrap());
            points
        };
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((source.cage.points.len(), source.cage.faces.len()), (26, 24));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let (across, along) = (ring(&s, 2), ring(&s, 0));
        assert_eq!((across.len(), along.len()), (8, 8));
        // `call` goes through in a copy of `s` with symmetry off in every Form it leaves, which have
        // `points` points and `faces` faces. The reply says so, and one Undo brings back what was there.
        let turned_off = |s: &Session, id: &str, call: Value, points: &[usize], faces: usize| {
            let mut s = s.scratch();
            let f = s.forms_prototype.as_ref().unwrap();
            let (before, parts, undo) = (f.definition(), f.parts.clone(), f.inspect()["undo"].as_u64().unwrap());
            assert!(before.symmetry.is_some());
            let reply = s.execute(id, &call).unwrap();
            assert_eq!((&reply["symmetry_off"], &reply["symmetry"], reply["undo"].as_u64()), (&json!(true), &Value::Null, Some(undo + 1)), "{call}");
            let f = s.forms_prototype.as_ref().unwrap();
            let left: Vec<_> = std::iter::once(f.definition()).chain(f.parts.values().map(|part| part.definition.as_ref().clone())).collect();
            assert_eq!(left.iter().map(|d| d.cage.points.len()).collect::<Vec<_>>(), points, "{call}");
            assert!(left.iter().all(|d| d.symmetry.is_none() && d.cage.faces.len() == faces), "{call}");
            let undone = s.execute("form.prototype.undo", &json!({})).unwrap();
            assert!(undone["symmetry_off"].is_null());
            let f = s.forms_prototype.as_ref().unwrap();
            assert_eq!((f.definition(), &f.parts), (before, &parts), "{call}");
        };
        // Along the mirror plane, and both parts kept in one Form with their seam points in the same
        // places: 17 + 17 points and 12 + 12 faces.
        turned_off(&s, "form.prototype.unweld", json!({"edges":along}), &[17, 17], 12);
        turned_off(&s, "form.prototype.unweld", json!({"edges":across,"separate":false}), &[34], 24);
        // The corner at y = 20 drawn onto the one at y = -20, in the upper or the lower part: that
        // part's points are no longer told apart by position. Symmetry goes off in both parts.
        for z in [20.0, -20.0] {
            let mut s = s.scratch();
            let corner = source.cage.points.iter().position(|&p| p == Vec3::new(20.0, 20.0, z)).unwrap();
            s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[20.0, -20.0, z]]})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let parts = f.cage.split_seam(&across).unwrap();
            let found = parts.map(|part| f.symmetry.as_ref().unwrap().rederive(&part).is_ok());
            assert_ne!(found[0], found[1]);
            turned_off(&s, "form.prototype.unweld", json!({"edges":across}), &[17, 17], 12);
        }
        // With symmetry off before, there is nothing to say.
        let mut plain = s.scratch();
        plain.execute("form.prototype.symmetry", &json!({"axis":null})).unwrap();
        assert!(plain.execute("form.prototype.unweld", &json!({"edges":along})).unwrap()["symmetry_off"].is_null());
        // The tool's preview says it as the command does, and the applied tool is one Undo step.
        let mut tool = s.scratch();
        tool.execute("form.prototype.tool.begin", &json!({})).unwrap();
        for (edges, off) in [(&along, json!(true)), (&across, Value::Null), (&along, json!(true))] {
            assert_eq!(tool.execute("form.prototype.tool.preview", &json!({"unweld":{"edges":edges}})).unwrap()["symmetry_off"], off);
        }
        assert_eq!(tool.execute("form.prototype.tool.apply", &json!({})).unwrap()["symmetry_off"], true);
        let f = tool.forms_prototype.as_ref().unwrap();
        assert!(f.symmetry.is_none() && !f.symmetry_off, "said once");
        tool.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(tool.forms_prototype.as_ref().unwrap().definition(), source);
        // The same box repeated four times around Z: the ring at z = 0 turns onto itself, the one at
        // x = 0 onto the one at y = 0.
        let mut round = plain.scratch();
        round.execute("form.prototype.undo", &json!({})).unwrap();
        round.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":4})).unwrap();
        turned_off(&round, "form.prototype.unweld", json!({"edges":along}), &[17, 17], 12);
        assert!(round.execute("form.prototype.unweld", &json!({"edges":across})).unwrap()["symmetry_off"].is_null());
        let f = round.forms_prototype.as_ref().unwrap();
        let turns = |symmetry: &Option<solidcraft_feature_forms::symmetry::Symmetry>| symmetry.as_ref().unwrap().circular.unwrap().sectors;
        assert_eq!((turns(&f.symmetry), turns(&f.parts.values().next().unwrap().definition.symmetry)), (4, 4));

        let reply = s.execute("form.prototype.unweld", &json!({"edges":across})).unwrap();
        assert!(reply["symmetry_off"].is_null());
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.inspect()["undo"], undo + 1);
        let part = *f.parts.keys().next().unwrap();
        let (half, other) = (f.definition(), f.parts[&part].definition.as_ref().clone());
        for definition in [&half, &other] {
            assert_eq!((definition.cage.points.len(), definition.cage.faces.len()), (17, 12));
            mirrored(definition);
        }
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), half);
        // Both halves are saved mirrored and open again mirrored.
        let mut finished = s.scratch();
        let reply = finished.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        let saved = solidcraft_io::write_design(finished.doc.as_ref()).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
        let [own, donor] = [&reply["feature"], &reply["parts"][0]].map(|id| id.as_u64().unwrap());
        for (feature, expected) in [(own, &half), (donor, &other)] {
            reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
            assert_eq!(&reopened.forms_prototype.as_ref().unwrap().definition(), expected);
            reopened.execute("form.prototype.close", &json!({})).unwrap();
        }
        // The other half with a corner pulled 3 mm along X no longer continues the mirror. Welded, it
        // is the box of 26 points and 24 faces.
        let (first, second) = (opening(&half.cage), opening(&other.cage));
        // From a saved Form: one Undo also gives that Form back.
        reopened.execute("form.edit", &json!({"feature":donor})).unwrap();
        reopened.execute("form.prototype.symmetry", &json!({"axis":null})).unwrap();
        let corner = other.cage.points.iter().position(|p| p.x == 20.0 && p.z.abs() == 20.0).unwrap();
        let p = other.cage.points[corner];
        reopened.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[p.x + 3.0, p.y, p.z]]})).unwrap();
        reopened.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap();
        reopened.execute("form.edit", &json!({"feature":own})).unwrap();
        let weld = json!({"other":{"kind":"feature","feature":donor},"first_edge":first,"second_edge":second});
        let reply = reopened.execute("form.prototype.weld", &weld).unwrap();
        assert_eq!((&reply["symmetry_off"], &reply["consumed_features"]), (&json!(true), &json!([donor])));
        let undone = reopened.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(undone["consumed_features"], json!([]));
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), half);
        let weld = json!({"other":{"kind":"draft","part":part},"first_edge":first,"second_edge":second});
        let weld_turns_off = |s: &Session, other: &crate::doc::forms::Definition| {
            let mut s = s.scratch();
            s.forms_prototype.as_mut().unwrap().parts.get_mut(&part).unwrap().definition = std::sync::Arc::new(other.clone());
            turned_off(&s, "form.prototype.weld", weld.clone(), &[26], 24);
        };
        let mut pulled = other.clone();
        let corner = pulled.cage.points.iter().position(|p| p.x != 0.0 && p.z.abs() == 20.0).unwrap();
        pulled.cage.points[corner].x += 3.0;
        pulled.symmetry = None;
        weld_turns_off(&s, &pulled);
        // The other half with its two cap faces at y > 0 laid out anew. They are a field of six
        // points across the mirror plane, cut along the plane. Cut from a corner beside the plane to
        // the far corner on the other side instead, it is two faces of four points still, and that
        // diagonal is not its own mirror image. Every point keeps its partner; the faces do not match.
        let mut split = other.clone();
        split.symmetry = None;
        let at = |v: usize, x: f64, y: f64| other.cage.points[v].z.abs() == 20.0 && other.cage.points[v].x == x && other.cage.points[v].y == y;
        let cap = |x: f64| other.cage.faces.iter().position(|face| [[0.0, 0.0], [x, 20.0]].iter().all(|&[x, y]| face.iter().any(|&v| at(v, x, y))));
        let (right, left) = (cap(20.0).unwrap(), cap(-20.0).unwrap());
        // Each face from the end of the edge the two share: [near, r1, r2, far] and [far, l1, l2, near].
        let from_shared = |face: usize, beside: usize| -> [usize; 4] {
            let (quad, shared) = (&other.cage.faces[face], &other.cage.faces[beside]);
            let first = (0..4).find(|&i| shared.contains(&quad[i]) && !shared.contains(&quad[(i + 1) % 4])).unwrap();
            std::array::from_fn(|i| quad[(first + i) % 4])
        };
        let ([near, r1, r2, far], [far_again, l1, l2, near_again]) = (from_shared(right, left), from_shared(left, right));
        assert_eq!((near, far), (near_again, far_again));
        split.cage.faces[right] = vec![r1, r2, far, l1];
        split.cage.faces[left] = vec![l1, l2, near, r1];
        split.cage.validate().unwrap();
        assert_eq!((split.cage.points.len(), split.cage.faces.len()), (17, 12));
        assert_eq!(half.symmetry.as_ref().unwrap().rederive(&split.cage).unwrap().partners, other.symmetry.as_ref().unwrap().partners);
        weld_turns_off(&s, &split);
        // Welded back, the box is whole and mirrored again.
        let reply = s.execute("form.prototype.weld", &weld).unwrap();
        assert!(reply["symmetry_off"].is_null());
        let f = s.forms_prototype.as_ref().unwrap();
        let joined = f.definition();
        assert_eq!((joined.cage.points.len(), joined.cage.faces.len(), f.parts.len()), (26, 24, 0));
        assert_eq!(sorted(&joined.cage), sorted(&source.cage));
        mirrored(&joined);
        assert_eq!(f.inspect()["undo"], undo + 2);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), half);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), joined);
        // A drag on the welded box still carries the partner.
        let corner = joined.cage.points.iter().position(|&p| p == Vec3::new(20.0, 20.0, 20.0)).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[25.0, 21.0, 22.0]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[f.symmetry.as_ref().unwrap().partners[corner]], Vec3::new(-25.0, 21.0, 22.0));
    }
    fn refined_weld_fixture(offset: f64) -> (Session, [u64; 2]) {
        use crate::doc::forms::{Definition, Placement};
        use solidcraft_feature_forms::{Cage, hierarchy::Hierarchy, primitives::Parameters};
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::new(crate::doc::Document::new("Refined Weld"));
        let ids = [true, false].map(|lower| {
            let mut points = Vec::new();
            for z in [-5.0, 0.0] {
                for (x, y) in [(-4.0, -4.0), (4.0, -4.0), (4.0, 4.0), (-4.0, 4.0)] {
                    points.push(Vec3::new(x, y, z));
                }
            }
            let mut faces = (0..4)
                .map(|a| {
                    let b = (a + 1) % 4;
                    vec![a, b, b + 4, a + 4]
                })
                .collect::<Vec<_>>();
            faces.push(if lower { vec![3, 2, 1, 0] } else { vec![4, 5, 6, 7] });
            let depth = if lower { 2 } else { 4 };
            let mut hierarchy = Hierarchy::new(Cage { points, faces, ..Default::default() }).unwrap().subdivide(&[4], [depth, depth]).unwrap();
            let cage = hierarchy.evaluate().unwrap();
            let center = hierarchy
                .controls
                .iter()
                .find(|&(&id, &level)| {
                    let p = cage.points[id];
                    level == 1 && p.x == 0.0 && p.y == 0.0
                })
                .map(|(&id, _)| id)
                .unwrap();
            hierarchy.add_deltas(&[center], &[Vec3::Z * 0.25]).unwrap();
            assert_ne!(hierarchy.evaluate().unwrap(), cage);
            let definition = Definition {
                placement: Placement { origin: if lower { Vec3::ZERO } else { Vec3::Z * (5.0 + offset) }, ..Default::default() },
                cage: hierarchy.evaluate().unwrap(),
                hierarchy: Some(hierarchy),
                parameters: Parameters { kind: "box".into(), dimensions: [8.0, 8.0, 5.0], ..Default::default() },
                symmetry: None,
                imported: None,
                pipe: None,
                profile: None,
                matching: None,
                frozen: Default::default(),
                result: None,
            };
            s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 2, None).unwrap()));
            s.execute("form.prototype.commit", &json!({"name": if lower {"Lower"} else {"Upper"}, "tolerance": 0.05})).unwrap()["feature"]
                .as_u64()
                .unwrap()
        });
        assert_eq!(s.model.state().bodies.len(), 2);
        (s, ids)
    }

    #[test]
    fn refined_weld_retains_both_finished_sources_through_save_edit_remove_and_undo() {
        use crate::doc::{FeatureKind, naming::named_face_point};
        let (mut s, [a, b]) = refined_weld_fixture(0.0);
        let before = s.doc.to_json();
        let lower = s.model.state().bodies.iter().find(|body| body.feature == a).unwrap().name.clone();
        let names = [a, b].map(|id| format!("F{id}:FormPatch1"));
        for name in &names {
            assert!(named_face_point(&s.model.state(), None, name).is_ok(), "{name}");
        }
        let args = json!({"features":[a,b],"name":"Seam"});
        let feature = s.execute("form.refined_weld", &args).unwrap()["feature"].as_u64().unwrap();
        let seam = s.doc.feature(feature).unwrap();
        let FeatureKind::Stitch { form_seam: Some(record), .. } = &seam.kind else { panic!("saved seam") };
        assert_eq!(record.sources(), [crate::doc::FeatureId(a), crate::doc::FeatureId(b)]);
        assert!(seam.kind.names_feature(a, "Lower") && seam.kind.names_feature(b, "Upper"));
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(!s.model.state().body(&lower).unwrap().body.is_surface());
        for name in &names {
            assert!(named_face_point(&s.model.state(), Some(&lower), name).is_ok(), "{name}");
        }
        let welded = s.doc.to_json();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), welded);

        let mut reopened = Session::new(crate::doc::Document::from_json(&welded).unwrap());
        reopened.refresh();
        assert_eq!(reopened.model.state().bodies.len(), 1);
        for name in &names {
            assert!(named_face_point(&reopened.model.state(), Some(&lower), name).is_ok(), "{name}");
        }
        reopened.execute("form.edit", &json!({"feature":a})).unwrap();
        let form = reopened.forms_prototype.as_ref().unwrap();
        let hierarchy = form.hierarchy.as_ref().unwrap();
        let id = hierarchy.details[1][0].vertex;
        let point = form.cage.points[id];
        reopened.execute("form.prototype.set_vertices", &json!({"vertices":[id],"positions":[[point.x,point.y,point.z+0.01]]})).unwrap();
        reopened.execute("form.prototype.commit", &json!({})).unwrap();
        assert!(reopened.forms_prototype.is_none());
        assert_eq!(reopened.model.state().bodies.len(), 1);
        let edited = reopened.doc.to_json();
        assert_ne!(edited, welded);
        reopened.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(reopened.doc.to_json(), welded);
        reopened.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(reopened.doc.to_json(), edited);

        reopened.execute("form.refined_weld.remove", &json!({"feature":feature})).unwrap();
        assert!(reopened.doc.feature(feature).is_none());
        assert!(reopened.doc.feature(a).is_some() && reopened.doc.feature(b).is_some());
        assert_eq!(reopened.model.state().bodies.len(), 2);
        reopened.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(reopened.doc.to_json(), edited);
        reopened.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(reopened.model.state().bodies.len(), 2);
        let next = reopened.execute("form.refined_weld", &args).unwrap()["feature"].as_u64().unwrap();
        assert_ne!(next, feature, "retired seam identity cannot name a later seam");
    }

    #[test]
    fn refined_weld_refuses_disconnected_changed_or_consumed_inputs_atomically() {
        use solidcraft_kernel::api::Vec3;
        let (mut disconnected, ids) = refined_weld_fixture(0.01);
        let args = json!({"features":ids,"edges":[[4,5],[0,1]]});
        let before = disconnected.doc.to_json();
        let auto_error = disconnected.execute("form.refined_weld", &json!({"features":ids})).unwrap_err().to_string();
        assert!(auto_error.contains("rims are not aligned"), "{auto_error}");
        let error = disconnected.execute("form.refined_weld", &args).unwrap_err().to_string();
        assert!(error.contains("do not coincide"), "{error}");
        assert_eq!(disconnected.doc.to_json(), before);
        assert_eq!(disconnected.model.state().bodies.len(), 2);

        let (mut s, [a, b]) = refined_weld_fixture(0.0);
        let args = json!({"features":[a,b],"edges":[[4,5],[0,1]]});
        let donor = s.model.state().bodies.iter().find(|body| body.feature == b).unwrap().name.clone();
        s.execute("solid.move", &json!({"bodies":[donor],"translate":[0,0,0.01]})).unwrap();
        let moved = s.doc.to_json();
        let error = s.execute("form.refined_weld", &args).unwrap_err().to_string();
        assert!(error.contains("source body changed"), "{error}");
        assert_eq!(s.doc.to_json(), moved);
        s.execute("edit.undo", &json!({})).unwrap();
        let joined = s.execute("form.refined_weld", &args).unwrap()["feature"].as_u64().unwrap();
        for rolled_back in [false, true] {
            if rolled_back {
                let before_seam = s.doc.feature_index(joined).unwrap();
                s.execute("timeline.rollback", &json!({"position":before_seam})).unwrap();
                assert_eq!(s.model.state().bodies.len(), 2);
            }
            let before = s.doc.to_json();
            s.execute("form.edit", &json!({"feature":b})).unwrap();
            let placement = crate::doc::rigid(Vec3::Z * 0.01, Vec3::ZERO, Vec3::Z, 0.0);
            s.execute("form.prototype.transform", &json!({"matrix":placement})).unwrap();
            let attempted = s.forms_prototype.as_ref().unwrap().definition();
            let error = s.execute("form.prototype.commit", &json!({})).unwrap_err().to_string();
            assert!(error.contains("would break") && error.contains("do not coincide"), "{error}");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), attempted);
            s.execute("form.prototype.close", &json!({})).unwrap();
        }
        s.execute("timeline.rollback", &json!({"position":"end"})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);

        let result = s.model.state().bodies.first().unwrap().name.clone();
        s.execute("solid.move", &json!({"bodies":[result],"translate":[1,0,0]})).unwrap();
        let consumed = s.doc.to_json();
        let error = s.execute("form.refined_weld.remove", &json!({"feature":joined})).unwrap_err().to_string();
        assert!(error.contains("dependency"), "{error}");
        assert_eq!(s.doc.to_json(), consumed);
    }

    #[test]
    fn form_extrude_and_pipe_refuse_to_replace_the_source_of_a_refined_weld_before_they_edit() {
        let (mut s, [a, b]) = refined_weld_fixture(0.0);
        // A profile before both Forms on the timeline, where the edited Form may follow it.
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Profile"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("timeline.reorder", &json!({"feature":sketch,"position":0})).unwrap();
        s.execute("form.refined_weld", &json!({"features":[a,b]})).unwrap();
        let welded = s.doc.to_json();
        s.execute("form.edit", &json!({"feature":a})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        for (command, request) in [("form.extrude", json!({"sketch":sketch})), ("form.extrude", json!({})), ("form.pipe", json!({"sketch":sketch}))] {
            let error = s.execute(command, &request).unwrap_err().to_string();
            assert!(error.contains("remove the refined Weld before replacing its Form source"), "{command} {request}: {error}");
            let form = s.forms_prototype.as_ref().unwrap();
            assert_eq!((form.definition(), form.editing_feature, form.inspect()["undo"].as_u64()), (source.clone(), Some(a), Some(0)));
        }
        assert_eq!(s.doc.to_json(), welded);
        // The source still finishes as it was opened.
        s.execute("form.prototype.commit", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), welded);
    }

    #[test]
    fn form_revolve_refuses_to_replace_the_source_of_a_refined_weld_before_it_edits() {
        let (mut s, [a, b]) = refined_weld_fixture(0.0);
        // A profile before both Forms on the timeline, where the edited Form may follow it:
        // a rectangle beside the world Y axis.
        let sketch = s.execute("sketch.create", &json!({"plane":"XY","name":"Profile"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0":[10,0],"p1":[40,30]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("timeline.reorder", &json!({"feature":sketch,"position":0})).unwrap();
        s.execute("form.refined_weld", &json!({"features":[a,b]})).unwrap();
        let welded = s.doc.to_json();
        s.execute("form.edit", &json!({"feature":a})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        for request in [json!({"sketch":sketch,"axis":"Y"}), json!({})] {
            let error = s.execute("form.revolve", &request).unwrap_err().to_string();
            assert!(error.contains("remove the refined Weld before replacing its Form source"), "{request}: {error}");
            let form = s.forms_prototype.as_ref().unwrap();
            assert_eq!((form.definition(), form.editing_feature, form.inspect()["undo"].as_u64()), (source.clone(), Some(a), Some(0)));
        }
        assert_eq!(s.doc.to_json(), welded);
    }

    #[test]
    fn saved_object_weld_cancel_preserves_incoming_links_and_finish_is_one_document_action() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let edges = seam(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.unweld", &json!({"edges":edges,"name":"Second half"})).unwrap();
        let finished = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let first = finished["feature"].as_u64().unwrap();
        let second = finished["parts"][0].as_u64().unwrap();
        assert_eq!(s.doc.features.len(), 2);
        assert_eq!(s.model.state().bodies.len(), 2);
        assert!(s.model.state().bodies.iter().all(|b| b.body.is_surface()));
        let child_body = s.model.result(second).unwrap().state.bodies.iter().find(|b| b.feature == second).unwrap().name.clone();
        s.execute("solid.move", &json!({"bodies":[child_body],"translate":[1,0,0]})).unwrap();
        let first_body = s.model.result(first).unwrap().state.bodies.iter().find(|b| b.feature == first).unwrap().name.clone();
        s.execute("solid.scale", &json!({"bodies":[child_body],"factor":1.25})).unwrap();
        s.execute("solid.move", &json!({"bodies":[first_body,child_body],"translate":[0,1,0]})).unwrap();
        let children: Vec<_> = s.doc.features.iter().skip(2).map(|f| f.id).collect();
        assert_eq!(children.len(), 3);
        let document = serde_json::to_value(s.doc.as_ref()).unwrap();
        s.execute("form.edit", &json!({"feature":first})).unwrap();
        let edge_a = opening(&s.forms_prototype.as_ref().unwrap().cage);
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(second).unwrap().kind else { panic!("expected Form") };
        let edge_b = opening(&definition.cage);
        let params = json!({"other":{"kind":"feature","feature":second},"first_edge":edge_a,"second_edge":edge_b});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"weld":params})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().consumes(second));
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert!(!s.forms_prototype.as_ref().unwrap().consumes(second));
        s.execute("form.prototype.weld", &params).unwrap();
        s.execute("form.prototype.close", &json!({})).unwrap();
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        assert_eq!(s.doc.features.len(), 5);
        s.execute("form.edit", &json!({"feature":first})).unwrap();
        s.execute("form.prototype.weld", &params).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(!s.forms_prototype.as_ref().unwrap().consumes(second));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert_eq!(s.doc.features.len(), 4);
        assert!(s.doc.feature(first).is_some() && s.doc.feature(second).is_none());
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(!s.model.state().bodies[0].body.is_surface());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.features.len(), 5);
        assert!(s.doc.feature(second).is_some());
        assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.features.len(), 4);
        for &child in &children {
            assert_eq!(s.doc.feature(child).unwrap().kind.input_bodies(), vec![first_body.clone()]);
            assert!(s.model.result(child).unwrap().error.is_none());
        }
        let encoded = serde_json::to_vec(s.doc.as_ref()).unwrap();
        let restored: crate::doc::Document = serde_json::from_slice(&encoded).unwrap();
        let mut reopened = Session { doc: std::sync::Arc::new(restored), ..Default::default() };
        reopened.refresh();
        for &child in &children {
            assert_eq!(reopened.doc.feature(child).unwrap().kind.input_bodies(), vec![first_body.clone()]);
            assert!(reopened.model.result(child).unwrap().error.is_none());
        }
        assert_eq!(reopened.model.state().bodies.len(), 1);
        assert!(reopened.model.state().bodies[0].body.validity().is_empty());
    }

    /// #40506: welding an open Form Box to a same-winding Form Face beneath it pairs the four
    /// corners cleanly (volume ~11267.84 mm³ for 40×40×20 moved +13 mm, instead of ~5633.92 mm³
    /// with seam corners collapsed on x = 0), in either selection order.
    #[test]
    fn weld_same_winding_face_and_open_box_finishes_with_full_volume() {
        for (dim_x, dim_y, lift, box_first) in
            [(40.0_f64, 40.0_f64, 13.0_f64, true), (40.0_f64, 40.0_f64, 13.0_f64, false), (60.0_f64, 40.0_f64, 14.0_f64, true)]
        {
            // Reference closed box Form with identical corner coordinates:
            // bottom at z = (lift - 10) / 2, top at z = lift + 10.
            let seam_z = (lift - 10.0) * 0.5;
            let top_z = lift + 10.0;
            let mut ref_s = Session::default();
            ref_s
                .execute("form.prototype.create", &json!({"primitive":"box","dimensions":[dim_x,dim_y,top_z - seam_z],"segments":[1,1,1],"levels":1}))
                .unwrap();
            ref_s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
            let want_vol = solidcraft_kernel::measure(&ref_s.model.state().bodies[0].body).unwrap().volume;

            let mut s = Session::default();
            // 1. Create Form Face on XY plane and finish.
            s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[dim_x,dim_y,20.0],"segments":[1,1,1],"levels":1})).unwrap();
            let face_feat = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();

            // 2. Create Form Box, delete bottom face, move all points up by `lift`.
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[dim_x,dim_y,20.0],"segments":[1,1,1],"levels":1})).unwrap();
            let bottom = {
                let cage = &s.forms_prototype.as_ref().unwrap().cage;
                cage.faces.iter().position(|f| f.iter().all(|&v| cage.points[v].z < 0.0)).unwrap()
            };
            s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[bottom]})).unwrap();
            let (ids, positions): (Vec<usize>, Vec<[f64; 3]>) =
                s.forms_prototype.as_ref().unwrap().cage.points.iter().enumerate().map(|(i, p)| (i, [p.x, p.y, p.z + lift])).unzip();
            s.execute("form.prototype.set_vertices", &json!({"vertices": ids, "positions": positions})).unwrap();

            if box_first {
                let edge_a = opening(&s.forms_prototype.as_ref().unwrap().cage);
                let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(face_feat).unwrap().kind else { panic!("expected Form face") };
                let edge_b = opening(&definition.cage);
                s.execute("form.prototype.weld", &json!({"other":{"kind":"feature","feature":face_feat},"first_edge":edge_a,"second_edge":edge_b}))
                    .unwrap();
            } else {
                let box_feat = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
                s.execute("form.edit", &json!({"feature": face_feat})).unwrap();
                let edge_a = opening(&s.forms_prototype.as_ref().unwrap().cage);
                let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(box_feat).unwrap().kind else { panic!("expected Form box") };
                let edge_b = opening(&definition.cage);
                s.execute("form.prototype.weld", &json!({"other":{"kind":"feature","feature":box_feat},"first_edge":edge_a,"second_edge":edge_b}))
                    .unwrap();
            }
            s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
            assert_eq!(s.model.state().bodies.len(), 1);
            let body = &s.model.state().bodies[0].body;
            assert!(!body.is_surface(), "case ({dim_x}, {dim_y}, {lift}, {box_first}) must be a closed solid");
            assert!(body.validity().is_empty(), "case ({dim_x}, {dim_y}, {lift}, {box_first}): {:?}", body.validity());
            let got_vol = solidcraft_kernel::measure(body).unwrap().volume;
            assert!(
                (got_vol - want_vol).abs() < 1e-3 * want_vol,
                "case ({dim_x}, {dim_y}, {lift}, {box_first}): got {got_vol:.2}, want {want_vol:.2}"
            );
        }
    }
    /// Two open boxes with 80 degrees between them weld to a full solid, neither turned inside out.
    /// 41402.495 mm³ is the volume released versions give this elbow (the review of #40591).
    #[test]
    fn weld_of_two_open_boxes_at_a_sharp_angle_keeps_its_volume() {
        let (sin, cos) = cad_geom::det::sin_cos(40.0_f64.to_radians());
        let mut s = Session::default();
        let mut open_box = |side: f64| {
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,30,60],"segments":[1,1,1],"levels":1})).unwrap();
            let end = {
                let cage = &s.forms_prototype.as_ref().unwrap().cage;
                cage.faces.iter().position(|f| f.iter().all(|&v| cage.points[v].z < 0.0)).unwrap()
            };
            s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[end]})).unwrap();
            // The open end's middle at (side, 0, 0), the box running away along (side sin, 0, cos).
            let (ids, positions): (Vec<usize>, Vec<[f64; 3]>) = s
                .forms_prototype
                .as_ref()
                .unwrap()
                .cage
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| (i, [side + cos * p.x + side * sin * (p.z + 30.0), p.y, cos * (p.z + 30.0) - side * sin * p.x]))
                .unzip();
            s.execute("form.prototype.set_vertices", &json!({"vertices": ids, "positions": positions})).unwrap();
            let edge = opening(&s.forms_prototype.as_ref().unwrap().cage);
            (edge, (side < 0.0).then(|| s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].clone()))
        };
        let (second_edge, feature) = open_box(-1.0);
        let (first_edge, _) = open_box(1.0);
        s.execute("form.prototype.weld", &json!({"other":{"kind":"feature","feature":feature},"first_edge":first_edge,"second_edge":second_edge}))
            .unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert_eq!(s.model.state().bodies.len(), 1);
        let body = &s.model.state().bodies[0].body;
        assert!(!body.is_surface() && body.validity().is_empty(), "{:?}", body.validity());
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - 41402.495).abs() < 0.01, "{volume}");
    }

    /// #39109: a pattern keeps the places it had through a pattern deleted since. The deleted one's
    /// id was the smallest free one, which Weld took for its check of the references to the Form it
    /// uses up, so it refused over a pattern that has nothing to do with that Form.
    #[test]
    fn weld_leaves_the_places_a_pattern_had_through_a_deleted_one() {
        let mut s = Session::default();
        for (command, params) in [
            ("solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, 0], "name": "Plate"})),
            ("solid.cylinder", json!({"base": [15, 15, 6], "radius": 5, "height": 4, "operation": "cut", "name": "Pocket"})),
            ("solid.pattern.rectangular", json!({"features": ["Pocket"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40, "name": "Row"})),
            ("solid.pattern.rectangular", json!({"features": ["Pocket", "Row"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "name": "Rows"})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let [row, rows] = ["Row", "Rows"].map(|name| s.doc.features.iter().find(|f| f.name == name).unwrap().id);
        s.execute("timeline.edit", &json!({"feature": "Rows", "set": {"features": ["Pocket"]}})).unwrap();
        s.execute("timeline.delete", &json!({"feature": "Row"})).unwrap();
        assert_eq!((1..).find(|id| s.doc.feature(*id).is_none()), Some(row));
        let places = s.doc.feature(rows).unwrap().copy_places.clone();
        assert!(places.iter().flatten().any(|level| level.0.0 == row), "{places:?}");

        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let edges = seam(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.unweld", &json!({"edges":edges})).unwrap();
        let finished = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let first = finished["feature"].as_u64().unwrap();
        let second = finished["parts"][0].as_u64().unwrap();
        s.execute("form.edit", &json!({"feature":first})).unwrap();
        let a = opening(&s.forms_prototype.as_ref().unwrap().cage);
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(second).unwrap().kind else { panic!("expected donor Form") };
        let b = opening(&definition.cage);
        s.execute("form.prototype.weld", &json!({"other":{"kind":"feature","feature":second},"first_edge":a,"second_edge":b})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        assert!(s.doc.feature(first).is_some() && s.doc.feature(second).is_none());
        assert_eq!(s.doc.feature(rows).unwrap().copy_places, places);
        assert!(s.model.result(rows).unwrap().error.is_none());
    }
    #[test]
    fn weld_refuses_to_merge_distinct_body_pattern_inputs() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let edges = seam(&s.forms_prototype.as_ref().unwrap().cage);
        s.execute("form.prototype.unweld", &json!({"edges":edges})).unwrap();
        let finished = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let first = finished["feature"].as_u64().unwrap();
        let second = finished["parts"][0].as_u64().unwrap();
        let state = s.model.state();
        let names = [first, second].map(|id| state.bodies.iter().find(|body| body.feature == id).unwrap().name.clone());
        s.execute("solid.pattern.rectangular", &json!({"bodies":names,"dir1":[1,0,0],"count1":2,"spacing1":20})).unwrap();
        s.execute("form.edit", &json!({"feature":first})).unwrap();
        let a = opening(&s.forms_prototype.as_ref().unwrap().cage);
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(second).unwrap().kind else { panic!("expected donor Form") };
        let b = opening(&definition.cage);
        s.execute("form.prototype.weld", &json!({"other":{"kind":"feature","feature":second},"first_edge":a,"second_edge":b})).unwrap();
        let document = s.doc.to_json();
        let draft = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap_err().to_string();
        assert!(error.contains("merge separate copy sources"), "{error}");
        assert_eq!(s.doc.to_json(), document);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), draft);
    }

    #[test]
    fn weld_refuses_body_position_and_named_vertex_consumers_without_changing_source_or_draft() {
        for vertex in [false, true] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
            let edges = seam(&s.forms_prototype.as_ref().unwrap().cage);
            s.execute("form.prototype.unweld", &json!({"edges":edges})).unwrap();
            let finished = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
            let first = finished["feature"].as_u64().unwrap();
            let second = finished["parts"][0].as_u64().unwrap();
            let body = s.model.result(second).unwrap().state.bodies.iter().find(|body| body.feature == second).unwrap().name.clone();
            let faces = s.execute("model.faces", &json!({"body":body})).unwrap();
            let point = faces["faces"][0]["point"].clone();
            let edges = s.execute("model.edges", &json!({"body":body})).unwrap();
            let edge = edges["edges"][0]["name"].as_str().unwrap().to_owned();
            let child = s.execute("face.delete", &json!({"body":body,"faces":[point],"heal":false})).unwrap()["feature"].as_u64().unwrap();
            assert!(s.model.result(child).unwrap().error.is_none());
            let feature = s.doc_mut().feature_mut(child).unwrap();
            feature.face_names.clear(); // The legal positional schema of older designs.
            if vertex {
                let at: solidcraft_kernel::api::Vec3 = serde_json::from_value(point).unwrap();
                feature.kind = crate::doc::FeatureKind::ConstructionPoint {
                    def: crate::doc::construct::PointDef::At { point: crate::doc::construct::GeoRef::Vertex { at, edges: Some(vec![edge]) } },
                };
            }
            s.refresh();
            assert!(s.model.result(child).unwrap().error.is_none());
            s.execute("form.edit", &json!({"feature":first})).unwrap();
            let a = opening(&s.forms_prototype.as_ref().unwrap().cage);
            let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.feature(second).unwrap().kind else { panic!("expected donor Form") };
            let b = opening(&definition.cage);
            s.execute("form.prototype.weld", &json!({"other":{"kind":"feature","feature":second},"first_edge":a,"second_edge":b})).unwrap();
            let document = serde_json::to_value(s.doc.as_ref()).unwrap();
            let draft = s.forms_prototype.as_ref().unwrap().inspect();
            let error = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap_err().to_string();
            assert!(error.contains("topology reference"), "{error}");
            assert_eq!(serde_json::to_value(s.doc.as_ref()).unwrap(), document);
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), draft);
            assert!(s.model.result(child).unwrap().error.is_none());
        }
    }
    #[test]
    fn whole_rigid_edits_keep_local_controls_and_partial_edits_use_world_coordinates() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":1})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let transform = crate::doc::rigid(Vec3::new(30.0, -10.0, 7.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_2);
        let indices: Vec<_> = (0..original.cage.points.len()).collect();
        let targets: Vec<_> = original
            .cage
            .points
            .iter()
            .map(|&p| {
                let p = crate::doc::apply_point(&transform, p);
                [p.x, p.y, p.z]
            })
            .collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":indices,"positions":targets})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage, original.cage);
        assert!(!f.placement.is_identity());
        assert_eq!(f.inspect()["undo"], 1);
        for (p, q) in f.control_positions().iter().zip(&targets) {
            assert!(p.dist(Vec3::new(q[0], q[1], q[2])) < 1e-10);
        }
        let placed = f.definition();
        let target = f.surface.vertices[0] + Vec3::new(0.2, -0.1, 0.3);
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[0],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.surface.vertices[0].dist(target) < 1e-9);
        assert_eq!(f.placement, placed.placement);
        assert_ne!(f.cage, original.cage);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), placed);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), placed);
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let mut invalid = crate::doc::IDENTITY;
        invalid[0][0] = 2.0;
        assert!(s.execute("form.prototype.transform", &json!({"matrix":invalid})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }
    #[test]
    fn surface_pulling_uses_authored_work_budget_independently_of_cached_preview_density() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().clone();
        let indices: Vec<_> = (0..8).collect();
        let targets: Vec<_> = indices
            .iter()
            .map(|&i| {
                let point = original.surface.vertices[i];
                [point.x, point.y, point.z + 0.1]
            })
            .collect();
        let args = json!({"vertices":indices,"positions":targets});
        s.execute("form.prototype.set_surface_vertices", &args).unwrap();
        let expected = s.forms_prototype.as_ref().unwrap().definition();
        let mut dense = original.clone();
        let triangle = dense.surface.mesh.triangles[0];
        let face = dense.surface.mesh.tri_face[0];
        // Duplicate coincident display triangles without changing authored
        // geometry or the solve. The old display-count gate refused this edit.
        let surface = std::sync::Arc::make_mut(&mut dense.surface);
        surface.mesh.triangles.resize(500_001, triangle);
        surface.mesh.tri_face.resize(500_001, face);
        s.forms_prototype = Some(dense);
        s.execute("form.prototype.set_surface_vertices", &args).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), expected);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original.definition());
        s.execute("form.prototype.create", &json!({"segments":[4,4,4],"levels":4})).unwrap();
        let expensive = s.forms_prototype.as_mut().unwrap();
        let source = expensive.definition();
        std::sync::Arc::make_mut(&mut expensive.surface).mesh.triangles.clear();
        let indices: Vec<_> = (0..85).collect();
        let targets: Vec<_> = indices
            .iter()
            .map(|&i| {
                let point = expensive.surface.vertices[i];
                [point.x, point.y, point.z + 0.1]
            })
            .collect();
        let error = s.execute("form.prototype.set_surface_vertices", &json!({"vertices":indices,"positions":targets})).unwrap_err();
        assert!(error.to_string().contains("surface solve budget"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source, "an empty display cache cannot bypass the evaluator work limit");
    }
    #[test]
    fn whole_scaling_preserves_large_hierarchies_details_and_one_gesture_history() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        let faces: Vec<_> = (0..24).collect();
        s.execute("form.prototype.refine", &json!({"faces":faces,"counts":[4,4]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let vertex = *f.hierarchy.as_ref().unwrap().controls.iter().find(|(_, level)| **level == 2).unwrap().0;
        let p = f.surface.vertices[vertex] + Vec3::Z * 0.3;
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let original = f.definition();
        let old_undo = f.inspect()["undo"].as_u64().unwrap();
        let indices: Vec<_> = f.logical.faces.iter().flatten().copied().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        assert!(indices.len() > 256);
        let pivot = Vec3::new(8.0, -4.0, 3.0);
        let affine = |p: Vec3| {
            let q = p - pivot;
            pivot + Vec3::new(1.3 * q.x, 0.8 * q.y, 1.1 * q.z) + Vec3::new(4.0, 3.0, -2.0)
        };
        let original_world = f.control_positions();
        let targets: Vec<_> = indices.iter().map(|&i| affine(f.surface.vertices[i])).map(|p| [p.x, p.y, p.z]).collect();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":indices,"positions":targets})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.hierarchy.as_ref().unwrap().leaves, original.hierarchy.as_ref().unwrap().leaves);
        assert_eq!(f.hierarchy.as_ref().unwrap().controls, original.hierarchy.as_ref().unwrap().controls);
        for (p, q) in f.control_positions().iter().zip(original_world) {
            assert!(p.dist(affine(q)) < 1e-8);
        }
        for (&i, p) in indices.iter().zip(&targets) {
            assert!(f.surface.vertices[i].dist(Vec3::new(p[0], p[1], p[2])) < 1e-8);
        }
        let targets: Vec<_> = indices.iter().map(|&i| f.surface.vertices[i] * 1.1).map(|p| [p.x, p.y, p.z]).collect();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":indices,"positions":targets,"checkpoint":false})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], old_undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let scaled = s.forms_prototype.as_ref().unwrap().definition();
        let decoded: crate::doc::forms::Definition = serde_json::from_str(&serde_json::to_string(&scaled).unwrap()).unwrap();
        assert_eq!(decoded, scaled);
        assert_eq!(scaled.hierarchy.as_ref().unwrap().evaluate().unwrap(), scaled.cage);
    }
    #[test]
    fn whole_scale_handles_planar_forms_and_keeps_mirror_partners() {
        use solidcraft_kernel::api::Vec3;
        for primitive in ["face", "box"] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":primitive,"segments":[1,1,1],"levels":1})).unwrap();
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let original = f.definition();
            let indices: Vec<_> = (0..f.cage.points.len()).collect();
            let world = f.control_positions();
            let targets: Vec<_> = world.iter().map(|p| *p * 1.6 + Vec3::new(10.0, -8.0, 2.0)).map(|p| [p.x, p.y, p.z]).collect();
            s.execute("form.prototype.set_vertices", &json!({"vertices":indices,"positions":targets})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            assert_eq!(f.symmetry.as_ref().unwrap().partners, original.symmetry.unwrap().partners);
            for (i, &j) in f.symmetry.as_ref().unwrap().partners.iter().enumerate() {
                assert!(f.symmetry.as_ref().unwrap().reflect(f.cage.points[i]).dist(f.cage.points[j]) < 1e-8);
            }
            for (p, q) in f.control_positions().iter().zip(&targets) {
                assert!(p.dist(Vec3::new(q[0], q[1], q[2])) < 1e-8);
            }
        }
    }
    #[test]
    fn a_form_in_a_placed_component_reopens_without_baking_or_double_placement() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        let created = s.execute("component.create", &json!({"name":"Placed Form","grounded":false})).unwrap();
        let component = created["component"].as_u64().unwrap();
        let occurrence = created["occurrence"].as_u64().unwrap();
        s.execute("occurrence.move", &json!({"occurrence":occurrence,"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true})).unwrap();
        let frame = s.doc.component_transform(component);
        s.execute("form.prototype.create", &json!({"dimensions":[10,10,10],"segments":[1,1,1],"levels":1})).unwrap();
        let cage = s.forms_prototype.as_ref().unwrap().cage.clone();
        s.execute("form.prototype.transform", &json!({"matrix":frame})).unwrap();
        let world = s.forms_prototype.as_ref().unwrap().control_positions();
        let finished = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let feature = finished["feature"].as_u64().unwrap();
        let f = s.doc.feature(feature).unwrap();
        assert_eq!(f.component, component);
        let crate::doc::FeatureKind::Form { definition, .. } = &f.kind else { panic!("expected Form") };
        assert_eq!(definition.cage, cage);
        assert!(definition.placement.matrix().iter().flatten().zip(crate::doc::IDENTITY.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-10));
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        for (a, b) in f.control_positions().iter().zip(&world) {
            assert!(a.dist(*b) < 1e-9);
        }
        let target = world[0] + Vec3::X * 0.25;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[target.x,target.y,target.z]]})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.control_positions()[0].dist(target) < 1e-9);
        for (i, p) in f.control_positions().iter().enumerate().skip(1) {
            assert!(p.dist(world[i]) < 1e-9);
        }
    }
    #[test]
    fn rigid_surface_motion_preserves_hierarchical_details_and_local_symmetry() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let original = f.definition();
        let indices: Vec<_> = f.logical.faces.iter().flatten().copied().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let transform = crate::doc::rigid(Vec3::new(20.0, 8.0, 3.0), Vec3::ZERO, Vec3::Y, 0.6);
        let positions: Vec<_> = indices
            .iter()
            .map(|&i| {
                let p = crate::doc::apply_point(&transform, f.surface.vertices[i]);
                [p.x, p.y, p.z]
            })
            .collect();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":indices,"positions":positions})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage, original.cage);
        assert_eq!(f.hierarchy, original.hierarchy);
        assert_eq!(f.symmetry, original.symmetry);
        assert!(!f.placement.is_identity());
        for (&i, p) in indices.iter().zip(positions) {
            assert!(f.surface.vertices[i].dist(Vec3::new(p[0], p[1], p[2])) < 1e-9);
        }
        let vertex = *f.hierarchy.as_ref().unwrap().controls.iter().find(|(_, level)| **level == 1).unwrap().0;
        let target = f.surface.vertices[vertex] + f.placement.vector(Vec3::Z * 0.15);
        let placement = f.placement.clone();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[vertex],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.surface.vertices[vertex].dist(target) < 1e-8);
        assert_eq!(f.placement, placement);
        assert_ne!(f.hierarchy, original.hierarchy);
        f.symmetry.as_ref().unwrap().validate(&f.cage).unwrap();
    }
    #[test]
    fn preview_updates_start_from_the_original_and_cancel_restores_redo_history() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","levels":2})).unwrap();
        let p = s.forms_prototype.as_ref().unwrap().cage.points[0];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z+1.0]]})).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["redo"], 1);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        for distance in [1.0, 3.0] {
            s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"thicken","distance":distance,"sharp":true}})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            assert_eq!(f.cage.points.len(), original.cage.points.len() * 2);
            assert_eq!(f.inspect()["undo"], 1);
            assert_eq!(f.cage.points.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max), distance);
        }
        let good = s.forms_prototype.as_ref().unwrap().inspect();
        assert!(s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"thicken","distance":0.0}})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), good);
        assert!(s.execute("form.prototype.commit", &json!({})).is_err());
        assert!(s.execute("form.prototype.create", &json!({})).is_err());
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.definition(), original);
        assert_eq!((f.inspect()["undo"].as_u64(), f.inspect()["redo"].as_u64()), (Some(0), Some(1)));
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"thicken","distance":2.0}})).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        assert!(!s.forms_prototype.as_ref().unwrap().has_tool_preview());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(s.doc.features.is_empty());
    }
    /// A mirrored sheet symmetric only to rounding, 6 x 4 faces 2 mm wide with each coordinate up
    /// to 5e-7 mm off: Thicken solves for the copy, which can land farther from its partner's
    /// image than symmetry tolerates; the Form takes it with its symmetry kept.
    #[test]
    fn thickening_a_sheet_symmetric_to_rounding_keeps_its_symmetry() {
        let mut seed = 7_u64;
        let mut jitter = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 / (1_u64 << 53) as f64 - 0.5) * 1e-6
        };
        for case in 0..40 {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,8,1],"segments":[6,4,1],"levels":1})).unwrap();
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            let form = s.forms_prototype.as_mut().unwrap();
            let mut cage = form.cage.clone();
            for p in &mut cage.points {
                let z = if case % 2 == 0 { 0.02 * (p.x * p.x + p.y * p.y) } else { 0.8 * (1.5 * p.x).det_cos() * (1.25 * p.y).det_cos() };
                *p = solidcraft_kernel::api::Vec3::new(p.x + jitter(), p.y + jitter(), z + jitter());
            }
            form.replace_cage(cage, None).unwrap();
            s.execute("form.prototype.topology", &json!({"tool":"thicken","distance":2.0,"sharp":true}))
                .unwrap_or_else(|error| panic!("case {case}: {error}"));
            let f = s.forms_prototype.as_ref().unwrap();
            assert_eq!(f.cage.points.len(), 70);
            f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();
        }
    }
    /// A wavy sheet of 4 x 2 faces, 54 x 35 mm, thickened by -1 mm (#40710). At point 4 its rim
    /// bends by 22°, and that point is a corner of both skins: a crease ends there and the rim is
    /// sharp, by Sharp rims or by its own creases, or the point is sharp itself. Left smooth, the
    /// wall's edge there bowed along itself until the walls beside it folded and Finish refused
    /// them. That edge is now as sharp as the corner, and the body closes.
    #[test]
    fn a_thickened_sheet_with_a_crease_to_its_rim_finishes() {
        let positions = [
            [-27.3454, -18.0461, 0.6843],
            [-12.9397, -17.3319, 4.4173],
            [-13.0516, -0.1371, -4.9088],
            [-26.9521, -0.2922, -0.7605],
            [-0.1731, -17.3149, -2.2211],
            [0.3246, 0.4046, 2.4683],
            [13.5414, -18.2668, -3.6445],
            [13.6234, 0.2969, 4.0501],
            [26.5529, -17.0196, 3.4891],
            [27.2308, 0.4121, -3.8774],
            [-13.0243, 18.1248, 4.4173],
            [-26.4899, 17.4612, 0.6843],
            [-0.486, 18.087, -2.2211],
            [13.4973, 17.3993, -3.6445],
            [26.9207, 17.2215, 3.4891],
        ];
        for (mut crease, sharp) in [
            (json!({"edges": [[4, 5]]}), true),
            (json!({"edges": [[4, 5], [1, 4], [4, 6]]}), false),
            (json!({"vertices": [4]}), true),
            (json!({"vertices": [4]}), false),
        ] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[53.63,35.26,1],"segments":[4,2,1],"levels":1})).unwrap();
            s.execute("form.prototype.set_vertices", &json!({"vertices":(0..15).collect::<Vec<_>>(),"positions":positions})).unwrap();
            crease["tool"] = json!("crease");
            crease["distance"] = json!(10);
            s.execute("form.prototype.topology", &crease).unwrap();
            s.execute("form.prototype.topology", &json!({"tool":"thicken","distance":-1,"sharp":sharp})).unwrap();
            s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
            assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["closed"], true, "{crease}");
        }
    }
    #[test]
    fn computed_form_actions_adopt_the_edit_and_cannot_overwrite_a_newer_form() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face"})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let prepared =
            s.scratch().compute_commands(&[("form.prototype.set_vertices".into(), json!({"vertices":[0],"positions":[[-21,-20,1]]}))], None).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        s.accept_commands(prepared).unwrap();
        assert_ne!(s.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        let stale =
            s.scratch().compute_commands(&[("form.prototype.set_vertices".into(), json!({"vertices":[0],"positions":[[-22,-20,2]]}))], None).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[-23,-20,3]]})).unwrap();
        let current = s.forms_prototype.as_ref().unwrap().inspect();
        assert!(!stale.is_current(&s));
        assert!(s.accept_commands(stale).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), current);
    }
    #[test]
    fn bridge_materializes_local_details_and_undo_restores_the_hierarchy() {
        use solidcraft_feature_forms::{hierarchy::Hierarchy, primitives::Parameters};
        let parameters = Parameters { kind: "face".into(), segments: [1; 3], dimensions: [10.0; 3], ..Default::default() };
        let mut cage = parameters.build().unwrap();
        for f in &mut cage.faces {
            f.reverse();
        }
        let other = Parameters { segments: [2; 3], ..parameters.clone() }.build().unwrap();
        let offset = cage.points.len();
        cage.points.extend(other.points.iter().map(|p| *p + solidcraft_kernel::api::Vec3::Z * 4.0));
        cage.faces.extend(other.faces.iter().map(|f| f.iter().map(|v| v + offset).collect()));
        let mut h = Hierarchy::new(cage).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let control = *h.controls.iter().find(|(_, level)| **level == 1).unwrap().0;
        h.add_deltas(&[control], &[solidcraft_kernel::api::Vec3::Z * 0.2]).unwrap();
        let (material, remap) = h.materialize().unwrap();
        let loops = material.boundary_loops().unwrap();
        let seeds: Vec<_> = loops.iter().map(|l| *remap.iter().find(|(_, new)| **new == l[0]).unwrap().0).collect();
        let definition = crate::doc::forms::Definition {
            placement: Default::default(),
            cage: h.evaluate().unwrap(),
            parameters,
            symmetry: None,
            hierarchy: Some(h),
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let mut s = Session {
            forms_prototype: Some(Box::new(crate::forms_prototype::Form::from_definition(definition.clone(), 1, None).unwrap())),
            ..Default::default()
        };
        // The bake turns the refined face into a grid of 4 by 4 quads with 16 points around; the
        // other sheet is 2 by 2 with 8 around.
        assert_eq!((material.points.len(), material.faces.len()), (25 + 9, 16 + 4));
        let around: std::collections::BTreeSet<usize> = loops.iter().map(Vec::len).collect();
        assert_eq!(around, [8, 16].into());
        // Two rows of faces on a copy: the ring has the 8 points of the smaller opening, after the
        // baked points. The row beside the larger opening has (16 + 8) / 2 = 12 quads, the other 8.
        let mut rings = s.scratch();
        rings.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":seeds,"segments":2})).unwrap();
        let f = rings.forms_prototype.as_ref().unwrap();
        assert!(f.hierarchy.is_none());
        assert_eq!(f.cage.points[..material.points.len()], material.points[..]);
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (material.points.len() + 8, material.faces.len() + 12 + 8));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":seeds})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.hierarchy.is_none());
        assert_eq!(f.cage.points, material.points);
        assert_eq!(f.cage.faces.len(), material.faces.len() + 12);
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        assert_eq!(f.inspect()["undo"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), definition);
    }
    /// Two open tubes on the Z axis as a Form without refinement: one from z = -10 to its opening at
    /// z = 0 with the outline `low`, one from its opening at z = 6 to z = 16 with the outline `high`,
    /// both counter-clockwise seen from above. Points, each row in outline order: the lower
    /// tube's far end and opening, then the upper tube's opening and far end.
    fn bridge_tubes(low: &[[f64; 2]], high: &[[f64; 2]]) -> Session {
        let mut cage = solidcraft_feature_forms::Cage::default();
        for (outline, levels) in [(low, [-10.0, 0.0]), (high, [6.0, 16.0])] {
            let (first, n) = (cage.points.len(), outline.len());
            for z in levels {
                cage.points.extend(outline.iter().map(|&[x, y]| solidcraft_kernel::api::Vec3::new(x, y, z)));
            }
            cage.faces.extend((0..n).map(|i| vec![first + i, first + (i + 1) % n, first + n + (i + 1) % n, first + n + i]));
        }
        let definition = crate::doc::forms::Definition {
            placement: Default::default(),
            cage,
            parameters: solidcraft_feature_forms::primitives::Parameters { kind: "face".into(), ..Default::default() },
            symmetry: None,
            hierarchy: None,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            frozen: Default::default(),
            result: None,
        };
        let mut s = Session::new(crate::doc::Document::new("Bridge"));
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 1, None).unwrap()));
        s
    }
    const BRIDGE_SQUARE: [[f64; 2]; 4] = [[5.0, 5.0], [-5.0, 5.0], [-5.0, -5.0], [5.0, -5.0]];
    #[test]
    fn bridge_segments_and_offset_are_one_undo_step_and_survive_save_and_reopen() {
        let mut s = bridge_tubes(&BRIDGE_SQUARE, &BRIDGE_SQUARE);
        let before = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((before.cage.points.len(), before.cage.faces.len()), (16, 8));
        // Without the new fields: one row, every point of the lower opening (4, 7, 6, 5 in its
        // direction) joined to the one above it (8, 11, 10, 9), no new point.
        let mut plain = s.scratch();
        plain.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8]})).unwrap();
        let cage = &plain.forms_prototype.as_ref().unwrap().cage;
        assert_eq!(cage.points, before.cage.points);
        assert_eq!(cage.faces[8..], [vec![7, 4, 8, 11], vec![6, 7, 11, 10], vec![5, 6, 10, 9], vec![4, 5, 9, 8]]);
        let mut defaults = s.scratch();
        defaults.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"segments":1,"offset":0})).unwrap();
        assert_eq!(&defaults.forms_prototype.as_ref().unwrap().cage, cage);
        // Three rows turned by one point: 4 pairs with 11, the point above its neighbour 7. The
        // two rings are points 16..20 and 20..24, in the order of the lower opening.
        let request = json!({"tool":"bridge","vertices":[4, 8],"segments":3,"offset":1});
        s.execute("form.prototype.topology", &request).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let bridged = form.definition();
        assert_eq!(form.inspect()["undo"], 1);
        assert_eq!(bridged.cage.points[..16], before.cage.points[..]);
        let rows = [
            [vec![7, 4, 16, 17], vec![6, 7, 17, 18], vec![5, 6, 18, 19], vec![4, 5, 19, 16]],
            [vec![17, 16, 20, 21], vec![18, 17, 21, 22], vec![19, 18, 22, 23], vec![16, 19, 23, 20]],
            [vec![21, 20, 11, 10], vec![22, 21, 10, 9], vec![23, 22, 9, 8], vec![20, 23, 8, 11]],
        ];
        assert_eq!(bridged.cage.faces[8..], rows.concat());
        assert_eq!(bridged.cage.points.len(), 24);
        // The strand from point 4 at (5, 5, 0) to point 11 at (5, -5, 6) is sqrt(136) long and
        // leaves and arrives along +Z: a third of the way it is at
        // (5, 5 - 7/27 * 10, 7/27 * 6 + 2/27 * sqrt(136)), two thirds at
        // (5, 5 - 20/27 * 10, 20/27 * 6 - 2/27 * sqrt(136)).
        let lift = 2.0 / 27.0 * 136.0_f64.sqrt();
        for (id, want) in [(16, [5.0, 5.0 - 70.0 / 27.0, 42.0 / 27.0 + lift]), (20, [5.0, 5.0 - 200.0 / 27.0, 120.0 / 27.0 - lift])] {
            let p = bridged.cage.points[id];
            assert!(p.dist(solidcraft_kernel::api::Vec3::new(want[0], want[1], want[2])) < 1e-12, "{id} {p:?}");
        }
        assert!((bridged.cage.points[16].z - 2.419_400_280_717_822).abs() < 1e-12);
        // Blend 0 puts the same rings on the straight line, a third and two thirds of the way.
        let mut straight = bridge_tubes(&BRIDGE_SQUARE, &BRIDGE_SQUARE);
        straight.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"segments":3,"offset":1,"blend":0})).unwrap();
        let cage = &straight.forms_prototype.as_ref().unwrap().cage;
        assert_eq!(cage.faces, bridged.cage.faces);
        for (id, want) in [(16, [5.0, 5.0 - 10.0 / 3.0, 2.0]), (20, [5.0, 5.0 - 20.0 / 3.0, 4.0])] {
            assert!(cage.points[id].dist(solidcraft_kernel::api::Vec3::new(want[0], want[1], want[2])) < 1e-12, "{id} {:?}", cage.points[id]);
        }
        // Free edges pick the openings as well as points do.
        let mut by_edges = bridge_tubes(&BRIDGE_SQUARE, &BRIDGE_SQUARE);
        by_edges.execute("form.prototype.topology", &json!({"tool":"bridge","edges":[[5, 6], [10, 11]],"segments":3,"offset":1})).unwrap();
        assert_eq!(by_edges.forms_prototype.as_ref().unwrap().definition(), bridged);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), bridged);
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none());
        reopened.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), bridged);
    }
    #[test]
    fn bridge_joins_unequal_openings_of_a_base_cage_and_keeps_frozen_points() {
        // A square on its corner below (opening 4..8) and a hexagon above (8..14): five quads, the
        // one at point 6 with two edges of the hexagon.
        let hexagon = [[10.0, 0.0], [5.0, 8.5], [-5.0, 8.5], [-10.0, 0.0], [-5.0, -8.5], [5.0, -8.5]];
        let mut s = bridge_tubes(&[[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]], &hexagon);
        s.execute("form.prototype.freeze", &json!({"vertices":[4, 6, 8]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        let mut one = s.scratch();
        one.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8]})).unwrap();
        let form = one.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.points, before.cage.points);
        assert_eq!(form.cage.faces[10..], [vec![7, 4, 8, 13], vec![6, 7, 13, 12], vec![6, 12, 11, 10], vec![5, 6, 10, 9], vec![4, 5, 9, 8]]);
        assert_eq!(form.frozen, [4, 6, 8].into());
        // Two rows: a ring of four points (20..24), four quads below it and the five above.
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"segments":2})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!((form.cage.points.len(), form.cage.faces.len()), (24, 19));
        assert!(form.cage.faces.iter().all(|face| face.len() == 4));
        assert_eq!(form.cage.points[..20], before.cage.points[..]);
        assert_eq!(form.frozen, [4, 6, 8].into());
        assert_eq!(form.cage.boundary_loops().unwrap().len(), 2);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
    }
    #[test]
    fn bridge_refuses_bad_segments_and_odd_openings_in_words_and_changes_nothing() {
        let mut s = bridge_tubes(&BRIDGE_SQUARE, &BRIDGE_SQUARE);
        let source = s.forms_prototype.as_ref().unwrap().inspect();
        for segments in [0, 65] {
            let error = s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"segments":segments})).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("invalid parameters for `form.prototype.topology`: `segments` must be a whole number from 1 to 64, not {segments}")
            );
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), source);
        }
        for (blend, named) in [(-0.1, "-0.1"), (1.5, "1.5")] {
            let error = s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"segments":2,"blend":blend})).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("invalid parameters for `form.prototype.topology`: `blend` must be a number from 0 to 1, not {named}")
            );
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), source);
        }
        for request in [
            json!({"tool":"bridge","vertices":[4, 8],"blend":"1"}),
            json!({"tool":"bridge","vertices":[4, 8],"segments":-1}),
            json!({"tool":"bridge","vertices":[4, 8],"segments":1.5}),
            json!({"tool":"bridge","vertices":[4, 8],"offset":0.5}),
            json!({"tool":"bridge","vertices":[4, 8],"offset":"1"}),
            json!({"tool":"bridge","vertices":[4, 8],"flip":true}),
        ] {
            assert!(s.execute("form.prototype.topology", &request).is_err(), "{request}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), source, "{request}");
        }
        // The largest and the smallest whole numbers are turns like any other.
        for offset in [i64::MAX, i64::MIN] {
            let mut turned = s.scratch();
            turned.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"offset":offset})).unwrap();
            assert_eq!(turned.forms_prototype.as_ref().unwrap().cage.faces.len(), 12);
        }
        // Four points and five: no row of four-sided faces joins them.
        let pentagon = [[10.0, 0.0], [3.0, 9.5], [-8.0, 6.0], [-8.0, -6.0], [3.0, -9.5]];
        let mut odd = bridge_tubes(&BRIDGE_SQUARE, &pentagon);
        let source = odd.forms_prototype.as_ref().unwrap().inspect();
        let error = odd.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[4, 8],"segments":2})).unwrap_err();
        assert_eq!(
            error.to_string(),
            "subdivision: these openings have 4 and 5 points; Bridge needs both counts even or both odd, so that every new face has four sides. Add a point to one of them or delete one first"
        );
        assert_eq!(odd.forms_prototype.as_ref().unwrap().inspect(), source);
    }
    #[test]
    fn enabling_symmetry_refuses_unpaired_creases_without_changing_history() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let edge = form.cage.edges().unwrap().into_iter().find(|edge| edge.iter().all(|&id| form.cage.points[id].x > 0.0)).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":2.0})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap_err();
        assert!(error.to_string().contains("creases must be mirrored"));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    #[test]
    fn make_symmetric_about_a_tilted_plane_holds_through_edits_scale_undo_and_reopen() {
        use solidcraft_kernel::api::record::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,30,30],"segments":[2,2,2],"levels":1})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let corner = original.cage.points.iter().position(|p| p.x > 1.0 && p.y > 1.0 && p.z > 1.0).unwrap();
        let pulled = original.cage.points[corner] + Vec3::new(9.0, 4.0, -2.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[pulled.x,pulled.y,pulled.z]]})).unwrap();
        let asymmetric = s.forms_prototype.as_ref().unwrap().definition();
        let angle = 15.0_f64.to_radians();
        let n = Vec3::new(cad_geom::det::cos(angle), 0.0, cad_geom::det::sin(angle));
        let reply = s
            .execute("form.prototype.make_symmetric", &json!({"plane":{"origin":[2,0,0],"normal":[n.x,n.y,n.z]},"keep":"negative","tolerance":0.001}))
            .unwrap();
        assert!(reply["symmetry"].is_null());
        let plane = &reply["symmetry_plane"];
        let normal = Vec3::new(plane["normal"][0].as_f64().unwrap(), plane["normal"][1].as_f64().unwrap(), plane["normal"][2].as_f64().unwrap());
        let origin = Vec3::new(plane["origin"][0].as_f64().unwrap(), plane["origin"][1].as_f64().unwrap(), plane["origin"][2].as_f64().unwrap());
        assert!(normal.dist(n) < 1e-12);
        // The point of the plane nearest the origin: n (n · (2, 0, 0)).
        assert!(origin.dist(n * (2.0 * cad_geom::det::cos(angle))) < 1e-12);
        assert_eq!(reply["make_symmetric"]["groups"].as_u64(), Some(9));
        assert_eq!(reply["make_symmetric"]["fixed"].as_u64(), Some(8));
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.clone().unwrap();
        symmetry.validate_reflection(&f.cage).unwrap();
        // The far side (-X) is kept; the pulled +X corner is now the mirror image of its partner.
        let partner = symmetry.partners[corner];
        assert_eq!(f.cage.points[partner], original.cage.points[partner]);
        assert!(f.cage.points[corner].dist(symmetry.reflect(original.cage.points[partner])) < 1e-12);
        // An edit of one control moves its partner.
        let target = f.cage.points[partner] + Vec3::new(-3.0, 2.0, 1.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[partner],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.cage.points[partner].dist(target) < 1e-12);
        assert!(f.cage.points[corner].dist(symmetry.reflect(target)) < 1e-12);
        let surface = f.surface.vertices[partner] + Vec3::new(0.0, 0.0, 1.5);
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[partner],"positions":[[surface.x,surface.y,surface.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.surface.vertices[partner].dist(surface) < 1e-8);
        assert!(f.surface.vertices[corner].dist(symmetry.reflect(surface)) < 1e-8);
        // A uniform scale about the origin moves the plane with the controls.
        let all: Vec<usize> = (0..f.cage.points.len()).collect();
        let scaled: Vec<_> = f.control_positions().iter().map(|p| [p.x * 1.5, p.y * 1.5, p.z * 1.5]).collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":scaled})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let scaled_symmetry = f.symmetry.clone().unwrap();
        assert!(scaled_symmetry.normal.unwrap().dist(n) < 1e-12);
        assert!((scaled_symmetry.origin - 3.0 * cad_geom::det::cos(angle)).abs() < 1e-9);
        scaled_symmetry.validate_reflection(&f.cage).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry, Some(symmetry.clone()));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), asymmetric);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let made = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(made.symmetry, Some(symmetry.clone()));
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        let saved = serde_json::to_value(s.doc.as_ref()).unwrap();
        let restored: crate::doc::Document = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry, Some(symmetry));
        assert_eq!(f.cage, made.cage);
    }

    #[test]
    fn a_tilted_mirror_drives_seam_extrusion_and_refinement() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,30,30],"segments":[2,2,2],"levels":1})).unwrap();
        let angle = 15.0_f64.to_radians();
        s.execute(
            "form.prototype.make_symmetric",
            &json!({"plane":{"origin":[2,0,0],"normal":[cad_geom::det::cos(angle),0,cad_geom::det::sin(angle)]}}),
        )
        .unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let partners = f.symmetry.as_ref().unwrap().partners.clone();
        // A base topology tool finds the partners again about the same plane.
        let edge = f.cage.edges().unwrap().into_iter().find(|e| e.iter().all(|&v| f.cage.points[v].x > 10.0)).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":2.0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry.as_ref().unwrap().partners, partners);
        assert_eq!(f.cage.edge_creases.len(), 2);
        // A top face touching the seam: it and its mirror form one region joined at the plane, so
        // the extrusion is held to the plane's direction and both halves stay mirrored.
        let face = f
            .logical
            .faces
            .iter()
            .position(|face| {
                face.iter().all(|&v| f.cage.points[v].z > 1.0)
                    && face.iter().any(|&v| partners[v] == v)
                    && face.iter().any(|&v| f.cage.points[v].x > 10.0)
            })
            .unwrap();
        s.execute("form.prototype.extrude_drag", &json!({"faces":[face],"displacement":[0,0,3],"checkpoint":true})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.as_ref().unwrap();
        assert!(symmetry.normal.is_some());
        symmetry.validate_reflection(&f.cage).unwrap();
        assert!(f.cage.points.len() > partners.len());
        let face = f.logical.faces.iter().position(|face| !face.is_empty() && face.iter().all(|&v| f.cage.points[v].x > 20.0)).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[face],"counts":[2,1]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.hierarchy.is_some());
        let symmetry = f.symmetry.as_ref().unwrap();
        assert!(symmetry.normal.is_some());
        symmetry.validate_reflection(&f.cage).unwrap();
    }

    #[test]
    fn make_symmetric_matches_the_named_plane_and_runs_as_a_tool_preview() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let corner = f.cage.points.iter().position(|p| p.x > 1.0).unwrap();
        let p = f.cage.points[corner];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[p.x + 5.0,p.y,p.z]]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = s.execute("form.prototype.tool.preview", &json!({"make_symmetric":{"plane":"YZ","keep":"negative"}})).unwrap();
        assert_eq!(preview["symmetry"].as_u64(), Some(0));
        assert_eq!(preview["tool_preview"], json!(true));
        let named = s.forms_prototype.as_ref().unwrap().definition();
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        let mut cancelled = s.forms_prototype.as_ref().unwrap().inspect();
        cancelled["revision"] = before["revision"].clone();
        assert_eq!(cancelled, before);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"make_symmetric":{"axis":0,"keep":"negative"}})).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.definition(), named);
        assert_eq!(f.cage.points[corner].x, p.x);
        // The other side kept: the corner stays pulled and its partner follows it.
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let reply = s.execute("form.prototype.make_symmetric", &json!({"axis":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[corner].x, p.x + 5.0);
        assert_eq!(f.cage.points[f.symmetry.as_ref().unwrap().partners[corner]].x, -(p.x + 5.0));
        assert_eq!(reply["make_symmetric"]["largest_move"].as_f64(), Some(5.0));
    }

    #[test]
    fn make_symmetric_refuses_unmirrored_layouts_refined_forms_and_ambiguous_planes() {
        let mut s = Session::default();
        // One of the two faces on the right extruded: no plane across X mirrors that layout.
        s.execute("form.prototype.create", &json!({"primitive":"box","segments":[2,2,1],"levels":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let right = |face: &Vec<usize>| face.iter().all(|&v| f.cage.points[v].x > 1.0 && f.cage.points[v].y > -1.0);
        let face = f.cage.faces.iter().position(right).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[face],"displacement":[8,0,0]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.execute("form.prototype.make_symmetric", &json!({"axis":0})).unwrap_err().to_string();
        assert!(error.contains("not mirrored"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        for params in [json!({}), json!({"axis":0,"plane":"YZ"}), json!({"axis":3})] {
            assert!(s.execute("form.prototype.make_symmetric", &params).is_err(), "{params}");
        }
        let beside = s.execute("form.prototype.make_symmetric", &json!({"plane":{"origin":[500,0,0],"normal":[1,0,0]}})).unwrap_err().to_string();
        assert!(beside.contains("does not pass through"), "{beside}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // The whole right end extruded: that layout is mirrored between the rings at x = 0 and 20, not about the ring at x = 0.
        let mut end = Session::default();
        end.execute("form.prototype.create", &json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let f = end.forms_prototype.as_ref().unwrap();
        let face = f.cage.faces.iter().position(|face| face.iter().all(|&v| f.cage.points[v].x > 1.0)).unwrap();
        end.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[face],"displacement":[8,0,0]})).unwrap();
        let mut rings: Vec<f64> = end.forms_prototype.as_ref().unwrap().cage.points.iter().map(|p| p.x).collect();
        rings.sort_by(f64::total_cmp);
        rings.dedup();
        assert_eq!(rings, vec![-20.0, 0.0, 20.0, 28.0]);
        let before = end.forms_prototype.as_ref().unwrap().inspect();
        for keep in ["positive", "negative", "average"] {
            let error = end.execute("form.prototype.make_symmetric", &json!({"axis":0,"keep":keep})).unwrap_err().to_string();
            assert!(error.contains("not mirrored"), "{keep}: {error}");
        }
        assert_eq!(end.forms_prototype.as_ref().unwrap().inspect(), before);
        let mut refined = Session::default();
        refined.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let error = refined.execute("form.prototype.make_symmetric", &json!({"axis":0})).unwrap_err().to_string();
        assert!(error.contains("unrefined"), "{error}");
    }

    /// `p` turned by `degrees` about the Z axis, written out.
    fn turned_about_z(p: solidcraft_kernel::api::record::Vec3, degrees: f64) -> solidcraft_kernel::api::record::Vec3 {
        let (sin, cos) = cad_geom::det::sin_cos(degrees.to_radians());
        solidcraft_kernel::api::record::Vec3::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos, p.z)
    }
    /// Index of the point nearest `q`, by brute force.
    fn nearest_point(points: &[solidcraft_kernel::api::record::Vec3], q: solidcraft_kernel::api::record::Vec3) -> usize {
        (0..points.len()).min_by(|&a, &b| points[a].dist(q).total_cmp(&points[b].dist(q))).unwrap()
    }

    #[test]
    fn make_circular_repeats_a_pulled_sector_and_turned_copies_follow_edits_scale_undo_and_reopen() {
        use solidcraft_kernel::api::record::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1}))
            .unwrap();
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let points = original.cage.points.clone();
        let angle = |p: Vec3| cad_geom::det::atan2(p.y, p.x).to_degrees();
        // Pull the sector at 90 degrees out and up.
        let pulled: Vec<usize> = (0..points.len()).filter(|&i| (angle(points[i]) - 90.0).abs() < 1e-6).collect();
        assert_eq!(pulled.len(), 6);
        let positions: Vec<_> = pulled.iter().map(|&i| [points[i].x + 3.0, points[i].y + 7.0, points[i].z + 2.0]).collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":pulled,"positions":positions})).unwrap();
        let asymmetric = s.forms_prototype.as_ref().unwrap().definition();
        let kept = (0..points.len()).find(|&i| points[i].x > 15.0 && points[i].y.abs() < 1e-9).unwrap();
        let reply =
            s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8,"keep":"sector","sector_point":kept,"tolerance":0.001})).unwrap();
        assert!(reply["symmetry"].is_null());
        assert!(reply.get("symmetry_plane").is_none_or(Value::is_null));
        assert_eq!(reply["symmetry_axis"], json!({"origin":[0.0,0.0,0.0],"dir":[0.0,0.0,1.0],"sectors":8}));
        assert_eq!(reply["make_circular"]["groups"].as_u64(), Some(6));
        assert_eq!(reply["make_circular"]["fixed"].as_u64(), Some(0));
        assert_eq!(reply["make_circular"]["moved"].as_u64(), Some(6));
        assert_eq!(reply["make_circular"]["mismatched"].as_u64(), Some(12));
        let f = s.forms_prototype.as_ref().unwrap();
        for (a, b) in f.cage.points.iter().zip(&points) {
            assert!(a.dist(*b) < 1e-9, "{a:?} {b:?}");
        }
        let symmetry = f.symmetry.clone().unwrap();
        let expected: Vec<usize> = points.iter().map(|&p| nearest_point(&points, turned_about_z(p, 45.0))).collect();
        assert_eq!(symmetry.partners, expected);
        // Moving one point moves its seven copies, each turned with it.
        let target = points[kept] + Vec3::new(2.0, 1.0, -3.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[kept],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        for k in 0..8_u32 {
            let copy = nearest_point(&points, turned_about_z(points[kept], 45.0 * f64::from(k)));
            assert!(f.cage.points[copy].dist(turned_about_z(target, 45.0 * f64::from(k))) < 1e-9, "{k}");
        }
        let surface = f.surface.vertices[kept] + Vec3::new(0.0, 0.0, 1.5);
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[kept],"positions":[[surface.x,surface.y,surface.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.surface.vertices[kept].dist(surface) < 1e-8);
        let opposite = nearest_point(&points, turned_about_z(points[kept], 180.0));
        assert!(f.surface.vertices[opposite].dist(turned_about_z(surface, 180.0)) < 1e-8);
        symmetry.validate_reflection(&f.cage).unwrap();
        // A uniform scale keeps the copies; stretching across the axis is refused.
        let all: Vec<usize> = (0..f.cage.points.len()).collect();
        let scaled: Vec<_> = f.control_positions().iter().map(|p| [p.x * 1.5, p.y * 1.5, p.z * 1.5]).collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":scaled})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let scaled_symmetry = f.symmetry.clone().unwrap();
        assert_eq!(scaled_symmetry.circular, symmetry.circular);
        scaled_symmetry.validate_reflection(&f.cage).unwrap();
        let before = f.inspect();
        let stretched: Vec<_> = f.control_positions().iter().map(|p| [p.x * 2.0, p.y, p.z]).collect();
        let error = s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":stretched})).unwrap_err().to_string();
        assert!(error.contains("circular"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        for _ in 0..3 {
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry, Some(symmetry.clone()));
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), asymmetric);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let made = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(made.symmetry, Some(symmetry.clone()));
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none(), "{:?}", s.model.result(feature).unwrap().error);
        // Read as a saved design is, which holds the record to its cage: nothing is turned off.
        let restored = crate::doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert!(restored.load_warnings.is_empty(), "{:?}", restored.load_warnings);
        assert_eq!(restored.feature(feature).unwrap(), s.doc.feature(feature).unwrap());
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry, Some(symmetry));
        assert_eq!(f.cage, made.cage);
    }

    /// A cube of 20 mm repeating twice about its Z axis, saved with every control as its own
    /// partner, which no command writes: the corner at (10, 10, 10) lies 14 mm from the axis, and
    /// that record would send it, moved by 1 mm in x, onto the axis at (0, 0, 10). Opened, the
    /// corner goes where it is sent, alone. Nor does the editor take the record from anywhere else.
    #[test]
    fn a_saved_circular_symmetry_with_a_corner_off_the_axis_as_its_own_partner_is_not_taken() {
        use crate::doc::{Document, FeatureKind};
        use solidcraft_kernel::api::record::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":1})).unwrap();
        s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":2})).unwrap();
        let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let mut document = s.doc.as_ref().clone();
        let FeatureKind::Form { definition, .. } = &mut document.feature_mut(feature).unwrap().kind else { panic!("expected the Form") };
        definition.symmetry.as_mut().unwrap().partners = (0..8).collect();
        let forged = definition.as_ref().clone();
        let mut reopened = Session::new(Document::from_json(&document.to_json()).unwrap());
        reopened.refresh();
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        let corner = forged.cage.points.iter().position(|&p| p.dist(Vec3::new(10.0, 10.0, 10.0)) < 1e-9).unwrap();
        reopened.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[11.0,10.0,10.0]]})).unwrap();
        let mut expected = forged.cage.points.clone();
        expected[corner] = Vec3::new(11.0, 10.0, 10.0);
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().cage.points, expected);
        let Err(refused) = crate::forms_prototype::Form::from_definition(forged, 1, None) else { panic!("taken") };
        assert!(refused.to_string().contains("control positions must repeat around the axis"), "{refused}");
    }

    #[test]
    fn circular_symmetry_drives_creases_extrusion_and_refinement_around_the_axis() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1}))
            .unwrap();
        s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":4})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let partners = f.symmetry.as_ref().unwrap().partners.clone();
        // A crease on one sector's edge lands on all four copies.
        let edge =
            f.cage.edges().unwrap().into_iter().find(|e| e.iter().all(|&v| f.cage.points[v].x > 15.0 && f.cage.points[v].y.abs() < 1e-9)).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":2.0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry.as_ref().unwrap().partners, partners);
        assert_eq!(f.cage.edge_creases.len(), 4);
        // An outer wall face extrudes with its three turned copies.
        let face = f
            .logical
            .faces
            .iter()
            .position(|face| {
                face.iter().all(|&v| {
                    f.cage.points[v].x > 13.0
                        && f.cage.points[v].y > -1e-9
                        && f.cage.points[v].dist(solidcraft_kernel::api::record::Vec3::new(0.0, 0.0, f.cage.points[v].z)) > 19.0
                })
            })
            .unwrap();
        let before = f.cage.points.len();
        s.execute("form.prototype.extrude_drag", &json!({"faces":[face],"displacement":[3,0,0],"checkpoint":true})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.as_ref().unwrap();
        assert!(symmetry.circular.is_some());
        symmetry.validate_reflection(&f.cage).unwrap();
        assert_eq!(f.cage.points.len(), before + 4 * 4);
        // Refining one face refines its turned copies.
        let face = f
            .logical
            .faces
            .iter()
            .position(|face| {
                !face.is_empty() && face.iter().all(|&v| f.cage.points[v].y > 1.0 && f.cage.points[v].x.abs() < 15.0 && f.cage.points[v].z > 1.0)
            })
            .unwrap();
        let leaves = f.hierarchy.as_ref().unwrap().leaves.iter().filter(|leaf| leaf.active).count();
        s.execute("form.prototype.refine", &json!({"faces":[face],"counts":[2,1]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.as_ref().unwrap();
        assert!(symmetry.circular.is_some());
        symmetry.validate_reflection(&f.cage).unwrap();
        assert_eq!(f.hierarchy.as_ref().unwrap().leaves.iter().filter(|leaf| leaf.active).count(), leaves + 4);
    }

    /// A refusal names the command, the parameter and the value it did not take, and what it takes.
    /// A sector count of 1 or 65 said the "axis" needs "2 to 64 sectors" (an axis problem, with no
    /// value), an unknown topology tool or Finish operation did not say which one it was.
    #[test]
    fn make_circular_topology_and_finish_refusals_name_the_parameter_and_the_value() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":0})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let mut wrong = Vec::new();
        for sectors in [0, 1, 65, 1_000_000_000] {
            let error = s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":sectors})).unwrap_err().to_string();
            let want = format!("invalid parameters for `form.prototype.make_circular`: `sectors` must be a whole number from 2 to 64, not {sectors}");
            if error != want {
                wrong.push(format!("sectors {sectors}: {error}"));
            }
        }
        let error = s.execute("form.prototype.topology", &json!({"tool":"Extrude_Faces","faces":[0]})).unwrap_err().to_string();
        if !error.starts_with("invalid parameters for `form.prototype.topology`: `tool` `Extrude_Faces` is not one of extrude_faces, ")
            || !error.contains(", add_face, ")
        {
            wrong.push(format!("tool: {error}"));
        }
        let error = s.execute("form.prototype.commit", &json!({"operation":"nope"})).unwrap_err().to_string();
        if error != "invalid parameters for `form.prototype.commit`: `operation` `nope` is not new, join, cut, intersect or new_component" {
            wrong.push(format!("operation: {error}"));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert!(s.doc.features.is_empty());
    }

    #[test]
    fn circular_poles_slide_along_the_axis_and_misfitting_counts_are_refused() {
        use solidcraft_kernel::api::record::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"sphere","dimensions":[40,40,40],"segments":[1,1,1],"levels":1})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        // The layout repeats 2 and 4 times; 3 and 8 are refused and name the counts that fit.
        for sectors in [3, 8] {
            let error = s.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":sectors})).unwrap_err().to_string();
            assert!(error.contains(&format!("does not repeat {sectors} times")) && error.contains("it repeats 2 or 4 times"), "{error}");
        }
        for params in [
            json!({"sectors":4}),
            json!({"axis":2,"line":"Z","sectors":4}),
            json!({"axis":2,"sectors":1}),
            json!({"axis":2,"sectors":4,"keep":"sector"}),
        ] {
            assert!(s.execute("form.prototype.make_circular", &params).is_err(), "{params}");
        }
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        s.execute("form.prototype.make_circular", &json!({"line":{"origin":[0,0,0],"dir":[0,0,2]},"sectors":4})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let north = f.cage.points.iter().position(|p| p.z > 19.0).unwrap();
        assert_eq!(f.symmetry.as_ref().unwrap().partners[north], north);
        // A pole dragged sideways and up moves only up, along the axis.
        let p = f.cage.points[north];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[north],"positions":[[p.x + 6.0,p.y - 4.0,p.z + 9.0]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[north], Vec3::new(0.0, 0.0, 29.0));
        f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();
        // Symmetry off and back to a mirror is the existing row.
        s.execute("form.prototype.symmetry", &json!({"axis":null})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().symmetry.is_none());
        // A tool preview applies as one edit.
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = s.execute("form.prototype.tool.preview", &json!({"make_circular":{"axis":2,"sectors":4}})).unwrap();
        assert_eq!(preview["symmetry_axis"]["sectors"].as_u64(), Some(4));
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().symmetry.as_ref().unwrap().circular.is_some());
        // Refined Forms are refused.
        let mut refined = Session::default();
        refined.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let error = refined.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":4})).unwrap_err().to_string();
        assert!(error.contains("unrefined"), "{error}");
    }

    #[test]
    fn make_circular_reads_axes_of_a_moved_component_where_they_are_shown() {
        use solidcraft_kernel::api::record::Vec3;
        let setup = || {
            let mut s = Session::default();
            let created = s.execute("component.create", &json!({"name":"Placed Form","grounded":false})).unwrap();
            let component = created["component"].as_u64().unwrap();
            // A shaft on the component's Z axis, made before the component moves.
            s.execute("solid.cylinder", &json!({"diameter":4,"height":80,"base":[0,0,-40],"body_name":"Shaft","operation":"new"})).unwrap();
            s.execute("construct.axis.through_cylinder", &json!({"face":{"face":[2,0,10]},"name":"Spindle"})).unwrap();
            s.execute("occurrence.move", &json!({"occurrence":created["occurrence"],"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true}))
                .unwrap();
            let frame = s.doc.component_transform(component);
            s.execute("form.prototype.create", &json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1}))
                .unwrap();
            let local = s.forms_prototype.as_ref().unwrap().cage.clone();
            s.execute("form.prototype.transform", &json!({"matrix":frame})).unwrap();
            // The component's sector at 90 degrees pulled out along the component's X.
            let pulled: Vec<usize> = (0..local.points.len()).filter(|&i| local.points[i].x.abs() < 1e-9 && local.points[i].y > 1.0).collect();
            assert_eq!(pulled.len(), 6);
            let positions: Vec<_> = pulled
                .iter()
                .map(|&i| {
                    let p = crate::doc::apply_point(&frame, local.points[i] + Vec3::new(3.0, 0.0, 0.0));
                    [p.x, p.y, p.z]
                })
                .collect();
            s.execute("form.prototype.set_vertices", &json!({"vertices":pulled,"positions":positions})).unwrap();
            let kept = (0..local.points.len()).find(|&i| local.points[i].x > 15.0 && local.points[i].y.abs() < 1e-9).unwrap();
            (s, frame, local, kept)
        };
        let (_, frame, ..) = setup();
        let origin = crate::doc::apply_point(&frame, Vec3::ZERO);
        let direction = crate::doc::apply_vector(&frame, Vec3::Z);
        // A point on the shaft's round face where the component shows it.
        let on_shaft = crate::doc::apply_point(&frame, Vec3::new(2.0, 0.0, 10.0));
        // The Form's own Z axis, the component's Z axis by name, the same line in world coordinates,
        // the shaft's round face, and a construction axis of the component.
        for axis in [
            json!({"axis":2}),
            json!({"line":"Z"}),
            json!({"line":{"origin":[origin.x,origin.y,origin.z],"dir":[direction.x,direction.y,direction.z]}}),
            // The component's origin, moved by (80, 20, 5) mm, as length expressions.
            json!({"line":{"origin":["8 cm","20 mm","0.5 cm"],"dir":[0,0,1]}}),
            json!({"line":{"face":[on_shaft.x,on_shaft.y,on_shaft.z]}}),
            json!({"line":"Spindle"}),
        ] {
            let (mut s, frame, local, kept) = setup();
            let mut params = axis.clone();
            params["sectors"] = json!(8);
            params["keep"] = json!("sector");
            params["sector_point"] = json!(kept);
            let reply = s.execute("form.prototype.make_circular", &params).unwrap_or_else(|e| panic!("{axis}: {e}"));
            assert_eq!(reply["make_circular"]["moved"].as_u64(), Some(6), "{axis}");
            let f = s.forms_prototype.as_ref().unwrap();
            let circular = f.symmetry.as_ref().unwrap().circular.unwrap();
            // In the Form's own frame the axis is its Z axis, either way along it.
            assert!(circular.point.len() < 1e-9 && circular.direction.z.abs() > 1.0 - 1e-12, "{axis}: {circular:?}");
            for (p, q) in f.control_positions().iter().zip(&local.points) {
                assert!(p.dist(crate::doc::apply_point(&frame, *q)) < 1e-9, "{axis}: {p:?} {q:?}");
            }
        }
    }

    #[test]
    fn make_symmetric_about_an_offset_plane_keeps_its_partners_through_topology_tools() {
        use solidcraft_kernel::api::record::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,30,30],"segments":[2,2,2],"levels":1})).unwrap();
        let reply = s.execute("form.prototype.make_symmetric", &json!({"plane":{"origin":[5,0,0],"normal":[1,0,0]}})).unwrap();
        // x = 5 has the YZ normal but is not the Form's YZ plane.
        assert!(reply["symmetry"].is_null());
        assert_eq!(reply["symmetry_plane"], json!({"origin":[5.0,0.0,0.0],"normal":[1.0,0.0,0.0]}));
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.clone().unwrap();
        assert_eq!((symmetry.axis, symmetry.origin, symmetry.normal), (0, 5.0, None));
        // The +X side is kept: the rings at x = 30, 0 and -30 go to 30, 5 and -20.
        let mut rings: Vec<f64> = f.cage.points.iter().map(|p| p.x).collect();
        rings.sort_by(f64::total_cmp);
        rings.dedup();
        assert_eq!(rings, vec![-20.0, 5.0, 30.0]);
        // Base topology tools find the partners again about x = 5.
        let edge = f.cage.edges().unwrap().into_iter().find(|e| e.iter().all(|&v| f.cage.points[v].x > 10.0)).unwrap();
        let reply = s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":2.0})).unwrap();
        assert!(reply["symmetry"].is_null());
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.symmetry.as_ref(), Some(&symmetry));
        assert_eq!(f.cage.edge_creases.len(), 2);
        let along_y = f
            .cage
            .edges()
            .unwrap()
            .into_iter()
            .find(|&[a, b]| {
                let (p, q) = (f.cage.points[a], f.cage.points[b]);
                p.x == q.x && p.z == q.z && p.x > 10.0
            })
            .unwrap();
        let before = f.cage.points.len();
        s.execute("form.prototype.insert_loop", &json!({"edge":along_y,"fraction":0.25})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.cage.points.len() > before);
        let after = f.symmetry.as_ref().unwrap();
        assert_eq!((after.axis, after.origin, after.normal), (0, 5.0, None));
        after.validate_reflection(&f.cage).unwrap();
        // A Form placed at y = 10, mirrored about the design's XZ plane: in its own frame the
        // plane lies at y = -10.
        let mut placed = Session::default();
        placed.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,30,30],"segments":[2,2,2],"levels":1})).unwrap();
        let shift = crate::doc::rigid(Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
        placed.execute("form.prototype.transform", &json!({"matrix":shift})).unwrap();
        let reply = placed.execute("form.prototype.make_symmetric", &json!({"plane":"XZ"})).unwrap();
        assert!(reply["symmetry"].is_null());
        let symmetry = placed.forms_prototype.as_ref().unwrap().symmetry.clone().unwrap();
        assert_eq!((symmetry.axis, symmetry.origin, symmetry.normal), (1, -10.0, None));
        let f = placed.forms_prototype.as_ref().unwrap();
        let edge = f.cage.edges().unwrap().into_iter().find(|e| e.iter().all(|&v| f.cage.points[v].y > 1.0)).unwrap();
        placed.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":2.0})).unwrap();
        assert_eq!(placed.forms_prototype.as_ref().unwrap().symmetry.as_ref(), Some(&symmetry));
    }

    #[test]
    fn a_base_loop_off_the_middle_cuts_its_mirror_image_in_the_same_undo_step() {
        let points = |s: &Session| s.forms_prototype.as_ref().unwrap().cage.points.clone();
        // Where the cage edge along X through the +Y +Z corner between `from` and `to` is cut, as x.
        let cuts = |s: &Session, old: usize| {
            let mut x: Vec<f64> = points(s)[old..].iter().filter(|p| p.y > 1.0 && p.z > 1.0).map(|p| p.x).collect();
            x.sort_by(f64::total_cmp);
            x
        };
        let near = |given: Vec<f64>, expected: &[f64]| {
            assert!(given.len() == expected.len() && given.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-9), "{given:?} {expected:?}");
        };
        // The cage reaches further out than the 60 mm box, so the stations are stated from its own corner.
        for (spans, fraction, symmetric) in [(1, 0.3, true), (1, 0.7, true), (1, 0.5, true), (2, 0.3, true), (2, 0.5, true), (1, 0.3, false)] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,30,30],"segments":[spans,1,1],"levels":0})).unwrap();
            if symmetric {
                s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            }
            let f = s.forms_prototype.as_ref().unwrap();
            let old = f.cage.points.clone();
            let outer = old.iter().map(|p| p.x).fold(0.0, f64::max);
            let seed = f.cage.edges().unwrap().into_iter().find(|&[a, b]| {
                let (p, q) = (old[a], old[b]);
                p.x != q.x && p.y > 1.0 && p.z > 1.0 && q.y > 1.0 && q.z > 1.0 && p.x.max(q.x) > 1.0
            });
            let seed = seed.unwrap();
            let before = f.definition();
            let undo = f.inspect()["undo"].as_u64().unwrap();
            let reply = s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":fraction})).unwrap();
            let [low, high] = seed.map(|id| old[id].x);
            let station = low + fraction * (high - low);
            match (symmetric, fraction, spans) {
                (false, ..) | (_, 0.5, 1) => near(cuts(&s, old.len()), &[station]),
                _ => near(cuts(&s, old.len()), &[-station.abs(), station.abs()]),
            }
            assert!(station.abs() < outer);
            // Each ring has four points and four seams.
            let rings = cuts(&s, old.len()).len();
            assert_eq!(points(&s).len(), old.len() + 4 * rings);
            assert_eq!(reply["loop_seams"].as_array().unwrap().len(), 4 * rings);
            let f = s.forms_prototype.as_ref().unwrap();
            assert_eq!(&f.cage.points[..old.len()], old.as_slice());
            assert_eq!(f.symmetry.is_some(), symmetric);
            assert_eq!(f.inspect()["undo"].as_u64().unwrap(), undo + 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            for fraction in [json!(0), json!(1), json!(-0.2), json!(null)] {
                assert!(s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":fraction})).is_err(), "{fraction}");
            }
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }

    #[test]
    fn make_symmetric_reads_planes_and_faces_of_a_moved_component_where_they_are_shown() {
        use solidcraft_kernel::api::record::Vec3;
        let setup = || {
            let mut s = Session::default();
            let created = s.execute("component.create", &json!({"name":"Placed Form","grounded":false})).unwrap();
            let component = created["component"].as_u64().unwrap();
            // A wall whose -X face lies in the component's YZ plane, made before the component moves.
            s.execute("solid.box", &json!({"corner":[0,-50,-50],"length":20,"width":100,"height":100,"body_name":"Wall","operation":"new"})).unwrap();
            s.execute("construct.plane.offset", &json!({"base":"YZ","offset":0,"name":"Middle"})).unwrap();
            s.execute("occurrence.move", &json!({"occurrence":created["occurrence"],"translate":[80,20,5],"angle":90,"axis":[0,0,1],"capture":true}))
                .unwrap();
            let frame = s.doc.component_transform(component);
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,30,30],"segments":[2,2,2],"levels":1})).unwrap();
            let local = s.forms_prototype.as_ref().unwrap().cage.clone();
            s.execute("form.prototype.transform", &json!({"matrix":frame})).unwrap();
            // The component's +X corner pulled 9 mm further along the component's X.
            let corner = local.points.iter().position(|p| p.x > 1.0 && p.y > 1.0 && p.z > 1.0).unwrap();
            let pulled = crate::doc::apply_point(&frame, local.points[corner] + Vec3::new(9.0, 0.0, 0.0));
            s.execute("form.prototype.set_vertices", &json!({"vertices":[corner],"positions":[[pulled.x,pulled.y,pulled.z]]})).unwrap();
            (s, frame, local, corner)
        };
        // Averaged about the component's YZ plane: the corner at x = 30 + 9 and its partner at
        // x = -30 meet at x = ±34.5; nothing else moves.
        let expected = |local: &solidcraft_feature_forms::Cage, corner: usize| {
            let mut points = local.points.clone();
            let partner = points.iter().position(|p| p.x < -1.0 && p.y > 1.0 && p.z > 1.0).unwrap();
            points[corner].x = 34.5;
            points[partner].x = -34.5;
            points
        };
        let (_, frame, ..) = setup();
        let origin = crate::doc::apply_point(&frame, Vec3::ZERO);
        let normal = crate::doc::apply_vector(&frame, Vec3::X);
        let on_wall = crate::doc::apply_point(&frame, Vec3::new(0.0, 10.0, 10.0));
        // By name, as a construction plane of the component, as a face picked where the component
        // shows it (followed, or fixed where it is now), and as the same plane given in world
        // coordinates (which stay as given).
        for plane in [
            json!("YZ"),
            json!("Middle"),
            json!({"face":[on_wall.x,on_wall.y,on_wall.z]}),
            json!({"face":[on_wall.x,on_wall.y,on_wall.z],"fixed":true}),
            json!({"origin":[origin.x,origin.y,origin.z],"normal":[normal.x,normal.y,normal.z]}),
        ] {
            let (mut s, frame, local, corner) = setup();
            let reply = s.execute("form.prototype.make_symmetric", &json!({"plane":plane,"keep":"average"})).unwrap();
            // In the Form's own frame that is its YZ plane.
            assert_eq!(reply["symmetry"].as_u64(), Some(0), "{plane}");
            let f = s.forms_prototype.as_ref().unwrap();
            for (p, q) in f.control_positions().iter().zip(expected(&local, corner)) {
                assert!(p.dist(crate::doc::apply_point(&frame, q)) < 1e-9, "{plane}: {p:?} {q:?}");
            }
        }
    }

    #[test]
    fn mirrored_local_refinement_pulls_deletion_and_base_creases_preserve_symmetry() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"levels":2})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.logical.faces.iter().filter(|f| !f.is_empty()).count(), 26);
        let h = f.hierarchy.as_ref().unwrap();
        let id = *h.controls.iter().find(|(id, level)| **level == 1 && f.cage.points[**id].x > 1.0).unwrap().0;
        let partner = f.symmetry.as_ref().unwrap().partners[id];
        let target = f.surface.vertices[id] + solidcraft_kernel::api::Vec3::new(0.4, 0.2, 0.3);
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[id],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.surface.vertices[id].dist(target) < 1e-8);
        assert!(f.surface.vertices[partner].dist(f.symmetry.as_ref().unwrap().reflect(target)) < 1e-8);
        let before = f.definition();
        let edge = f.hierarchy.as_ref().unwrap().base.edges().unwrap()[0];
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":1.5})).unwrap();
        assert!(!s.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().base.edge_creases.is_empty());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        let f = s.forms_prototype.as_ref().unwrap();
        let face = f.logical.faces.iter().position(|f| !f.is_empty()).unwrap();
        let deleted = f.mirror_face_selection(&[face]).unwrap().len();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[face]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.logical.faces.iter().filter(|f| !f.is_empty()).count(), 26 - deleted);
        let saved = f.definition();
        assert!(crate::forms_prototype::Form::from_definition(saved, 2, None).is_ok());
        let snapshot = f.inspect();
        let local = f.hierarchy.as_ref().unwrap().dissolved_edges.len();
        assert_eq!(local, 0);
        assert!(s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[[id,partner]],"distance":2.0})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), snapshot);
    }

    #[test]
    fn refined_fill_restores_a_placed_mirrored_sculpt_as_one_undoable_cad_solid() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[12,10,8],"segments":[1,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.finish_options", &json!({"tolerance":"0.05 mm"})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":2})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[4,4]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let h = f.hierarchy.as_ref().unwrap();
        let removed: Vec<_> = h
            .leaves
            .iter()
            .enumerate()
            .filter_map(|(id, leaf)| {
                let [_, _, x, y] = leaf.domain;
                (leaf.active && leaf.root == 0 && x <= 8 && y <= 8).then_some(id)
            })
            .collect();
        assert_eq!(removed.len(), 4);
        let centre = h.leaf_corners().unwrap()[removed[0]].unwrap()[2];
        assert_eq!(h.controls.get(&centre), Some(&2));
        let target = f.control_positions()[centre] + Vec3::Z * 0.125;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let transform = crate::doc::rigid(Vec3::new(12.0, -4.0, 9.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.7);
        s.execute("form.prototype.transform", &json!({"matrix":transform})).unwrap();
        let intact = s.forms_prototype.as_ref().unwrap().definition();
        assert!(intact.hierarchy.as_ref().unwrap().details[2].iter().any(|detail| detail.vertex == centre && detail.delta.len() > 0.1));
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":removed})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let hole = f.definition();
        let h = hole.hierarchy.as_ref().unwrap();
        assert!(!h.controls.contains_key(&centre));
        assert_eq!(hole.cage, intact.cage);
        assert_eq!(h.details, intact.hierarchy.as_ref().unwrap().details);
        let rims = crate::doc::forms::match_openings(&hole.cage, Some(h)).unwrap();
        assert_eq!(rims.len(), 2);
        let rim = rims.iter().find(|rim| rim.iter().all(|&v| hole.cage.points[v].z > 0.0)).unwrap();
        assert_eq!(rim.len(), 8);
        let rim_edges: std::collections::BTreeSet<_> =
            rim.iter().copied().zip(rim.iter().copied().cycle().skip(1)).take(rim.len()).map(|(a, b)| (a.min(b), a.max(b))).collect();
        let edge = h
            .layout()
            .unwrap()
            .paths
            .into_iter()
            .find(|(_, path)| path.windows(2).all(|pair| rim_edges.contains(&(pair[0].min(pair[1]), pair[0].max(pair[1])))))
            .unwrap()
            .0;
        let edge = [edge[1], edge[0]];
        let undo = f.inspect()["undo"].as_u64().unwrap();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        for mode in ["single", "minimal", "reduced_star"] {
            assert!(s.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[edge],"fill_mode":mode})).is_err());
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        }
        s.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[edge]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.definition(), intact, "restored leaf IDs, sculpt, mirror and placement are the original source");
        assert_eq!(f.inspect()["undo"].as_u64(), Some(undo + 1));
        let (body, report) = crate::doc::forms::convert(&f.definition(), 0.05).unwrap();
        assert!(report.solid && !body.is_mesh() && !body.is_surface());
        assert!(body.validity().is_empty());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), hole);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), intact);
        let saved = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        assert_eq!(saved.forms_prototype.as_ref().unwrap().definition(), intact);
    }
    #[test]
    fn fresh_refined_cap_preserves_restore_policy_and_commits_one_tool_checkpoint() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0})).unwrap();
        let edge: [usize; 2] = s.forms_prototype.as_ref().unwrap().logical.faces[10][..2].try_into().unwrap();
        let new_cap = json!({"tool":"fill_hole","edges":[edge],"fill_mode":"new_cap","tolerance":0.05});
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[10]})).unwrap();
        let base = s.forms_prototype.as_ref().unwrap().definition();
        assert!(s.execute("form.prototype.topology", &new_cap).unwrap_err().to_string().contains("requires a refined Form"));
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), base);
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let face = before.hierarchy.as_ref().unwrap().leaves.len();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let document = s.doc.clone();
        let automatic = s.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[edge]})).unwrap_err().to_string();
        assert!(automatic.contains("original free boundary") && automatic.contains("New cap"), "{automatic}");
        let invalid = json!({"tool":"fill_hole","edges":[edge,[edge[1],edge[0]]],"fill_mode":"new_cap"});
        for request in [
            invalid.clone(),
            json!({"tool":"fill_hole","vertices":[usize::MAX],"fill_mode":"new_cap"}),
            json!({"tool":"fill_hole","edges":[edge],"faces":[0],"fill_mode":"new_cap"}),
        ] {
            assert!(s.execute("form.prototype.topology", &request).is_err());
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        }

        let mut notched = s.scratch();
        notched.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[1]})).unwrap();
        let notch = notched.forms_prototype.as_ref().unwrap().definition();
        let h = notch.hierarchy.as_ref().unwrap();
        let rings = crate::doc::forms::match_openings(&notch.cage, Some(h)).unwrap();
        let outer = rings.iter().max_by_key(|rim| rim.len()).unwrap();
        let vertex = *outer.iter().find(|id| h.controls.contains_key(id)).unwrap();
        let unchanged = crate::recovery::capture_bytes(&notched).unwrap();
        let error = notched.execute("form.prototype.topology", &json!({"tool":"fill_hole","vertices":[vertex]})).unwrap_err().to_string();
        assert!(error.contains("mix original free edges and deleted material"), "{error}");
        assert!(!error.contains("Choose New cap"));
        assert_eq!(crate::recovery::capture_bytes(&notched).unwrap(), unchanged);

        let mut mirrored = Session::default();
        mirrored.execute("form.prototype.create", &json!({"primitive":"face","segments":[3,3,1],"levels":0})).unwrap();
        mirrored.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        mirrored.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let unchanged = crate::recovery::capture_bytes(&mirrored).unwrap();
        let error = mirrored.execute("form.prototype.topology", &new_cap).unwrap_err().to_string();
        assert!(error.contains("without Match or symmetry"), "{error}");
        assert_eq!(crate::recovery::capture_bytes(&mirrored).unwrap(), unchanged);

        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        assert!(s.execute("form.prototype.tool.preview", &json!({"topology":invalid})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        s.execute("form.prototype.tool.preview", &json!({"topology":new_cap})).unwrap();
        let preview = s.forms_prototype.as_ref().unwrap();
        let authored = preview.definition();
        assert_eq!(authored.cage, before.cage);
        assert_eq!(authored.hierarchy.as_ref().unwrap().quad_cap_face(), Some(face));
        assert_eq!(preview.logical.faces[face].len(), 4);
        assert_eq!(preview.inspect()["undo"], undo + 1);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(s.doc.as_ref(), document.as_ref());

        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"topology":new_cap})).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), authored);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
        assert_eq!(s.doc.as_ref(), document.as_ref());
        let accepted = crate::recovery::capture_bytes(&s).unwrap();
        for (command, request) in [
            ("form.prototype.topology", json!({"tool":"delete_faces","faces":[face,1]})),
            ("form.prototype.topology", json!({"tool":"bridge","edges":[edge]})),
            ("form.prototype.symmetry", json!({"axis":0})),
            ("form.prototype.extrude_drag", json!({"faces":[face],"displacement":[0,0,1]})),
        ] {
            assert!(s.execute(command, &request).is_err(), "{command}");
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), accepted, "{command}");
        }
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), authored);
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none());
        reopened.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), authored);
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().logical.faces[face].len(), 4);

        let old_name = format!("F{id}:FormPatch{}", face + 1);
        let old = reopened.model.state();
        let cap_index = crate::doc::naming::face_names(&old.bodies[0]).iter().position(|name| name == &old_name).unwrap();
        assert!(crate::doc::naming::named_face_point(&old, None, &old_name).is_ok());
        let ordinal = format!("F{id}:FormPiece{}", cap_index + 1);
        assert!(crate::doc::naming::named_face_point(&old, None, &ordinal).is_err());
        let snapshot = crate::recovery::capture_bytes(&reopened).unwrap();
        let undo = reopened.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        for invalid in [
            json!({"tool":"delete_faces","faces":[face,1],"tolerance":0.05}),
            json!({"tool":"delete_faces","faces":[face],"edges":[edge],"tolerance":0.05}),
            json!({"tool":"delete_faces","faces":[face],"tolerance":0.0}),
        ] {
            assert!(reopened.execute("form.prototype.topology", &invalid).is_err());
            assert_eq!(crate::recovery::capture_bytes(&reopened).unwrap(), snapshot);
        }
        let delete = json!({"tool":"delete_faces","faces":[face],"tolerance":0.05});
        reopened.execute("form.prototype.topology", &delete).unwrap();
        let form = reopened.forms_prototype.as_ref().unwrap();
        let removed = form.definition();
        let hierarchy = removed.hierarchy.as_ref().unwrap();
        assert_eq!(hierarchy.quad_cap_face(), None);
        assert!(hierarchy.has_quad_cap_history());
        assert_eq!(form.inspect()["undo"], undo + 1);
        assert!(form.logical.faces[face].is_empty());
        assert_eq!(removed.cage, authored.cage);
        assert_eq!(removed.placement, authored.placement);
        assert_eq!(hierarchy.controls, authored.hierarchy.as_ref().unwrap().controls);
        assert_eq!(hierarchy.details, authored.hierarchy.as_ref().unwrap().details);
        let (_, old_rim) = authored.hierarchy.as_ref().unwrap().validated_quad_cap().unwrap().unwrap();
        assert_eq!(hierarchy.quad_cap_rim(&[edge], &[]).unwrap(), old_rim);
        assert!(reopened.execute("form.prototype.topology", &delete).is_err());
        assert!(reopened.execute("form.prototype.topology", &json!({"tool":"bridge","edges":[edge]})).is_err());
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), removed);
        reopened.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), authored);
        reopened.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), removed);
        assert_eq!(reopened.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"], id);
        let opened_skin = reopened.model.state();
        assert!(opened_skin.bodies[0].body.is_surface());
        assert!(crate::doc::naming::named_face_point(&opened_skin, None, &old_name).is_err());

        let bytes = solidcraft_io::write_design(reopened.doc.as_ref()).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&bytes).unwrap());
        reopened.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), removed);
        reopened.execute("form.prototype.refine", &json!({"faces":[3],"counts":[4,4]})).unwrap();
        let next = reopened.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().leaves.len();
        assert!(next > face + 1);
        reopened.execute("form.prototype.topology", &new_cap).unwrap();
        let form = reopened.forms_prototype.as_ref().unwrap();
        assert_eq!(form.hierarchy.as_ref().unwrap().quad_cap_face(), Some(next));
        assert!(form.logical.faces[face].is_empty());
        assert_eq!(form.logical.faces[next].len(), 4);
        assert_eq!(reopened.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"], id);
        let recapped = reopened.model.state();
        assert!(crate::doc::naming::named_face_point(&recapped, None, &old_name).is_err());
        assert!(crate::doc::naming::named_face_point(&recapped, None, &format!("F{id}:FormPatch{}", next + 1)).is_ok());
    }

    #[test]
    fn refined_erase_and_fill_previews_a_new_owned_cap_and_applies_one_checkpoint() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[10],"counts":[2,2]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let hierarchy = before.hierarchy.as_ref().unwrap();
        let faces: Vec<_> = hierarchy.leaves.iter().enumerate().filter_map(|(id, leaf)| (leaf.active && leaf.root == 10).then_some(id)).collect();
        assert_eq!(faces.len(), 4);
        let cap = hierarchy.leaves.len();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let original = s.doc.clone();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        for invalid in [
            json!({"tool":"erase_and_fill","faces":[0],"tolerance":0.05}),
            json!({"tool":"erase_and_fill","faces":faces,"vertices":[0],"tolerance":0.05}),
            json!({"tool":"erase_and_fill","faces":faces,"tolerance":1.1}),
        ] {
            assert!(s.execute("form.prototype.topology", &invalid).is_err());
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        }
        let request = json!({"topology":{"tool":"erase_and_fill","faces":faces,"tolerance":0.05}});
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &request).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let replacement = form.definition();
        assert_eq!(replacement.cage, before.cage);
        assert_eq!(replacement.hierarchy.as_ref().unwrap().quad_cap_face(), Some(cap));
        assert_eq!(form.logical.faces[cap].len(), 4);
        assert!(faces.iter().all(|&id| form.logical.faces[id].is_empty()));
        assert_eq!(form.inspect()["undo"], undo + 1);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(s.doc.as_ref(), original.as_ref());

        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &request).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), replacement);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
        assert_eq!(s.doc.as_ref(), original.as_ref());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), replacement);
        let restored = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
        assert_eq!(restored.forms_prototype.as_ref().unwrap().definition(), replacement);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn a_hierarchical_crease_preserves_the_exact_ridge_in_cad_and_undo() {
        use solidcraft_feature_forms::{hierarchy::Hierarchy, primitives::Parameters};
        use std::collections::BTreeSet;

        let parameters = Parameters { kind: "face".into(), dimensions: [20.0, 20.0, 1.0], segments: [1; 3], ..Default::default() };
        let mut h = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap();
        let mut roof = h.evaluate().unwrap();
        for point in &mut roof.points {
            point.z = 8.0 - 0.8 * point.x.abs();
        }
        h = h.with_evaluator(&roof).unwrap();
        let layout = h.layout().unwrap();
        let (seam, path) = layout.paths.iter().find(|(_, p)| p.iter().all(|&v| roof.points[v].x == 0.0)).unwrap();
        assert_eq!(path.len(), 3);
        assert!(!h.controls.contains_key(&path[1]), "the evaluator midpoint is not a selectable point");
        let before = crate::doc::forms::Definition {
            cage: h.evaluate().unwrap(),
            hierarchy: Some(h.clone()),
            parameters,
            imported: None,
            matching: None,
            pipe: None,
            placement: Default::default(),
            profile: None,
            symmetry: None,
            frozen: Default::default(),
            result: None,
        };
        let mut s = Session {
            forms_prototype: Some(Box::new(crate::forms_prototype::Form::from_definition(before.clone(), 1, None).unwrap())),
            ..Default::default()
        };
        assert!(s.forms_prototype.as_ref().unwrap().surface.vertices[path[1]].z < 8.0);
        let sharp = json!({"tool":"crease","edges":[seam],"distance":10});
        let applied = s.execute("form.prototype.topology", &sharp).unwrap();
        assert_eq!(applied["undo"], 1);
        let after = s.forms_prototype.as_ref().unwrap().definition();
        let hierarchy = after.hierarchy.as_ref().unwrap();
        assert_eq!(hierarchy.base, h.base);
        assert_eq!(hierarchy.details, h.details);
        assert_eq!(hierarchy.leaves, h.leaves);
        assert_eq!(hierarchy.controls, h.controls);
        assert_eq!(hierarchy.layout().unwrap().faces, layout.faces);
        assert_eq!(after.cage.faces, before.cage.faces);
        assert_eq!(after.cage.points, before.cage.points);
        let expected: BTreeSet<_> = path.windows(2).map(|p| [p[0].min(p[1]), p[0].max(p[1])]).collect();
        assert_eq!(after.cage.edge_creases.iter().map(|c| c.edge).collect::<BTreeSet<_>>(), expected);
        assert!(after.cage.edge_creases.iter().all(|c| c.sharpness == 10.0));
        assert_eq!(s.execute("form.prototype.topology", &sharp).unwrap()["undo"], 1);
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let error = s.execute("form.prototype.topology", &json!({"tool":"uncrease","vertices":[path[1]]})).unwrap_err();
        assert!(error.to_string().contains("active logical point"), "{error}");
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);

        assert!(hierarchy.fit_root_patches(0.01).unwrap_err().to_string().contains("local sharpness"));
        let (body, report) = crate::doc::forms::convert(&after, 0.01).unwrap();
        assert!(body.is_surface() && !body.is_mesh());
        assert!(!report.trimmed_roots);
        assert_eq!(report.patch_roots.iter().copied().collect::<BTreeSet<_>>(), BTreeSet::from([1, 2]));
        let native: Vec<_> = body
            .record()
            .edges
            .iter()
            .enumerate()
            .filter_map(|(id, edge)| {
                let [a, b] = edge.uses.as_slice() else { return None };
                (report.patch_roots[a.face as usize] != report.patch_roots[b.face as usize]).then_some(id)
            })
            .collect();
        assert!(!native.is_empty(), "the ridge must be a shared native edge between the two logical faces");
        for edge in crate::kernel::edge_geometry(&body, &native).unwrap() {
            for t in [0.0, 0.5, 1.0] {
                let (point, tangent) = edge.at(t).unwrap();
                assert!(point.x.abs() < 1e-7 && (point.z - 8.0).abs() < 1e-7);
                assert!(tangent.x.abs() < 1e-7 && tangent.z.abs() < 1e-7);
            }
        }

        assert_eq!(s.execute("form.prototype.topology", &json!({"tool":"uncrease","edges":[seam]})).unwrap()["undo"], 2);
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn hierarchical_crease_mirrors_evaluator_segments_and_active_points() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[30,20,1],"segments":[3,1,1],"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let h = before.hierarchy.as_ref().unwrap();
        let layout = h.layout().unwrap();
        let (seam, path) = layout.paths.iter().find(|(_, p)| p.iter().all(|&v| (before.cage.points[v].x + 10.0).abs() < 1e-10)).unwrap();
        assert_eq!(path.len(), 3);
        let point = seam[0];
        let partners = &before.symmetry.as_ref().unwrap().partners;
        assert_ne!(partners[point], point);
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[seam],"vertices":[point],"distance":2.5})).unwrap();
        let after = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(after.symmetry, before.symmetry);
        after.symmetry.as_ref().unwrap().validate_reflection(&after.cage).unwrap();
        assert_eq!(after.cage.edge_creases.len(), 4);
        assert_eq!(after.cage.vertex_creases.len(), 2);
        assert!(after.cage.edge_creases.iter().all(|c| c.sharpness == 2.5));
        assert!(after.cage.vertex_creases.iter().all(|c| c.sharpness == 2.5));
        s.execute("form.prototype.topology", &json!({"tool":"uncrease","edges":[seam],"vertices":[point]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
    }

    #[test]
    fn hierarchical_crease_refuses_match_without_changing_source_or_history() {
        let (mut s, _, _) = matched_extrusion_case(1, true);
        let form = s.forms_prototype.as_ref().unwrap();
        let h = form.hierarchy.as_ref().unwrap();
        let (edge, _) = h.layout().unwrap().paths.into_iter().find(|(e, _)| e.iter().any(|&v| v >= h.base.points.len())).unwrap();
        let before = form.inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let error = s.execute("form.prototype.topology", &json!({"tool":"crease","edges":[edge],"distance":3})).unwrap_err();
        assert!(error.to_string().contains("detach Match"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
    }

    #[test]
    fn logical_topology_keeps_the_evaluator_and_is_one_atomic_history_step() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        let edge = before.cage.edges().unwrap()[0];
        s.execute("form.prototype.topology", &json!({"tool":"dissolve","edges":[edge]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage, before.cage);
        assert_eq!(f.logical.faces.iter().filter(|f| !f.is_empty()).count(), 23);
        assert_eq!(f.inspect()["undo"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,1]})).unwrap();
        let refined = s.forms_prototype.as_ref().unwrap().definition();
        let triangles = s.forms_prototype.as_ref().unwrap().surface.mesh.triangles.len();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[24]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage, refined.cage);
        assert!(f.surface.mesh.triangles.len() < triangles);
        let after = f.inspect();
        assert!(s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[usize::MAX]})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), after);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), refined);
    }

    /// The cage edges whose two ends both lie at `x`.
    fn edges_at_x(s: &Session, x: f64) -> Vec<[usize; 2]> {
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        cage.edges().unwrap().into_iter().filter(|e| e.iter().all(|&v| cage.points[v].x == x)).collect()
    }
    #[test]
    fn delete_edges_takes_the_mirrored_loop_too_and_is_one_undo_step() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(source.cage.points.len(), 20);
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let mut mixed = s.scratch();
        // One side's loop: its mirror image at x = +10 goes with it.
        let left = edges_at_x(&s, -10.0);
        assert_eq!(left.len(), 4);
        s.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":left})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let kept: Vec<_> = source.cage.points.iter().copied().filter(|p| p.x.abs() != 10.0).collect();
        assert_eq!(f.cage.points, kept);
        assert_eq!(f.cage.faces.len(), 10);
        let symmetry = f.symmetry.as_ref().expect("symmetry stays on");
        symmetry.validate_reflection(&f.cage).unwrap();
        assert_eq!(f.inspect()["undo"], undo + 1);
        let once = f.definition();
        let points: Vec<_> = (0..source.cage.points.len()).filter(|&v| source.cage.points[v].x == -10.0).collect();
        // The same loop picked as edges and as points: each edge goes once.
        mixed.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":left,"vertices":points})).unwrap();
        assert_eq!(mixed.forms_prototype.as_ref().unwrap().definition(), once);
        // The loop on the mirror plane is its own image: four points go.
        let middle = edges_at_x(&s, 0.0);
        s.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":middle})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points, source.cage.points.iter().copied().filter(|p| p.x.abs() == 20.0).collect::<Vec<_>>());
        assert_eq!(f.cage.faces.len(), 6);
        f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();
        assert_eq!(f.inspect()["undo"], undo + 2);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), once);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), once);
        // With the middle loop gone, the loop at x = -10 and its image at x = +10 are neighbours. Delete
        // Points on one of them takes both loops, not the edges between them.
        let mut neighbours = Session::default();
        neighbours.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        neighbours.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        neighbours.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":edges_at_x(&neighbours, 0.0)})).unwrap();
        let cage = &neighbours.forms_prototype.as_ref().unwrap().cage;
        let left: Vec<_> = (0..cage.points.len()).filter(|&v| cage.points[v].x == -10.0).collect();
        assert_eq!(left.len(), 4);
        neighbours.execute("form.prototype.topology", &json!({"tool":"delete_edges","vertices":left})).unwrap();
        let f = neighbours.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points, source.cage.points.iter().copied().filter(|p| p.x.abs() == 20.0).collect::<Vec<_>>());
        assert_eq!(f.cage.faces.len(), 6);
        f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();
    }
    /// The faces whose points all lie where `on` says.
    fn faces_where(s: &Session, on: impl Fn(solidcraft_kernel::api::Vec3) -> bool) -> Vec<usize> {
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        (0..cage.faces.len()).filter(|&id| cage.faces[id].iter().all(|&v| on(cage.points[v]))).collect()
    }
    fn point_at(s: &Session, x: f64, y: f64, z: f64) -> usize {
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        let at = solidcraft_kernel::api::Vec3::new(x, y, z);
        cage.points.iter().position(|p| p.dist(at) < 1e-9).unwrap_or_else(|| panic!("no point at {x}, {y}, {z}"))
    }
    /// Symmetry is on, and every point's partner lies where the symmetry puts it, to 1e-9 mm.
    fn assert_symmetric(s: &Session) {
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.as_ref().expect("symmetry stays on");
        symmetry.validate_reflection(&f.cage).unwrap();
        for (i, &j) in symmetry.partners.iter().enumerate() {
            assert!(symmetry.reflect(f.cage.points[i]).dist(f.cage.points[j]) < 1e-9, "points {i} and {j}");
        }
    }
    /// Undo gives back `before`, Redo the Form as it is. The unfinished Form comes back from its
    /// recovery draft, and the finished one from a saved design, as the same Form with its symmetry.
    fn assert_one_step_and_saved(s: &mut Session, before: &crate::doc::forms::Definition, undo: u64) {
        let after = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(&s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        let recovered = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(s).unwrap(), None).unwrap();
        assert_eq!(recovered.forms_prototype.as_ref().unwrap().definition(), after);
        assert_symmetric(&recovered);
        let mut finished = s.scratch();
        let feature = finished.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(finished.model.result(feature).unwrap().error.is_none());
        let saved = solidcraft_io::write_design(finished.doc.as_ref()).unwrap();
        let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
        reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), after);
        assert_symmetric(&reopened);
    }
    /// A 60 x 20 x 30 mm box of 6 x 1 x 3 segments with symmetry about `axis`: 56 points, 54 faces.
    /// Each opening is the face at x..x + 10 in the middle row (z = -5..5) of the front (y = -10) or
    /// the back (y = 10), taken out with the symmetry on. No such face touches an edge of the box.
    fn box_with_openings(axis: usize, openings: &[(f64, f64)]) -> Session {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,20,30],"segments":[6,1,3],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":axis})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.points.len(), 56);
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.faces.len(), 54);
        for &(x, y) in openings {
            let faces = faces_where(&s, |p| (p.y - y).abs() < 1e-9 && (x - 1e-9..=x + 10.0 + 1e-9).contains(&p.x) && p.z.abs() < 5.0 + 1e-9);
            assert_eq!(faces.len(), 1);
            s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
        }
        s
    }
    /// The edges that run straight through the box from front to back at these x and z = -5 or 5.
    fn through(s: &Session, xs: &[f64]) -> bool {
        let edges: std::collections::BTreeSet<_> = s.forms_prototype.as_ref().unwrap().cage.edges().unwrap().into_iter().collect();
        xs.iter().all(|&x| {
            [-5.0, 5.0].iter().all(|&z| {
                let (front, back) = (point_at(s, x, -10.0, z), point_at(s, x, 10.0, z));
                edges.contains(&[front.min(back), front.max(back)])
            })
        })
    }
    /// Mirror about YZ. Taking out the front and the back face at x = 10..20 takes out their images
    /// at x = -20..-10 too: four openings of four edges, 50 faces. Bridge between the right two
    /// builds the tunnel of four faces through the box, and its image on the left: 58 faces, the 56
    /// points as they were, and no opening left. From the front right to the back left the tunnel
    /// and its image would pass through the mirror plane in the same place: refused.
    #[test]
    fn bridge_with_symmetry_bridges_the_mirrored_boundaries_too() {
        let mut s = box_with_openings(0, &[(10.0, -10.0), (10.0, 10.0)]);
        let holes = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((holes.cage.faces.len(), holes.cage.boundary_loops().unwrap().len()), (50, 4));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let across = [point_at(&s, 10.0, -10.0, -5.0), point_at(&s, -20.0, 10.0, 5.0)];
        let refusal = s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":across})).unwrap_err().to_string();
        assert!(refusal.contains("with mirror symmetry, Bridge takes two boundaries on one side of the mirror plane"), "{refusal}");
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.definition(), f.inspect()["undo"].as_u64()), (holes.clone(), Some(undo)));
        let picks = [point_at(&s, 10.0, -10.0, -5.0), point_at(&s, 20.0, 10.0, 5.0)];
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":picks})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (56, 58));
        assert_eq!(f.cage.points, holes.cage.points);
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        assert!(through(&s, &[10.0, 20.0, -10.0, -20.0]));
        assert_symmetric(&s);
        let bridged = f.definition();
        assert_one_step_and_saved(&mut s, &holes, undo);
        // The same boundaries picked by an edge each, on the left side: the same Form.
        let mut by_edges = s.scratch();
        by_edges.execute("form.prototype.undo", &json!({})).unwrap();
        let edges =
            [[point_at(&s, -10.0, -10.0, -5.0), point_at(&s, -20.0, -10.0, -5.0)], [point_at(&s, -10.0, 10.0, 5.0), point_at(&s, -20.0, 10.0, 5.0)]];
        by_edges.execute("form.prototype.topology", &json!({"tool":"bridge","edges":edges})).unwrap();
        let other = by_edges.forms_prototype.as_ref().unwrap().definition();
        let cycles = |cage: &solidcraft_feature_forms::Cage| {
            let turned = |face: &Vec<usize>| {
                let first = face.iter().enumerate().min_by_key(|(_, v)| **v).unwrap().0;
                face[first..].iter().chain(&face[..first]).copied().collect::<Vec<_>>()
            };
            cage.faces.iter().map(turned).collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!((&other.cage.points, cycles(&other.cage)), (&bridged.cage.points, cycles(&bridged.cage)));
    }
    /// Bridge on a refined Form builds on its cage with the detail made part of it, and finds the
    /// partners in that cage. The box has 56 points, 54 faces and so 108 edges; with a top face
    /// refined, and with it its image, every face counts as four: 218 points and 216 faces. Taking
    /// out the front and the back face at x = 10..20, and their images, takes 16 of those faces and
    /// the four points in their middles, and leaves four openings of eight edges: 214 points and
    /// 200 faces, numbered anew. The two tunnels take eight faces each: 216 faces on a Form without
    /// local refinement.
    #[test]
    fn bridge_with_symmetry_on_a_refined_form_bridges_the_mirrored_boundaries_too() {
        let mut s = box_with_openings(0, &[]);
        let top = faces_where(&s, |p| (p.z - 15.0).abs() < 1e-9 && p.x > 10.0 - 1e-9 && p.x < 20.0 + 1e-9);
        assert_eq!(top.len(), 1);
        s.execute("form.prototype.topology", &json!({"tool":"subdivide","faces":top})).unwrap();
        for front in [true, false] {
            let f = s.forms_prototype.as_ref().unwrap();
            let there = |v: &usize| {
                let p = f.logical.points[*v];
                p.y.abs() > 8.0 && (p.y < 0.0) == front && (p.x - 15.0).abs() < 6.5 && p.z.abs() < 6.5
            };
            let faces: Vec<_> =
                (0..f.logical.faces.len()).filter(|&id| !f.logical.faces[id].is_empty() && f.logical.faces[id].iter().all(there)).collect();
            assert_eq!(faces.len(), 1);
            s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
        }
        let refined = s.forms_prototype.as_ref().unwrap().definition();
        let (material, numbers) = refined.hierarchy.as_ref().expect("a refined Form").materialize().unwrap();
        assert_eq!((material.points.len(), material.faces.len()), (214, 200));
        let rims = material.boundary_loops().unwrap();
        assert_eq!(rims.iter().map(Vec::len).collect::<Vec<_>>(), [8; 4]);
        // A point of the front and of the back opening on the right, by its number on the Form.
        let pick = |front: bool| {
            let there = |v: &usize| material.points[*v].x > 0.0 && (material.points[*v].y < 0.0) == front;
            let rim = rims.iter().find(|rim| rim.iter().all(there)).expect("an opening on the right");
            *numbers.iter().find(|(_, new)| **new == rim[0]).expect("a point of the Form").0
        };
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":[pick(true), pick(false)]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.hierarchy.is_none());
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (214, 216));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        assert_symmetric(&s);
        assert_eq!(f.inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), refined);
    }
    /// Mirror about XZ. Taking out the front face at x = 10..20 takes out its image at the back:
    /// two openings, 52 faces. Bridge between a boundary and its mirror image joins every point to
    /// its partner: four faces through the box, 56 faces, no opening left.
    #[test]
    fn bridge_across_the_mirror_plane_joins_each_point_to_its_partner() {
        let mut s = box_with_openings(1, &[(10.0, -10.0)]);
        let holes = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((holes.cage.faces.len(), holes.cage.boundary_loops().unwrap().len()), (52, 2));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        // Picked at opposite corners: the nearest pairing is not asked.
        let picks = [point_at(&s, 10.0, -10.0, -5.0), point_at(&s, 20.0, 10.0, 5.0)];
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":picks})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (56, 56));
        assert_eq!(f.cage.points, holes.cage.points);
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        assert!(through(&s, &[10.0, 20.0]));
        let partners = &f.symmetry.as_ref().unwrap().partners;
        assert_eq!(partners[point_at(&s, 10.0, -10.0, -5.0)], point_at(&s, 10.0, 10.0, -5.0));
        assert_symmetric(&s);
        assert_one_step_and_saved(&mut s, &holes, undo);
    }
    /// Mirror about YZ. The front faces at x = -10..0 and 0..10 are each other's images: taken out,
    /// they leave one opening of six edges across the mirror plane, and so do the two at the back,
    /// 50 faces. The bridge between them is its own image: six faces, 56 in all. An opening that is
    /// its own image cannot go to one that is not, whose image would need the same boundary.
    #[test]
    fn bridge_between_boundaries_across_the_mirror_plane_is_its_own_image() {
        let mut s = box_with_openings(0, &[(0.0, -10.0), (0.0, 10.0)]);
        let holes = s.forms_prototype.as_ref().unwrap().definition();
        let rims = holes.cage.boundary_loops().unwrap();
        assert_eq!((holes.cage.faces.len(), rims.len(), rims[0].len(), rims[1].len()), (50, 2, 6, 6));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let picks = [point_at(&s, 10.0, -10.0, -5.0), point_at(&s, -10.0, 10.0, 5.0)];
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":picks})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (56, 56));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        assert!(through(&s, &[-10.0, 0.0, 10.0]));
        assert_symmetric(&s);
        assert_one_step_and_saved(&mut s, &holes, undo);

        // Mirror about XY. The back opening in the middle row is its own image; the front one in
        // the top row is not, and its image is the one in the bottom row.
        let mut mixed = box_with_openings(2, &[(10.0, 10.0)]);
        let top = faces_where(&mixed, |p| (p.y + 10.0).abs() < 1e-9 && (10.0 - 1e-9..=20.0 + 1e-9).contains(&p.x) && p.z > 5.0 - 1e-9);
        assert_eq!(top.len(), 1);
        mixed.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":top})).unwrap();
        let before = mixed.forms_prototype.as_ref().unwrap().definition();
        let rims = before.cage.boundary_loops().unwrap();
        assert_eq!((before.cage.faces.len(), rims.iter().map(Vec::len).collect::<Vec<_>>()), (51, vec![4; 3]));
        let inspect = mixed.forms_prototype.as_ref().unwrap().inspect();
        let picks = [point_at(&mixed, 10.0, 10.0, 5.0), point_at(&mixed, 10.0, -10.0, 15.0)];
        let refusal = mixed.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":picks})).unwrap_err().to_string();
        assert!(refusal.contains("with mirror symmetry, Bridge takes two boundaries on one side of the mirror plane"), "{refusal}");
        assert_eq!(mixed.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(mixed.forms_prototype.as_ref().unwrap().inspect(), inspect);
    }
    /// A 60 x 60 x 20 mm box of 6 x 6 x 1 segments that repeats four times about Z: 98 points, 96
    /// faces. The top face at x and y = 10..20 and the bottom face below it go in all four sectors,
    /// which leaves 88 faces and eight openings. Bridge in one sector builds its tunnel of four
    /// faces in every sector: 104 faces.
    #[test]
    fn bridge_with_circular_symmetry_bridges_every_sector() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,60,20],"segments":[6,6,1],"levels":0})).unwrap();
        s.execute("form.prototype.make_circular", &json!({"sectors":4,"axis":2})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.points.len(), 98);
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.faces.len(), 96);
        for z in [10.0, -10.0] {
            let faces = faces_where(&s, |p| (p.z - z).abs() < 1e-9 && p.x > 9.0 && p.x < 21.0 && p.y > 9.0 && p.y < 21.0);
            assert_eq!(faces.len(), 1);
            s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
        }
        let holes = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((holes.cage.faces.len(), holes.cage.boundary_loops().unwrap().len()), (88, 8));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let picks = [point_at(&s, 10.0, 10.0, 10.0), point_at(&s, 20.0, 20.0, -10.0)];
        s.execute("form.prototype.topology", &json!({"tool":"bridge","vertices":picks})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (98, 104));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        assert!(f.symmetry.as_ref().unwrap().circular.is_some());
        let edges: std::collections::BTreeSet<_> = f.cage.edges().unwrap().into_iter().collect();
        for [x, y] in [[10.0, 10.0], [10.0, 20.0], [20.0, 10.0], [20.0, 20.0]] {
            for [x, y] in [[x, y], [-x, y], [-x, -y], [x, -y]] {
                let (top, bottom) = (point_at(&s, x, y, 10.0), point_at(&s, x, y, -10.0));
                assert!(edges.contains(&[top.min(bottom), top.max(bottom)]), "{x}, {y}");
            }
        }
        assert_symmetric(&s);
        assert_one_step_and_saved(&mut s, &holes, undo);
    }
    /// Bridge's fields with symmetry on. Mirror about YZ, the front and the back opening at
    /// x = 10..20 and their images, as above. Two rows of faces at blend 0 put a ring of four points
    /// into the right tunnel, midway on the straight lines from front to back, and its mirror image
    /// into the left one: 64 points, 50 + 16 faces. A twist of 1 joins each front point to the
    /// next back point around the opening, so the ring lies in the middles of the sides of the
    /// 10 x 10 mm tunnel. At blend 1 each line leaves the front wall the way the wall's two shared
    /// edges reach its point, diagonally into the opening, and arrives at the back the same way, both
    /// tangents as long as the 20 mm between the walls: its middle lies a quarter of that, 5 mm,
    /// along the diagonal, which is 5 / sqrt(2) in x and in z towards the middle of the tunnel.
    ///
    /// Two openings of six edges across the mirror plane: the ring of two rows has two of its six
    /// points in the plane. A twist of 1 would join a point in the plane to one beside it; of the
    /// six twists only none and half a turn, 3 points, keep the symmetry.
    ///
    /// Four sectors about Z, as above: the ring of one sector's tunnel is built in all four, 16
    /// points at z = 0 and 4 x 8 faces.
    #[test]
    fn bridge_with_symmetry_takes_segments_twist_and_blend() {
        let bridge = |s: &mut Session, picks: [usize; 2], fields: Value| {
            let mut request = json!({"tool":"bridge","vertices":picks});
            request.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            s.execute("form.prototype.topology", &request)
        };
        let mut s = box_with_openings(0, &[(10.0, -10.0), (10.0, 10.0)]);
        let holes = s.forms_prototype.as_ref().unwrap().definition();
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let picks = [point_at(&s, 10.0, -10.0, -5.0), point_at(&s, 20.0, 10.0, 5.0)];
        let (mut twisted, mut curved) = (s.scratch(), s.scratch());
        bridge(&mut s, picks, json!({"segments":2,"blend":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (64, 66));
        assert_eq!(f.cage.points[..56], holes.cage.points[..]);
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        let partners = &f.symmetry.as_ref().unwrap().partners;
        let edges: std::collections::BTreeSet<_> = f.cage.edges().unwrap().into_iter().collect();
        for (x, z) in [(10.0, -5.0), (20.0, -5.0), (20.0, 5.0), (10.0, 5.0)] {
            let (right, left) = (point_at(&s, x, 0.0, z), point_at(&s, -x, 0.0, z));
            assert!(right >= 56 && left >= 56, "{x}, {z}");
            assert_eq!(partners[right], left, "{x}, {z}");
            for (ring, x) in [(right, x), (left, -x)] {
                for wall in [point_at(&s, x, -10.0, z), point_at(&s, x, 10.0, z)] {
                    assert!(edges.contains(&[wall.min(ring), wall.max(ring)]), "{x}, {z}");
                }
            }
        }
        assert_symmetric(&s);
        assert_one_step_and_saved(&mut s, &holes, undo);

        bridge(&mut twisted, picks, json!({"segments":2,"offset":1,"blend":0})).unwrap();
        assert_eq!(twisted.forms_prototype.as_ref().unwrap().cage.points.len(), 64);
        for (x, z) in [(15.0, -5.0), (20.0, 0.0), (15.0, 5.0), (10.0, 0.0)] {
            assert!(point_at(&twisted, x, 0.0, z) >= 56 && point_at(&twisted, -x, 0.0, z) >= 56, "{x}, {z}");
        }
        assert_symmetric(&twisted);
        bridge(&mut curved, picks, json!({"segments":2})).unwrap();
        let d = 5.0 / 2.0_f64.sqrt();
        for (x, z) in [(10.0 + d, -5.0 + d), (20.0 - d, -5.0 + d), (20.0 - d, 5.0 - d), (10.0 + d, 5.0 - d)] {
            assert!(point_at(&curved, x, 0.0, z) >= 56 && point_at(&curved, -x, 0.0, z) >= 56, "{x}, {z}");
        }
        assert_symmetric(&curved);

        let mut own = box_with_openings(0, &[(0.0, -10.0), (0.0, 10.0)]);
        let before = own.forms_prototype.as_ref().unwrap().definition();
        let inspect = own.forms_prototype.as_ref().unwrap().inspect();
        let picks = [point_at(&own, 10.0, -10.0, -5.0), point_at(&own, -10.0, 10.0, 5.0)];
        let refusal = bridge(&mut own, picks, json!({"segments":2,"offset":1})).unwrap_err().to_string();
        assert!(refusal.contains("a twist of 1 leaves no bridge between these two boundaries that has the Form's symmetry"), "{refusal}");
        assert!(refusal.contains("of the twists up to a whole turn of 6 points these keep it: 0, 3"), "{refusal}");
        assert_eq!(own.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(own.forms_prototype.as_ref().unwrap().inspect(), inspect);
        bridge(&mut own, picks, json!({"segments":2,"blend":0})).unwrap();
        let f = own.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (62, 62));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        let partners = &f.symmetry.as_ref().unwrap().partners;
        for z in [-5.0, 5.0] {
            let middle = point_at(&own, 0.0, 0.0, z);
            assert_eq!((f.cage.points[middle].x, partners[middle]), (0.0, middle));
            assert_eq!(partners[point_at(&own, 10.0, 0.0, z)], point_at(&own, -10.0, 0.0, z));
        }
        assert_symmetric(&own);
        assert_one_step_and_saved(&mut own, &before, inspect["undo"].as_u64().unwrap());

        let mut round = Session::default();
        round.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,60,20],"segments":[6,6,1],"levels":0})).unwrap();
        round.execute("form.prototype.make_circular", &json!({"sectors":4,"axis":2})).unwrap();
        for z in [10.0, -10.0] {
            let faces = faces_where(&round, |p| (p.z - z).abs() < 1e-9 && p.x > 9.0 && p.x < 21.0 && p.y > 9.0 && p.y < 21.0);
            round.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":faces})).unwrap();
        }
        let picks = [point_at(&round, 10.0, 10.0, 10.0), point_at(&round, 20.0, 20.0, -10.0)];
        bridge(&mut round, picks, json!({"segments":2,"blend":0})).unwrap();
        let f = round.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (98 + 16, 88 + 32));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
        for [x, y] in [[10.0, 10.0], [10.0, 20.0], [20.0, 10.0], [20.0, 20.0]] {
            for [x, y] in [[x, y], [-y, x], [-x, -y], [y, -x]] {
                assert!(point_at(&round, x, y, 0.0) >= 98, "{x}, {y}");
            }
        }
        assert_symmetric(&round);
    }
    /// A 40 x 20 x 20 mm box of 4 x 1 x 1 segments mirrored about YZ: 20 points, 18 faces. Weld of
    /// the top front points at x = 10 and x = 20 puts them at x = 15 and their partners at x = -15,
    /// which leaves 18 points. Weld of the point on the plane with the one at x = 15 takes the
    /// partner at x = -15 along and leaves one point on the plane: 16 points.
    #[test]
    fn weld_with_symmetry_welds_the_partners_too() {
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((source.cage.points.len(), source.cage.faces.len()), (20, 18));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        // A point right of the plane with one left of it that is not its partner.
        let across = [point_at(&s, 10.0, -10.0, 10.0), point_at(&s, -20.0, -10.0, 10.0)];
        let refusal = s.execute("form.prototype.topology", &json!({"tool":"weld","vertices":across})).unwrap_err().to_string();
        assert!(refusal.contains("with mirror symmetry, Collapse points takes points on one side of the plane"), "{refusal}");
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.definition(), f.inspect()["undo"].as_u64()), (source.clone(), Some(undo)));
        let picks = [point_at(&s, 10.0, -10.0, 10.0), point_at(&s, 20.0, -10.0, 10.0)];
        s.execute("form.prototype.topology", &json!({"tool":"weld","vertices":picks})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (18, 18));
        let top_front = |s: &Session| {
            let cage = &s.forms_prototype.as_ref().unwrap().cage;
            let mut xs: Vec<_> = cage.points.iter().filter(|p| (p.y + 10.0).abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9).map(|p| p.x).collect();
            xs.sort_by(f64::total_cmp);
            xs
        };
        let xs = top_front(&s);
        assert!(xs.len() == 3 && xs.iter().zip([-15.0, 0.0, 15.0]).all(|(x, expected)| (x - expected).abs() < 1e-9), "{xs:?}");
        assert_eq!(f.symmetry.as_ref().unwrap().partners[point_at(&s, 15.0, -10.0, 10.0)], point_at(&s, -15.0, -10.0, 10.0));
        assert_symmetric(&s);
        let welded = f.definition();
        assert_eq!(f.inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), welded);
        // Onto the mirror plane.
        let picks = [point_at(&s, 0.0, -10.0, 10.0), point_at(&s, 15.0, -10.0, 10.0)];
        s.execute("form.prototype.topology", &json!({"tool":"weld","vertices":picks})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (16, 18));
        let xs = top_front(&s);
        assert!(xs.len() == 1 && xs[0].abs() < 1e-9, "{xs:?}");
        let on_plane = point_at(&s, 0.0, -10.0, 10.0);
        assert_eq!(f.symmetry.as_ref().unwrap().partners[on_plane], on_plane);
        assert_symmetric(&s);
        assert_eq!(f.inspect()["undo"], undo + 2);
        // A later drag carries the partner, and the welded point stays on the plane.
        let corner = point_at(&s, 20.0, 10.0, 10.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[corner, on_plane],"positions":[[22.0, 11.0, 12.0], [3.0, -12.0, 13.0]]}))
            .unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[f.symmetry.as_ref().unwrap().partners[corner]], Vec3::new(-22.0, 11.0, 12.0));
        assert_eq!(f.cage.points[on_plane], Vec3::new(0.0, -12.0, 13.0));
        // Saved in the draft and read again: the same Form, symmetry included.
        let after = f.definition();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let restored: crate::doc::forms::Definition = serde_json::from_value(serde_json::to_value(&after).unwrap()).unwrap();
        assert_eq!(restored, after);
        crate::forms_prototype::Form::from_definition(restored, 0, None).unwrap();
        assert!(!recovery.is_empty());
        // A frozen point is not welded away, and the refusal changes nothing.
        let frozen = point_at(&s, 20.0, -10.0, -10.0);
        s.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let picks = [frozen, point_at(&s, 10.0, -10.0, -10.0)];
        let refusal = s.execute("form.prototype.topology", &json!({"tool":"weld","vertices":picks})).unwrap_err().to_string();
        assert!(refusal.contains("frozen"), "{refusal}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }
    /// A 60 x 20 x 20 mm box of 3 x 1 x 1 segments mirrored about YZ: 16 points, 14 faces. The top
    /// edge along Y at `x`.
    fn top_edge(s: &Session, x: f64) -> [usize; 2] {
        [point_at(s, x, -10.0, 10.0), point_at(s, x, 10.0, 10.0)]
    }
    fn mirrored_box() -> Session {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[60,20,20],"segments":[3,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (16, 14));
        s
    }
    /// The surface points of the seams Insert Point made across the logical faces between these edges.
    fn seam_points(s: &Session, source: &crate::doc::forms::Definition, sides: &[[[usize; 2]; 2]]) -> Vec<solidcraft_kernel::api::Vec3> {
        let before = solidcraft_feature_forms::hierarchy::Hierarchy::new(source.cage.clone()).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let mut points = Vec::new();
        for [first, second] in sides {
            let (parent, axis) = before.insert_target(*first, *second).unwrap();
            points.extend(f.hierarchy.as_ref().unwrap().seam_endpoints(parent, axis).unwrap().map(|id| f.surface.vertices[id]));
        }
        points
    }
    fn leaves(s: &Session) -> usize {
        s.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().leaves.iter().filter(|leaf| leaf.active).count()
    }
    /// A chain across the top face right of the mirror plane, from the edge at x = 30 (30 % along
    /// it) to the edge at x = 10 (65 %), splits that face and, with symmetry on, its image on the
    /// left: 16 leaves of 14. The new points lie on the fitted edge curves where asked, and their
    /// partners at the mirror images of those places.
    #[test]
    fn insert_points_with_symmetry_inserts_the_mirrored_chain_too() {
        use solidcraft_kernel::api::Vec3;
        let mut s = mirrored_box();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let (outer, inner) = (top_edge(&s, 30.0), top_edge(&s, 10.0));
        let curves = crate::doc::forms::edge_curves(&source, 0.01, &[outer, inner]).unwrap();
        let targets = [curves[0].at(0.3).unwrap(), curves[1].at(0.65).unwrap()];
        assert!((targets[0].x - 30.0).abs() < 10.0 && (targets[1].x - 10.0).abs() < 10.0 && targets[0].y != targets[1].y);
        let on_left = [[top_edge(&s, -30.0), top_edge(&s, -10.0)]];
        s.execute("form.prototype.insert_points", &json!({"points":[{"edge":outer,"fraction":0.3},{"edge":inner,"fraction":0.65}]})).unwrap();
        assert_eq!(leaves(&s), 16);
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (58, 56));
        let right = seam_points(&s, &source, &[[outer, inner]]);
        let left = seam_points(&s, &source, &on_left);
        for target in targets {
            assert!(right.iter().any(|p| p.dist(target) < 1e-8), "{target:?} is not among {right:?}");
            assert!(left.iter().any(|p| p.dist(Vec3::new(-target.x, target.y, target.z)) < 1e-8), "the image of {target:?} is not among {left:?}");
        }
        assert_symmetric(&s);
        assert_one_step_and_saved(&mut s, &source, undo);
        // The chain picked on the left gives the mirrored Form: the same points, partner for partner.
        let partners = source.symmetry.as_ref().unwrap().partners.clone();
        let image = |edge: [usize; 2], fraction: f64| {
            let low = edge[0].min(edge[1]);
            let other = edge.map(|v| partners[v]);
            json!({"edge":other,"fraction":if partners[low] == other[0].min(other[1]) { fraction } else { 1.0 - fraction }})
        };
        let mut other = mirrored_box();
        other.execute("form.prototype.insert_points", &json!({"points":[image(outer, 0.3), image(inner, 0.65)]})).unwrap();
        let (a, b) = (s.forms_prototype.as_ref().unwrap(), other.forms_prototype.as_ref().unwrap());
        assert_eq!(a.cage.points.len(), b.cage.points.len());
        let mut far: f64 = 0.0;
        for p in &a.surface.vertices {
            far = far.max(b.surface.vertices.iter().map(|q| q.dist(*p)).fold(f64::INFINITY, f64::min));
        }
        assert!(far < 1e-8, "{far}");
    }
    /// Chains that meet their own mirror image. Across the top middle face, between its two edges
    /// that cross the mirror plane, the points go to the middle of those edges whatever is asked,
    /// and the one new seam lies in the plane: 15 leaves. Between its two edges beside the plane,
    /// asked at 30 % on the left and at the image of 50 % on the right, both points go to 40 % and
    /// its image. A chain from the right face on across the middle face is inserted with its image,
    /// and the two share the seam across the middle face: 17 leaves.
    #[test]
    fn insert_points_that_meet_their_mirror_image_are_settled_between_the_two() {
        use solidcraft_kernel::api::Vec3;
        let s = mirrored_box();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let partners = source.symmetry.as_ref().unwrap().partners.clone();
        // A request on an edge as its mirror image asks for it: from the lower point of that edge.
        let image = |edge: [usize; 2], fraction: f64| {
            let low = edge[0].min(edge[1]);
            let other = edge.map(|v| partners[v]);
            if partners[low] == other[0].min(other[1]) { fraction } else { 1.0 - fraction }
        };
        let insert = |points: Value| {
            let mut s = mirrored_box();
            s.execute("form.prototype.insert_points", &json!({"points":points})).unwrap();
            assert_symmetric(&s);
            s
        };
        let same = |a: &Session, b: &Session| {
            let (a, b) = (a.forms_prototype.as_ref().unwrap(), b.forms_prototype.as_ref().unwrap());
            assert_eq!((a.cage.faces.clone(), a.cage.points.len()), (b.cage.faces.clone(), b.cage.points.len()));
            for (p, q) in a.cage.points.iter().zip(&b.cage.points) {
                assert!(p.dist(*q) < 1e-9, "{p:?} {q:?}");
            }
        };
        // In the plane.
        let (front, back) =
            ([point_at(&s, -10.0, -10.0, 10.0), point_at(&s, 10.0, -10.0, 10.0)], [point_at(&s, -10.0, 10.0, 10.0), point_at(&s, 10.0, 10.0, 10.0)]);
        let asked = insert(json!([{"edge":front,"fraction":0.3},{"edge":back,"fraction":0.65}]));
        assert_eq!(leaves(&asked), 15);
        let seam = seam_points(&asked, &source, &[[front, back]]);
        assert!(seam.iter().all(|p| p.x.abs() < 1e-9) && (seam[0].y - seam[1].y).abs() > 10.0, "{seam:?}");
        same(&asked, &insert(json!([{"edge":front,"fraction":0.5},{"edge":back,"fraction":0.5}])));
        // Across the plane.
        let (left, right) = (top_edge(&s, -10.0), top_edge(&s, 10.0));
        let asked = insert(json!([{"edge":left,"fraction":0.3},{"edge":right,"fraction":image(left, 0.5)}]));
        assert_eq!(leaves(&asked), 15);
        let seam = seam_points(&asked, &source, &[[left, right]]);
        assert!((seam[0].x + seam[1].x).abs() < 1e-9 && (seam[0].y - seam[1].y).abs() < 1e-9 && seam[0].x.abs() > 5.0, "{seam:?}");
        // Midway between 30 % and 50 % of the left edge: at 40 % of its fitted curve, and at the image of that place.
        let target = crate::doc::forms::edge_curves(&source, 0.01, &[left]).unwrap()[0].at(0.4).unwrap();
        for target in [target, Vec3::new(-target.x, target.y, target.z)] {
            assert!(seam.iter().any(|p| p.dist(target) < 1e-8), "{target:?} is not among {seam:?}");
        }
        same(&asked, &insert(json!([{"edge":left,"fraction":0.4},{"edge":right,"fraction":image(left, 0.4)}])));
        // Places outside an edge are refused as without symmetry, before a pair is settled: the ends of
        // the two edges would settle to their middle, 1.5 with a mirrored 0.2 to 0.85.
        for (asked, mirrored) in [(0.0, 1.0), (1.0, 0.5), (1.5, 0.2), (-0.1, 0.5)] {
            let mut outside = mirrored_box();
            let points = json!([{"edge":left,"fraction":asked},{"edge":right,"fraction":image(left, mirrored)}]);
            let refused = outside.execute("form.prototype.insert_points", &json!({"points":points})).unwrap_err().to_string();
            assert!(refused.contains("inside their edges"), "{asked}: {refused}");
            same(&outside, &mirrored_box());
        }
        // From the right face on across the middle face.
        let outer = top_edge(&s, 30.0);
        let asked = insert(json!([{"edge":outer,"fraction":0.3},{"edge":right,"fraction":image(left, 0.5)},{"edge":left,"fraction":0.3}]));
        assert_eq!(leaves(&asked), 17);
        let settled = json!([{"edge":outer,"fraction":0.3},{"edge":right,"fraction":image(left, 0.4)},{"edge":left,"fraction":0.4}]);
        same(&asked, &insert(settled));
        // An edge that lies in the mirror plane keeps its request. A 40 x 20 x 20 mm box of 4 x 1 x 1
        // segments (18 faces) has the top edge at x = 0 in the plane. A chain over it, from the edge
        // at x = 10 to the one at x = -10, is its own mirror image and splits two faces.
        let mut long = Session::default();
        long.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        long.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let before = long.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(before.cage.faces.len(), 18);
        let (left, middle, right) = (top_edge(&long, -10.0), top_edge(&long, 0.0), top_edge(&long, 10.0));
        let mirror = before.symmetry.as_ref().unwrap().partners.clone();
        assert_eq!(middle.map(|v| mirror[v]), middle);
        let image_of_left = left.map(|v| mirror[v]);
        let on_right = if mirror[left[0].min(left[1])] == image_of_left[0].min(image_of_left[1]) { 0.3 } else { 0.7 };
        let chain = json!({"points":[{"edge":right,"fraction":on_right},{"edge":middle,"fraction":0.6},{"edge":left,"fraction":0.3}]});
        long.execute("form.prototype.insert_points", &chain).unwrap();
        assert_symmetric(&long);
        assert_eq!(leaves(&long), 20);
        let curves = crate::doc::forms::edge_curves(&before, 0.01, &[middle, left]).unwrap();
        let (on_plane, beside) = (curves[0].at(0.6).unwrap(), curves[1].at(0.3).unwrap());
        assert!(on_plane.x.abs() < 1e-9 && (beside.x + 10.0).abs() < 5.0);
        let seam = seam_points(&long, &before, &[[right, middle], [middle, left]]);
        for target in [on_plane, beside, Vec3::new(-beside.x, beside.y, beside.z)] {
            assert!(seam.iter().any(|p| p.dist(target) < 1e-8), "{target:?} is not among {seam:?}");
        }
        // Circular symmetry has one chain per sector, which Insert Point does not insert.
        let mut circular = Session::default();
        circular.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":0})).unwrap();
        circular.execute("form.prototype.make_circular", &json!({"sectors":4,"axis":2})).unwrap();
        let before = circular.forms_prototype.as_ref().unwrap().inspect();
        let (records, _, _) = insert_records(circular.forms_prototype.as_ref().unwrap(), 0);
        let refusal = circular.execute("form.prototype.insert_points", &records).unwrap_err().to_string();
        assert!(refusal.contains("Insert Point supports mirror symmetry only"), "{refusal}");
        assert_eq!(circular.forms_prototype.as_ref().unwrap().inspect(), before);
    }
    #[test]
    fn delete_edges_refusals_leave_the_form_history_and_recovery_unchanged() {
        let mut refused = Vec::new();
        let mut check = |s: &mut Session, params: Value| {
            let before = s.forms_prototype.as_ref().unwrap().definition();
            let inspect = s.forms_prototype.as_ref().unwrap().inspect();
            let recovery = crate::recovery::capture_bytes(s).unwrap();
            refused.push(s.execute("form.prototype.topology", &params).unwrap_err().to_string());
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before, "{params}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), inspect, "{params}");
            assert_eq!(crate::recovery::capture_bytes(s).unwrap(), recovery, "{params}");
        };
        // The cage refusals are covered in solidcraft-feature-forms; these are the ones the command adds.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        let seam = edges_at_x(&s, 0.0);
        check(&mut s, json!({"tool":"delete_edges","edges":seam,"faces":[0]}));
        // Dissolve on an unrefined Form keeps a hierarchy too, like local refinement.
        s.execute("form.prototype.topology", &json!({"tool":"dissolve","edges":[seam[0]]})).unwrap();
        let loop10 = edges_at_x(&s, 10.0);
        check(&mut s, json!({"tool":"delete_edges","edges":loop10}));
        let mut refined = Session::default();
        refined.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        check(&mut refined, json!({"tool":"delete_edges","edges":[loop10[0]]}));
        // On the refined middle face of a plane: the middle point alone keeps its four edges; two seams at a
        // right angle would join three quarters, three seams would leave the fourth inside; an edge on a side
        // of the base face, and one on the plane's rim, have no face of the same base face beyond them.
        let (mut plane, middle, [bottom, right, top, left]) = refined_middle();
        let f = plane.forms_prototype.as_ref().unwrap();
        let quarter = f.logical.faces.iter().find(|face| face.contains(&middle) && face.contains(&bottom) && face.contains(&left)).unwrap();
        let corner = *quarter.iter().find(|v| ![middle, bottom, left].contains(v)).unwrap();
        let rim = [0, 1];
        assert_eq!(f.logical.faces.iter().filter(|face| face.contains(&0) && face.contains(&1)).count(), 1);
        check(&mut plane, json!({"tool":"delete_edges","vertices":[middle]}));
        check(&mut plane, json!({"tool":"delete_edges","edges":[[middle,bottom],[middle,right]]}));
        check(&mut plane, json!({"tool":"delete_edges","edges":[[middle,bottom],[middle,right],[top,middle]]}));
        check(&mut plane, json!({"tool":"delete_edges","edges":[[corner,left]]}));
        check(&mut plane, json!({"tool":"delete_edges","edges":[rim]}));
        // A quarter extruded: its walls each have their own chart, so the edge between two walls is refused
        // like an edge of the base cage.
        let mut extruded = plane.scratch();
        let quarter = extruded
            .forms_prototype
            .as_ref()
            .unwrap()
            .logical
            .faces
            .iter()
            .position(|face| face.contains(&middle) && face.contains(&bottom) && face.contains(&left))
            .unwrap();
        extruded.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[quarter],"displacement":[0,0,3]})).unwrap();
        let f = extruded.forms_prototype.as_ref().unwrap();
        let leaves = &f.hierarchy.as_ref().unwrap().leaves;
        // The four walls come last; the first one shares an edge with two of the others.
        let wall = |id: usize| f.logical.faces[id].iter().copied().collect::<std::collections::BTreeSet<_>>();
        let first = wall(leaves.len() - 4);
        let wall_edge: Vec<usize> = (leaves.len() - 3..leaves.len())
            .map(|id| first.intersection(&wall(id)).copied().collect::<Vec<_>>())
            .find(|shared| shared.len() == 2)
            .unwrap();
        check(&mut extruded, json!({"tool":"delete_edges","edges":[wall_edge]}));
        // A quad cap keeps its rim by the faces beside it.
        let mut capped = Session::default();
        capped
            .execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0,"result":"solid"}))
            .unwrap();
        let opening: [usize; 2] = capped.forms_prototype.as_ref().unwrap().logical.faces[10][..2].try_into().unwrap();
        capped.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[10]})).unwrap();
        capped.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        capped.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[opening],"fill_mode":"new_cap","tolerance":0.05})).unwrap();
        let f = capped.forms_prototype.as_ref().unwrap();
        let cap = &f.logical.faces[f.hierarchy.as_ref().unwrap().quad_cap_face().unwrap()];
        let first_rim = cap.iter().zip(cap.iter().cycle().skip(1)).map(|(&a, &b)| (a.min(b), a.max(b))).min().unwrap();
        check(&mut capped, json!({"tool":"delete_edges","edges":[opening]}));
        let seam = [middle.min(left), middle.max(left)];
        let side = [corner.min(left), corner.max(left)];
        let wall = [wall_edge[0].min(wall_edge[1]), wall_edge[0].max(wall_edge[1])];
        let not_one_face = |a: usize, b: usize| {
            format!(
                "the faces beside edge {a}-{b} are not parts of one face; on a refined Form Delete Edges takes out only seams that refinement or Insert Edge added inside a face, not edges of the base cage or between extruded faces"
            )
        };
        // The Form's own refusals carry the prefix of the subdivision errors, as on a base cage.
        let refused: Vec<_> = refused.iter().map(|e| e.strip_prefix("subdivision: ").unwrap_or(e).to_owned()).collect();
        assert_eq!(
            refused,
            [
                "Delete Edges takes edges and points; delete faces with Delete Faces".to_owned(),
                "Delete Edges needs a Form without dissolved seams".to_owned(),
                not_one_face(loop10[0][0].min(loop10[0][1]), loop10[0][0].max(loop10[0][1])),
                format!("point {middle} would keep 4 of its edges; on a refined Form a point goes only when no face keeps it as a corner"),
                "the faces joined across these edges would not make one four-sided face; delete other edges, or fewer".to_owned(),
                format!("edge {}-{} would be left inside the merged face; delete it as well, or fewer edges", seam[0], seam[1]),
                not_one_face(side[0], side[1]),
                "edge 0-1 is on the Form's open boundary and has no second face to merge with; delete its face with Delete Faces".to_owned(),
                not_one_face(wall[0], wall[1]),
                format!("edge {}-{} is on the rim of a cap; delete the cap with Delete Faces first", first_rim.0, first_rim.1),
            ]
        );
    }

    /// A 3 x 3 plane whose middle face is refined into four: the session, the point where the four
    /// faces meet, and the points halfway along the middle face's sides, at the bottom, right, top and left.
    fn refined_middle() -> (Session, usize, [usize; 4]) {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[9,9,1],"segments":[3,3,1],"levels":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[4],"counts":[2,2]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let h = f.hierarchy.as_ref().unwrap();
        let ([bottom, top], [left, right]) = (h.seam_endpoints(4, 0).unwrap(), h.seam_endpoints(4, 1).unwrap());
        // The quarter at the bottom left and the one at the top right have only the middle point in common.
        let quarter = |a: usize, b: usize| f.logical.faces.iter().find(|face| face.contains(&a) && face.contains(&b)).unwrap();
        let (low, high) = (quarter(bottom, left), quarter(top, right));
        let middle = *low.iter().find(|v| high.contains(v)).unwrap();
        (s, middle, [bottom, right, top, left])
    }
    /// The visible faces of the active Form, each as its set of points.
    fn visible_faces(s: &Session) -> std::collections::BTreeSet<std::collections::BTreeSet<usize>> {
        s.forms_prototype.as_ref().unwrap().logical.faces.iter().filter(|face| !face.is_empty()).map(|face| face.iter().copied().collect()).collect()
    }
    #[test]
    fn refined_delete_edges_and_points_merge_faces_back_keep_the_surface_and_survive_fill_finish_and_reopen() {
        let (mut s, middle, [bottom, right, top, left]) = refined_middle();
        let plain = {
            let mut plain = Session::default();
            plain.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[9,9,1],"segments":[3,3,1],"levels":0})).unwrap();
            visible_faces(&plain)
        };
        // The middle point is lifted: deleting the seams through it must not move the surface.
        let lifted = s.forms_prototype.as_ref().unwrap().cage.points[middle] + solidcraft_kernel::api::Vec3::new(0.0, 0.0, 1.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":[[lifted.x,lifted.y,lifted.z]]})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        assert_eq!(visible_faces(&s).len(), 12);
        // One seam: the two quarters beside it make the bottom half. Its end on the side goes; the middle
        // point stays, where the two quarters above meet the half.
        s.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":[[bottom,middle]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage, source.cage, "the surface keeps its shape");
        let h = f.hierarchy.as_ref().unwrap();
        assert!(!h.controls.contains_key(&bottom) && h.controls.contains_key(&middle));
        let faces = visible_faces(&s);
        assert_eq!(faces.len(), 11);
        let half = faces.iter().find(|face| face.contains(&left) && face.contains(&right)).unwrap();
        assert_eq!(half.len(), 5, "four corners, and the middle point on the top side");
        assert!(half.contains(&middle) && !half.contains(&bottom));
        assert_eq!(f.inspect()["undo"], undo + 1);
        let once = f.definition();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), once);
        // Delete Points on the middle and top points takes the seam between them: both quarters above
        // merge, and both points go.
        s.execute("form.prototype.topology", &json!({"tool":"delete_edges","vertices":[middle,top]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let h = f.hierarchy.as_ref().unwrap();
        assert!(!h.controls.contains_key(&middle) && !h.controls.contains_key(&top));
        assert_eq!(visible_faces(&s).len(), 10);
        assert_eq!(f.cage, source.cage);
        // The seam across, now one edge from the left to the right, gives back the plane's middle face.
        s.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":[[left,right]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(visible_faces(&s), plain);
        assert_eq!(f.cage, source.cage);
        assert_eq!(f.inspect()["undo"], undo + 3);
        let after = f.definition();
        let merged = after.hierarchy.as_ref().unwrap().leaves.len() - 1;
        // Refining the merged face the same way again gives the lifted middle point back where it is.
        let mut again = s.scratch();
        again.execute("form.prototype.refine", &json!({"faces":[merged],"counts":[2,2]})).unwrap();
        let f = again.forms_prototype.as_ref().unwrap();
        assert!(f.hierarchy.as_ref().unwrap().controls.contains_key(&middle));
        assert_eq!(f.cage, source.cage);
        assert_eq!(f.cage.points[middle], lifted);
        assert_eq!(visible_faces(&again).len(), 12);
        // The merged face deleted and filled again: refined Fill Hole finds it in the retained history.
        let ring = s.forms_prototype.as_ref().unwrap().logical.faces[merged].clone();
        assert_eq!(ring.len(), 4);
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[merged]})).unwrap();
        assert_eq!(visible_faces(&s).len(), 8);
        s.execute("form.prototype.topology", &json!({"tool":"fill_hole","edges":[[ring[0],ring[1]]]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap().error);
        let reopened = solidcraft_io::read_design(&solidcraft_io::write_design(s.doc.as_ref()).unwrap()).unwrap();
        let mut s = Session::new(reopened);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        assert_eq!(visible_faces(&s), plain);
    }
    #[test]
    fn refined_delete_edges_takes_the_mirrored_seam_too() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,10,1],"segments":[2,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let plain = visible_faces(&s);
        s.execute("form.prototype.insert_edge", &json!({"face":0,"axis":0})).unwrap();
        assert_eq!(visible_faces(&s).len(), 4, "the mirrored face takes the seam too");
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let seam = source.hierarchy.as_ref().unwrap().seam_endpoints(0, 0).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_edges","edges":[seam]})).unwrap();
        assert_eq!(visible_faces(&s), plain);
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, source.cage);
    }
    /// The cage points from `from` on as [x, y, z], sorted.
    fn points_from(s: &Session, from: usize) -> Vec<[f64; 3]> {
        let mut points: Vec<_> = s.forms_prototype.as_ref().unwrap().cage.points[from..].iter().map(|p| [p.x, p.y, p.z]).collect();
        points.sort_by(|a, b| a.partial_cmp(b).unwrap());
        points
    }
    /// The four corners (y, z = ±10) of the box's section at each of `xs`, sorted like [`points_from`].
    fn sections(xs: &[f64]) -> Vec<[f64; 3]> {
        xs.iter().flat_map(|&x| [[x, -10.0, -10.0], [x, -10.0, 10.0], [x, 10.0, -10.0], [x, 10.0, 10.0]]).collect()
    }
    #[test]
    fn bevel_edges_lays_a_band_beside_the_loop_and_is_one_undo_step_that_survives_reopen() {
        // A box of 40 by 20 by 20 mm with sections of four points at x = -20, -10, 0, 10 and 20.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((source.cage.points.len(), source.cage.faces.len()), (20, 18));
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let seam = edges_at_x(&s, 0.0);
        // A crease on the loop goes with the bevel: the band takes its place.
        s.execute("form.prototype.topology", &json!({"tool":"crease","edges":seam,"distance":3})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.edge_creases.len(), 4);
        // The loop at x = 0 with a band of 2 mm: a new section at x = -2 and one at x = 2, and a
        // face on each side of each of the four edges.
        s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":seam,"distance":2})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[..20], source.cage.points[..]);
        assert_eq!(points_from(&s, 20), sections(&[-2.0, 2.0]));
        assert_eq!(f.cage.faces.len(), 26);
        assert!(f.cage.faces.iter().all(|face| face.len() == 4));
        assert!(f.cage.edge_creases.is_empty());
        assert_eq!(f.inspect()["undo"], undo + 2);
        let once = f.definition();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let creased = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!((creased.cage.points.len(), creased.cage.edge_creases.len()), (20, 4));
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), once);
        // A second band beside the first uses the faces the first left: 8 mm between x = 2 and 10.
        let error =
            s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":edges_at_x(&s, 10.0),"distance":8})).unwrap_err().to_string();
        assert!(error.ends_with("the largest width that fits is 7.999 mm"), "{error}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), once);
        // Finish, save and open again: the beveled cage is the saved source.
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(id).unwrap().error.is_none());
        let saved: crate::doc::Document = serde_json::from_slice(&serde_json::to_vec(s.doc.as_ref()).unwrap()).unwrap();
        let mut reopened = Session { doc: std::sync::Arc::new(saved), ..Default::default() };
        reopened.refresh();
        assert!(reopened.model.result(id).unwrap().error.is_none());
        reopened.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition().cage, once.cage);
    }
    #[test]
    fn bevel_edges_tightens_the_round_along_a_box_edge() {
        use solidcraft_kernel::api::record::Vec3;
        // A box of 40 by 20 by 20 mm with rows of points 10 mm apart: its long edge y = z = 10,
        // four cage edges from one end of the box to the other.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,2,2],"levels":2})).unwrap();
        let cage = s.forms_prototype.as_ref().unwrap().cage.clone();
        let edge: Vec<_> =
            cage.edges().unwrap().into_iter().filter(|e| e.iter().all(|&v| cage.points[v].y == 10.0 && cage.points[v].z == 10.0)).collect();
        assert_eq!(edge.len(), 4);
        let middle = cage.points.iter().position(|&p| p == Vec3::new(0.0, 10.0, 10.0)).unwrap();
        let surface = |s: &Session| s.forms_prototype.as_ref().unwrap().surface.vertices[middle];
        // The surface passes the middle of the edge a sixth of those 10 mm inside it, on both
        // sides: (16 * 10 + 4 * (10 + 10 + 10 + 0) + (10 + 10 + 0 + 0)) / 36 = 10 - 10 / 6.
        assert!(surface(&s).dist(Vec3::new(0.0, 10.0 - 10.0 / 6.0, 10.0 - 10.0 / 6.0)) < 1e-9, "{:?}", surface(&s));
        // A band of 3 mm puts rows 3 mm beside the edge, and the surface passes a sixth of 3 mm
        // inside it: (16 * 10 + 4 * (10 + 10 + 10 + 7) + (10 + 10 + 7 + 7)) / 36 = 9.5.
        s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":edge,"distance":3})).unwrap();
        assert!(surface(&s).dist(Vec3::new(0.0, 9.5, 9.5)) < 1e-9, "{:?}", surface(&s));
        // The new point at (0, 7, 10) lies in the top of the box with its neighbours, and so does
        // its surface point, (4 * 3 + 10) / 6 mm from the edge: (16 * 7 + 4 * (10 + 0 + 7 + 7) +
        // (10 + 10 + 0 + 0)) / 36 = 6.333. From there on the top is flat.
        let f = s.forms_prototype.as_ref().unwrap();
        let rail = f.cage.points.iter().position(|&p| p.dist(Vec3::new(0.0, 7.0, 10.0)) < 1e-12).unwrap();
        assert!(f.surface.vertices[rail].dist(Vec3::new(0.0, 38.0 / 6.0, 10.0)) < 1e-9, "{:?}", f.surface.vertices[rail]);
        // Both ends are box corners inside the cage: the band closes in a point there. The three
        // points between them get a new point on each side, and the four edges two faces each,
        // the end ones one.
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (cage.points.len() + 6, cage.faces.len() + 6));
        assert!(f.cage.faces.iter().all(|face| face.len() == 4));
        assert_eq!(f.cage.points[..cage.points.len()], cage.points[..]);
        // Finish fits the Form with the band's two ends, where a point has five edges and its
        // neighbour on the band three.
        s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    }
    #[test]
    fn bevel_edges_from_the_rim_to_a_point_inside_leaves_the_rim_a_curve_through_finish() {
        use solidcraft_kernel::api::record::Vec3;
        // A sheet of 24 by 18 mm with 2 by 2 faces. The middle of its lower rim, (0, -9), is pulled
        // 3 mm out, so that the rim bends there.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[24,18,1],"segments":[2,2,1],"levels":2})).unwrap();
        let at = |s: &Session, p: Vec3| s.forms_prototype.as_ref().unwrap().cage.points.iter().position(|&q| q.dist(p) < 1e-9).unwrap();
        let (rim, middle) = (at(&s, Vec3::new(0.0, -9.0, 0.0)), at(&s, Vec3::ZERO));
        s.execute("form.prototype.set_vertices", &json!({"vertices":[rim],"positions":[[0,-12,0]]})).unwrap();
        let surface = |s: &Session| s.forms_prototype.as_ref().unwrap().surface.vertices[rim];
        // The rim is a curve through its points: ((-12, -9) + 4 * (0, -12) + (12, -9)) / 6.
        assert!(surface(&s).dist(Vec3::new(0.0, -11.0, 0.0)) < 1e-9, "{:?}", surface(&s));
        // The one edge from there to the middle of the sheet, with a band of 2 mm. The rim's edges
        // leave it at a sine of 12 / sqrt(153), so the new points stand 2 * (-12, 3) / 12 and
        // 2 * (12, 3) / 12 from the rim point. The band closes in a point at the middle, which
        // leaves the rim point with its two rim edges and one face.
        s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":[[rim, middle]],"distance":2})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (11, 5));
        assert!(at(&s, Vec3::new(-2.0, -11.5, 0.0)) >= 9 && at(&s, Vec3::new(2.0, -11.5, 0.0)) >= 9);
        assert_eq!(f.cage.edges().unwrap().iter().filter(|edge| edge.contains(&rim)).count(), 2);
        // It stays a point of the rim's curve and does not become a corner:
        // ((-2, -11.5) + 4 * (0, -12) + (2, -11.5)) / 6 = (0, -71 / 6).
        assert!(surface(&s).dist(Vec3::new(0.0, -71.0 / 6.0, 0.0)) < 1e-9, "{:?}", surface(&s));
        // Finish keeps the rim there: that point is the lowest of the curve, so the sheet reaches
        // down to y = -71 / 6 = -11.83, within the fit tolerance. A corner would reach -12.
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(id).unwrap().error.is_none());
        let state = s.model.state();
        let low = crate::kernel::measure(&state.bodies.iter().find(|b| b.feature == id).unwrap().body).unwrap().bbox.min.y;
        assert!((low + 71.0 / 6.0).abs() < 0.05, "{low}");
    }
    #[test]
    fn bevel_edges_on_every_edge_of_a_box_tightens_its_corners_too() {
        use solidcraft_kernel::api::record::Vec3;
        // The same box. Its twelve edges are 32 cage edges: four along x of four each, eight
        // along y and z of two each.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,2,2],"levels":2})).unwrap();
        let cage = s.forms_prototype.as_ref().unwrap().cage.clone();
        assert_eq!((cage.points.len(), cage.faces.len()), (42, 40));
        let sides = |p: Vec3| [p.x.abs() == 20.0, p.y.abs() == 10.0, p.z.abs() == 10.0];
        let edges: Vec<_> = cage
            .edges()
            .unwrap()
            .into_iter()
            .filter(|&[a, b]| (0..3).filter(|&k| sides(cage.points[a])[k] && sides(cage.points[b])[k]).count() >= 2)
            .collect();
        assert_eq!(edges.len(), 32);
        s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":edges,"distance":2})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        // The 20 points along the box's edges get a point on each side, and each of the eight
        // corners three in its faces and three on its edges. Two faces for each cage edge, and
        // three that close each corner.
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (42 + 20 * 2 + 8 * 6, 40 + 32 * 2 + 8 * 3));
        assert!(f.cage.faces.iter().all(|face| face.len() == 4));
        assert_eq!(f.cage.points[..42], cage.points[..]);
        let surface = |at: Vec3| f.surface.vertices[cage.points.iter().position(|&p| p == at).unwrap()];
        // The corner has three edges, to the points 2 mm along the box's edges, and the faces
        // between them end 2 mm from both: (9 * 20 + 4 * (18 + 20 + 20) + (18 + 18 + 20)) / 24 =
        // 19.5 in x, and (9 * 10 + 4 * (10 + 8 + 10) + (8 + 10 + 8)) / 24 = 9.5 in y and z. That
        // is a quarter of the width inside the corner; without the band it is 2.5 mm.
        let corner = surface(Vec3::new(20.0, 10.0, 10.0));
        assert!(corner.dist(Vec3::new(19.5, 9.5, 9.5)) < 1e-9, "{corner:?}");
        // The middle of the long edge, a sixth of the width inside:
        // (16 * 10 + 4 * (10 + 10 + 10 + 8) + (10 + 10 + 8 + 8)) / 36 = 9.6667.
        let middle = surface(Vec3::new(0.0, 10.0, 10.0));
        assert!(middle.dist(Vec3::new(0.0, 10.0 - 2.0 / 6.0, 10.0 - 2.0 / 6.0)) < 1e-9, "{middle:?}");
        // Finish makes a body of it. The body lies inside the box of 40 * 20 * 20 = 16000 mm3,
        // and the box that is 1 mm smaller on every side, 38 * 18 * 18 = 12312 mm3, lies inside
        // the body: the surface leaves the box's faces only in the bands, by a third of a
        // millimetre at the edges and half a millimetre at the corners.
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let state = s.model.state();
        let volume = crate::kernel::measure(&state.bodies.iter().find(|b| b.feature == id).unwrap().body).unwrap().volume;
        assert!(volume > 12_312.0 && volume < 16_000.0, "{volume}");
    }
    #[test]
    fn bevel_edges_takes_the_mirrored_and_the_turned_loops_too() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        // One side's loop at x = -10: its mirror image at x = 10 gets the same band.
        s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":edges_at_x(&s, -10.0),"distance":2})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(points_from(&s, 20), sections(&[-12.0, -8.0, 8.0, 12.0]));
        assert_eq!(f.cage.faces.len(), 34);
        f.symmetry.as_ref().expect("symmetry stays on").validate_reflection(&f.cage).unwrap();
        assert_eq!(f.inspect()["undo"], undo + 1);
        // The loop on the mirror plane is its own image: one band, a section on each side.
        s.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":edges_at_x(&s, 0.0),"distance":2})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(points_from(&s, 36), sections(&[-2.0, 2.0]));
        assert_eq!(f.cage.faces.len(), 42);
        f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();

        // A tube of eight sectors about z, with six points in each half plane through the axis.
        // The loop through the six points at 0 degrees gets a band, and so do its seven turned
        // copies: twelve new points and twelve new faces for each of the eight loops.
        use solidcraft_kernel::api::record::Vec3;
        let mut tube = Session::default();
        tube.execute("form.prototype.create", &json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,2,1],"levels":1}))
            .unwrap();
        let points = tube.forms_prototype.as_ref().unwrap().cage.points.clone();
        let faces = tube.forms_prototype.as_ref().unwrap().cage.faces.len();
        assert_eq!((points.len(), faces), (48, 48));
        let kept = (0..points.len()).find(|&i| points[i].x > 15.0 && points[i].y.abs() < 1e-9 && points[i].z.abs() < 1e-9).unwrap();
        tube.execute("form.prototype.make_circular", &json!({"axis":2,"sectors":8,"keep":"sector","sector_point":kept,"tolerance":0.001})).unwrap();
        // Circular symmetry puts every point on its turned copy's place, to the last digit.
        let cage = tube.forms_prototype.as_ref().unwrap().cage.clone();
        let points = cage.points.clone();
        assert_eq!((points.len(), cage.faces.len()), (48, 48));
        let section: Vec<_> =
            cage.edges().unwrap().into_iter().filter(|e| e.iter().all(|&v| points[v].x > 0.0 && points[v].y.abs() < 1e-9)).collect();
        assert_eq!(section.len(), 6);
        tube.execute("form.prototype.topology", &json!({"tool":"bevel_edges","edges":section,"distance":1})).unwrap();
        let f = tube.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (48 + 8 * 12, 48 + 8 * 12));
        assert_eq!(f.cage.points[..48], points[..]);
        let symmetry = f.symmetry.as_ref().expect("circular symmetry stays on");
        assert!(symmetry.circular.is_some());
        symmetry.validate_reflection(&f.cage).unwrap();
        // The point at mid height on the outside has vertical beveled edges, and its new points
        // lie 1 mm along the two edges around the tube, which leave it square to those: toward
        // the copies of the point turned by 45 degrees either way. Every copy has the same pair.
        for k in 0..8_u32 {
            let at = turned_about_z(points[kept], 45.0 * f64::from(k));
            for side in [-45.0, 45.0] {
                let beside = turned_about_z(points[kept], 45.0 * f64::from(k) + side);
                let expected = at + (beside - at) * (1.0 / beside.dist(at));
                assert!(f.cage.points[48..].iter().any(|p: &Vec3| p.dist(expected) < 1e-9), "copy {k}, {side}");
            }
        }
    }
    #[test]
    fn bevel_edges_previews_under_apply_and_cancel() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().definition();
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let seam = edges_at_x(&s, 0.0);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"bevel_edges","edges":seam,"distance":2}})).unwrap();
        assert_eq!(points_from(&s, 20), sections(&[-2.0, 2.0]));
        // A second preview starts from the Form as it was, not from the first band.
        s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"bevel_edges","edges":seam,"distance":3}})).unwrap();
        assert_eq!(points_from(&s, 20), sections(&[-3.0, 3.0]));
        // A width that does not fit leaves the last preview.
        assert!(s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"bevel_edges","edges":seam,"distance":10}})).is_err());
        assert_eq!(points_from(&s, 20), sections(&[-3.0, 3.0]));
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"bevel_edges","edges":seam,"distance":3}})).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        assert_eq!(points_from(&s, 20), sections(&[-3.0, 3.0]));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), source);
    }
    #[test]
    fn bevel_edges_refusals_leave_the_form_history_and_recovery_unchanged() {
        let mut refused = Vec::new();
        let mut check = |s: &mut Session, params: Value| {
            let before = s.forms_prototype.as_ref().unwrap().definition();
            let inspect = s.forms_prototype.as_ref().unwrap().inspect();
            let recovery = crate::recovery::capture_bytes(s).unwrap();
            refused.push(s.execute("form.prototype.topology", &params).unwrap_err().to_string());
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before, "{params}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), inspect, "{params}");
            assert_eq!(crate::recovery::capture_bytes(s).unwrap(), recovery, "{params}");
        };
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        let seam = edges_at_x(&s, 0.0);
        check(&mut s, json!({"tool":"bevel_edges","edges":seam,"distance":2,"faces":[0]}));
        check(&mut s, json!({"tool":"bevel_edges","edges":seam,"distance":2,"vertices":[0]}));
        // The sections are 10 mm apart, and a millionth of each edge has to remain.
        check(&mut s, json!({"tool":"bevel_edges","edges":seam,"distance":10}));
        check(&mut s, json!({"tool":"bevel_edges","edges":seam}));
        // One edge of the loop alone ends inside the Form at both ends.
        check(&mut s, json!({"tool":"bevel_edges","edges":[seam[0]],"distance":2}));
        // Dissolve on an unrefined Form keeps a hierarchy too, like local refinement.
        s.execute("form.prototype.topology", &json!({"tool":"dissolve","edges":[seam[0]]})).unwrap();
        let loop10 = edges_at_x(&s, 10.0);
        check(&mut s, json!({"tool":"bevel_edges","edges":loop10,"distance":2}));
        let mut refined = Session::default();
        refined.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        refined.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        check(&mut refined, json!({"tool":"bevel_edges","edges":seam,"distance":2}));
        // An edge of a sheet's rim has a face on one side only.
        let mut sheet = Session::default();
        sheet.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[20,20,1],"segments":[2,2,1],"levels":0})).unwrap();
        let rim = sheet.forms_prototype.as_ref().unwrap().cage.boundary_loops().unwrap().remove(0);
        check(&mut sheet, json!({"tool":"bevel_edges","edges":[[rim[0], rim[1]]],"distance":2}));
        let [a, b] = [rim[0].min(rim[1]), rim[0].max(rim[1])];
        let [c, d] = [seam[0][0].min(seam[0][1]), seam[0][0].max(seam[0][1])];
        let base = "Bevel Edge requires a base cage without local refinement or dissolved seams";
        let takes = "Bevel Edge takes edges; select the edges to bevel";
        assert_eq!(refused.len(), 8);
        assert_eq!(refused[..2], [takes, takes]);
        assert!(
            refused[2].ends_with("a band of this width does not fit beside the selected edges; the largest width that fits is 9.999 mm"),
            "{}",
            refused[2]
        );
        assert!(refused[3].ends_with("bevel width must be at least 0.001 mm"), "{}", refused[3]);
        assert!(refused[4].ends_with(&format!("edge {c}-{d} ends inside the Form at both ends, which leaves no room for a band; select at least three connected edges, a closed loop or a chain that reaches the open boundary")), "{}", refused[4]);
        assert_eq!(refused[5..7], [base, base]);
        assert!(
            refused[7].ends_with(&format!("edge {a}-{b} is on the Form's open boundary; Bevel Edge needs a face on both sides of an edge")),
            "{}",
            refused[7]
        );
    }

    /// The faces of the active Form as point positions, each turned to start at its smallest point, then sorted.
    fn face_cycles(s: &Session) -> Vec<Vec<[u64; 3]>> {
        let cage = &s.forms_prototype.as_ref().unwrap().cage;
        let mut cycles: Vec<Vec<[u64; 3]>> = cage
            .faces
            .iter()
            .map(|face| {
                let mut cycle: Vec<_> = face.iter().map(|&v| [cage.points[v].x, cage.points[v].y, cage.points[v].z].map(f64::to_bits)).collect();
                let first = (0..cycle.len()).min_by_key(|&i| cycle[i]).unwrap();
                cycle.rotate_left(first);
                cycle
            })
            .collect();
        cycles.sort();
        cycles
    }
    /// The point of the active Form's cage at `(x, y)`, to within a nanometre (a third of 30 mm is not exact).
    fn point_at_xy(s: &Session, x: f64, y: f64) -> usize {
        s.forms_prototype.as_ref().unwrap().cage.points.iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap()
    }
    #[test]
    fn add_face_previews_and_applies_its_mirror_image_too_in_one_undo_step_and_keeps_frozen_points() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,30,1],"segments":[4,3,1],"levels":0})).unwrap();
        let full = face_cycles(&s);
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        // Face 4 is the middle face of the left rim; Delete Faces takes its mirror image, face 7, too.
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[4]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.faces.len(), 10);
        let corner = point_at_xy(&s, -20.0, -5.0);
        let partner = point_at_xy(&s, 20.0, -5.0);
        s.execute("form.prototype.freeze", &json!({"vertices":[corner]})).unwrap();
        let notched = s.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(notched.frozen, [corner, partner].into_iter().collect());
        let undo = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        let picks = [corner, point_at_xy(&s, -10.0, -5.0), point_at_xy(&s, -10.0, 5.0), point_at_xy(&s, -20.0, 5.0)];
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"add_face","vertices":picks}})).unwrap();
        assert_eq!(face_cycles(&s), full, "the preview shows both faces");
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(face_cycles(&s), full);
        assert_eq!(f.cage.points, notched.cage.points, "every point keeps its number");
        assert_eq!(f.frozen, notched.frozen);
        f.symmetry.as_ref().expect("symmetry stays on").validate_reflection(&f.cage).unwrap();
        assert_eq!(f.inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), notched);
    }
    #[test]
    fn add_face_refusals_leave_the_form_history_and_recovery_unchanged() {
        let mut refused = Vec::new();
        let mut check = |s: &mut Session, params: Value| {
            let before = s.forms_prototype.as_ref().unwrap().definition();
            let inspect = s.forms_prototype.as_ref().unwrap().inspect();
            let recovery = crate::recovery::capture_bytes(s).unwrap();
            refused.push(s.execute("form.prototype.topology", &params).unwrap_err().to_string());
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before, "{params}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), inspect, "{params}");
            assert_eq!(crate::recovery::capture_bytes(s).unwrap(), recovery, "{params}");
        };
        // The cage's refusals are covered in solidcraft-feature-forms; one of them shows how they read here.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[30,30,1],"segments":[3,3,1],"levels":0})).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[4]})).unwrap();
        let gap = [point_at_xy(&s, -5.0, -5.0), point_at_xy(&s, 5.0, -5.0), point_at_xy(&s, 5.0, 5.0), point_at_xy(&s, -5.0, 5.0)];
        check(&mut s, json!({"tool":"add_face","vertices":gap,"edges":[[gap[0],gap[1]]]}));
        check(&mut s, json!({"tool":"add_face","vertices":gap,"faces":[0]}));
        check(&mut s, json!({"tool":"add_face","vertices":&gap[..2]}));
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        check(&mut s, json!({"tool":"add_face","vertices":gap}));
        let points = "Add Face takes only points: 3 or 4 of them, in order around the new face";
        assert_eq!(
            refused,
            [
                points,
                points,
                "subdivision: a new face takes 3 or 4 points, not 2",
                "Add Face requires a base cage without local refinement or dissolved seams"
            ]
        );
    }
    fn nested_loop_fixture(primitive: &str) -> Session {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":primitive,"size":10,"segments":[1,1,1],"levels":0})).unwrap();
        for level in 1..=2 {
            let faces: Vec<_> = s
                .forms_prototype
                .as_ref()
                .unwrap()
                .logical
                .faces
                .iter()
                .enumerate()
                .filter_map(|(id, face)| (!face.is_empty()).then_some(id))
                .collect();
            s.execute("form.prototype.refine", &json!({"faces":faces,"counts":[2,2]})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let vertex = *f.hierarchy.as_ref().unwrap().controls.iter().find(|(_, authoring)| **authoring == level).unwrap().0;
            let p = f.cage.points[vertex] + solidcraft_kernel::api::Vec3::new(0.03, -0.02, 0.04) * level as f64;
            s.execute("form.prototype.set_vertices", &json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]]})).unwrap();
            if level == 1 {
                s.execute("form.prototype.topology", &json!({"tool":"crease","vertices":[0],"distance":0.3})).unwrap();
            }
        }
        s
    }

    #[test]
    fn hierarchical_loop_preserves_nested_details_ids_exact_endpoints_history_and_source_reopen() {
        for primitive in ["box", "face"] {
            for fraction in [0.3, 0.5, 0.7] {
                let mut s = nested_loop_fixture(primitive);
                let f = s.forms_prototype.as_ref().unwrap();
                let face = f.logical.faces.iter().find(|face| !face.is_empty()).unwrap();
                let seed = [face[0], face[1]];
                let records = f.hierarchical_loop_records(seed, fraction).unwrap();
                assert_eq!(records.first().unwrap().0 == records.last().unwrap().0, primitive == "box");
                let before = f.definition();
                let old = before.hierarchy.as_ref().unwrap();
                assert!(old.details[1].iter().any(|detail| detail.delta.len() > 0.001));
                assert!(old.details[2].iter().any(|detail| detail.delta.len() > 0.001));
                assert!(!old.base.vertex_creases.is_empty());
                let depth = f.inspect()["undo"].as_u64().unwrap();
                let plan: Vec<_> = records.windows(2).map(|pair| old.insert_target(pair[0].0, pair[1].0).unwrap()).collect();
                let curves = crate::doc::forms::edge_curves(&before, 0.01, &records.iter().map(|record| record.0).collect::<Vec<_>>()).unwrap();
                let targets: Vec<_> = curves.iter().zip(&records).map(|(curve, record)| curve.at(record.1).unwrap()).collect();
                s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":fraction})).unwrap();
                let f = s.forms_prototype.as_ref().unwrap();
                let after = f.definition();
                let h = after.hierarchy.as_ref().unwrap();
                assert_eq!(f.inspect()["undo"].as_u64().unwrap(), depth + 1);
                assert_eq!(h.base, old.base);
                assert_eq!(h.sharpness, old.sharpness);
                for (&id, &level) in &old.controls {
                    assert_eq!(h.controls.get(&id), Some(&level));
                }
                for (level, details) in old.details.iter().enumerate() {
                    for detail in details {
                        assert!(h.details[level].contains(detail), "insertion must retain existing authored detail records");
                    }
                }
                for (id, leaf) in old.leaves.iter().enumerate() {
                    let mut expected = leaf.clone();
                    if plan.iter().any(|&(parent, _)| parent == id) {
                        expected.active = false;
                    }
                    assert_eq!(h.leaves[id], expected, "old leaf slots must not be reordered or overwritten");
                }
                let endpoints: std::collections::BTreeSet<_> =
                    plan.iter().flat_map(|&(parent, axis)| h.seam_endpoints(parent, axis).unwrap()).collect();
                let unique_edges: std::collections::BTreeSet<_> = records.iter().map(|record| record.0).collect();
                assert_eq!(endpoints.len(), unique_edges.len(), "the closed seed endpoint must be deduplicated");
                for &id in &endpoints {
                    assert!(!old.controls.contains_key(&id));
                }
                for target in targets {
                    assert!(endpoints.iter().any(|&id| f.surface.vertices[id].dist(target) <= 0.01));
                }
                s.execute("form.prototype.undo", &json!({})).unwrap();
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
                s.execute("form.prototype.redo", &json!({})).unwrap();
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
                let decoded: crate::doc::forms::Definition = serde_json::from_slice(&serde_json::to_vec(&after).unwrap()).unwrap();
                let reopened = crate::forms_prototype::Form::from_definition(decoded, 0, None).unwrap();
                assert_eq!(reopened.definition(), after);
            }
        }
    }

    #[test]
    fn hierarchical_loop_seed_orientation_and_open_strip_order_preserve_parameter_direction() {
        for primitive in ["box", "face"] {
            let mut s = nested_loop_fixture(primitive);
            let f = s.forms_prototype.as_ref().unwrap();
            let face = f.logical.faces.iter().find(|face| !face.is_empty()).unwrap();
            let seed = [face[0], face[1]];
            let before = f.definition();
            let forward = f.hierarchical_loop_records(seed, 0.3).unwrap();
            let reverse = f.hierarchical_loop_records([seed[1], seed[0]], 0.7).unwrap();
            assert_eq!(forward.len(), reverse.len());
            for (a, b) in forward.iter().zip(&reverse) {
                assert_eq!(a.0, b.0);
                assert!((a.1 - b.1).abs() < 1e-12);
            }
            // Pick an interior strip edge as well as the boundary seed: both
            // halves must concatenate without reversing the edge parameter.
            if primitive == "face" {
                let interior = forward[forward.len() / 2];
                let records = f.hierarchical_loop_records(interior.0, interior.1).unwrap();
                let a: std::collections::BTreeMap<_, _> = forward.iter().copied().collect();
                let b: std::collections::BTreeMap<_, _> = records.iter().copied().collect();
                assert_eq!(a.len(), b.len());
                for (edge, fraction) in a {
                    assert!((fraction - b[&edge]).abs() < 1e-12);
                }
            }
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap();
            let a = s.forms_prototype.as_ref().unwrap().definition();
            let mut reversed = Session {
                forms_prototype: Some(Box::new(crate::forms_prototype::Form::from_definition(before, 0, None).unwrap())),
                ..Default::default()
            };
            reversed.execute("form.prototype.insert_loop", &json!({"edge":[seed[1],seed[0]],"fraction":0.7})).unwrap();
            let b = reversed.forms_prototype.as_ref().unwrap().definition();
            assert_eq!(a.hierarchy.as_ref().unwrap().leaves, b.hierarchy.as_ref().unwrap().leaves);
            for (a, b) in a.cage.points.iter().zip(&b.cage.points) {
                assert!(a.dist(*b) < 1e-8);
            }
        }
    }

    #[test]
    fn hierarchical_loop_refusals_leave_source_history_and_recovery_untouched() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let face = s.forms_prototype.as_ref().unwrap().logical.faces.iter().find(|face| face.len() > 4).unwrap();
        let seed = [face[0], face[1]];
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let refusal = s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap_err();
        assert!(refusal.to_string().contains("can only cut this edge in steps of 1/8"), "{refusal}");
        for parameters in [json!({"edge":[99999,99998]}), json!({"edge":seed,"fraction":0}), json!({"edge":seed,"fraction":1})] {
            assert!(s.execute("form.prototype.insert_loop", &parameters).is_err());
        }
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        for step in 1..8 {
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":f64::from(step) / 8.0})).unwrap();
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }

        let mut symmetric = Session::default();
        symmetric.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":0})).unwrap();
        symmetric.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        symmetric.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let face = symmetric.forms_prototype.as_ref().unwrap().logical.faces.iter().find(|face| face.len() > 4).unwrap();
        let seed = [face[0], face[1]];
        let before = symmetric.forms_prototype.as_ref().unwrap().inspect();
        let recovery = crate::recovery::capture_bytes(&symmetric).unwrap();
        let refusal = symmetric.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap_err();
        assert!(refusal.to_string().contains("can only cut this edge in steps of 1/"), "{refusal}");
        assert_eq!(symmetric.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&symmetric).unwrap(), recovery);
    }

    /// With faces refined to different depths, where 1/4 works on other edges.
    #[test]
    fn an_edge_across_the_mirror_plane_of_a_refined_form_takes_a_loop_only_in_its_middle() {
        let mut symmetric = Session::default();
        symmetric.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":0})).unwrap();
        symmetric.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        symmetric.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let f = symmetric.forms_prototype.as_ref().unwrap();
        let partners = &f.symmetry.as_ref().unwrap().partners;
        let sides = f.logical.faces.iter().flat_map(|face| face.iter().zip(face.iter().cycle().skip(1)));
        let crossing: std::collections::BTreeSet<_> = sides.filter(|&(&a, &b)| a < b && partners[a] == b).map(|(&a, &b)| [a, b]).collect();
        assert!(!crossing.is_empty());
        for edge in crossing {
            let refusal = symmetric.execute("form.prototype.insert_loop", &json!({"edge":edge,"fraction":0.25})).unwrap_err();
            assert!(refusal.to_string().contains("crosses the mirror plane"), "{refusal}");
            symmetric.execute("form.prototype.insert_loop", &json!({"edge":edge,"fraction":0.5})).unwrap();
            symmetric.execute("form.prototype.undo", &json!({})).unwrap();
        }
    }

    #[test]
    fn insert_point_on_a_circular_form_says_where_symmetry_is_turned_off() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":0})).unwrap();
        s.execute("form.prototype.make_circular", &json!({"sectors":4,"axis":2})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let (points, _, _) = insert_records(s.forms_prototype.as_ref().unwrap(), 0);
        let refusal = s.execute("form.prototype.insert_points", &points).unwrap_err().to_string();
        assert!(refusal.contains("circular symmetry off"), "{refusal}");
        assert!(refusal.contains("Symmetry and pivot") && refusal.contains("axis null"), "{refusal}");
        assert!(!refusal.contains("2..32"), "the number of points is fine: {refusal}");
        // Said first, also for a chain the count check would refuse.
        let refusal = s.execute("form.prototype.insert_points", &json!({"points":[]})).unwrap_err().to_string();
        assert!(refusal.contains("circular symmetry off"), "{refusal}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        s.execute("form.prototype.symmetry", &json!({"axis":null})).unwrap();
        s.execute("form.prototype.insert_points", &points).unwrap();
    }

    #[test]
    fn hierarchical_loop_target_budget_and_insert_point_public_record_limit_are_atomic() {
        use solidcraft_feature_forms::{Cage, hierarchy::Hierarchy};
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let mut definition = s.forms_prototype.as_ref().unwrap().definition();
        // 256 regular quads require 257 distinct boundary-to-boundary targets.
        let cage = Cage {
            points: (0..=256).flat_map(|x| [Vec3::new(x as f64, 0.0, 0.0), Vec3::new(x as f64, 1.0, 0.0)]).collect(),
            faces: (0..256).map(|x| vec![2 * x, 2 * x + 2, 2 * x + 3, 2 * x + 1]).collect(),
            ..Default::default()
        };
        definition.hierarchy = Some(Hierarchy::new(cage.clone()).unwrap());
        definition.cage = cage;
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 0, None).unwrap()));
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let refusal = s.execute("form.prototype.insert_loop", &json!({"edge":[0,1]})).unwrap_err();
        assert!(refusal.to_string().contains("256 unique"), "{refusal}");
        let too_many = vec![json!({"edge":[0,1],"fraction":0.5}); 33];
        let refusal = s.execute("form.prototype.insert_points", &json!({"points":too_many})).unwrap_err();
        assert!(refusal.to_string().contains("2..32 edge positions, not 33"), "{refusal}");
        assert!(!refusal.to_string().contains("symmetry"), "{refusal}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
    }

    #[test]
    fn hierarchical_loop_depth_budget_refuses_without_a_history_or_source_change() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[16,16]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let face = f.logical.faces.iter().find(|face| !face.is_empty()).unwrap();
        let seed = [face[0], face[1]];
        let before = f.inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let refusal = s.execute("form.prototype.insert_loop", &json!({"edge":seed})).unwrap_err();
        assert!(refusal.to_string().contains("depth budget"), "{refusal}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
    }

    #[test]
    fn hierarchical_loop_rebinds_matched_regular_strips_without_dropping_original_coordinates() {
        for order in [0, 1, 2] {
            let (mut s, _, _) = matched_extrusion_case(order, false);
            s.execute("form.prototype.refine", &json!({"faces":(0..16).collect::<Vec<_>>(),"counts":[2,2]})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let face = f.logical.faces.iter().find(|face| !face.is_empty()).unwrap();
            let seed = [face[0], face[1]];
            let records = f.hierarchical_loop_records(seed, 0.3).unwrap();
            let before = f.definition();
            let old = before.matching.as_ref().unwrap();
            let old_ring = crate::doc::forms::match_openings(&before.cage, before.hierarchy.as_ref()).unwrap().remove(0);
            let curves = crate::doc::forms::edge_curves(&before, 0.01, &records.iter().map(|record| record.0).collect::<Vec<_>>()).unwrap();
            let targets: Vec<_> = curves.iter().zip(&records).map(|(curve, record)| curve.at(record.1).unwrap()).collect();
            let plan: Vec<_> =
                records.windows(2).map(|pair| before.hierarchy.as_ref().unwrap().insert_target(pair[0].0, pair[1].0).unwrap()).collect();
            let depth = f.inspect()["undo"].as_u64().unwrap();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            let matching = f.matching.as_ref().unwrap();
            let new_ring = crate::doc::forms::match_openings(&f.cage, f.hierarchy.as_ref()).unwrap().remove(0);
            for (&vertex, coordinate) in old_ring.iter().zip(&old.coordinates) {
                let station = new_ring.iter().position(|&id| id == vertex).unwrap();
                assert_eq!(&matching.coordinates[station], coordinate, "G{order}: an original station must retain its saved native coordinate");
            }
            let h = f.hierarchy.as_ref().unwrap();
            let endpoints: std::collections::BTreeSet<_> = plan.iter().flat_map(|&(parent, axis)| h.seam_endpoints(parent, axis).unwrap()).collect();
            for target in targets {
                assert!(
                    endpoints.iter().any(|&id| f.surface.vertices[id].dist(target) <= 0.01),
                    "G{order}: Match must retain the original CAD insertion target"
                );
            }
            assert!(f.match_report.as_ref().unwrap().position_mm <= matching.config.tolerances.position_mm);
            assert_eq!(f.inspect()["undo"].as_u64().unwrap(), depth + 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        }
    }

    fn symmetric_loop_fixture(axis: usize, nested: bool) -> Session {
        use solidcraft_feature_forms::hierarchy::Hierarchy;
        use solidcraft_kernel::api::Vec3;
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","size":10,"segments":[1,1,1],"levels":0})).unwrap();
        let mut definition = s.forms_prototype.as_ref().unwrap().definition();
        for point in &mut definition.cage.points {
            let (u, v) = (point.x, point.y);
            let mut coordinates = [0.0; 3];
            coordinates[axis] = u;
            coordinates[(axis + 1) % 3] = v;
            *point = Vec3::new(coordinates[0], coordinates[1], coordinates[2]);
        }
        definition.hierarchy = Some(Hierarchy::new(definition.cage.clone()).unwrap());
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 0, None).unwrap()));
        s.execute("form.prototype.symmetry", &json!({"axis":axis})).unwrap();
        if nested {
            for level in 1..=2 {
                let ids: Vec<_> = s
                    .forms_prototype
                    .as_ref()
                    .unwrap()
                    .hierarchy
                    .as_ref()
                    .unwrap()
                    .leaves
                    .iter()
                    .enumerate()
                    .filter_map(|(id, leaf)| leaf.active.then_some(id))
                    .collect();
                s.execute("form.prototype.refine", &json!({"faces":ids,"counts":[2,2]})).unwrap();
                let f = s.forms_prototype.as_ref().unwrap();
                let vertex = *f.hierarchy.as_ref().unwrap().controls.iter().find(|(_, birth)| **birth == level).unwrap().0;
                let mut displacement = [0.0; 3];
                displacement[(axis + 2) % 3] = 0.025 * level as f64;
                let p = f.control_positions()[vertex] + Vec3::new(displacement[0], displacement[1], displacement[2]);
                s.execute("form.prototype.set_vertices", &json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]]})).unwrap();
            }
        }
        s
    }

    fn mirrored_loop_records(f: &crate::forms_prototype::Form, records: &[([usize; 2], f64)]) -> Vec<([usize; 2], f64)> {
        let symmetry = f.symmetry.as_ref().unwrap();
        records
            .iter()
            .map(|&(edge, fraction)| {
                let [a, b] = edge.map(|v| symmetry.partners[v]);
                ([a.min(b), a.max(b)], if a < b { fraction } else { 1.0 - fraction })
            })
            .collect()
    }

    #[test]
    fn hierarchical_loop_mirrors_disjoint_regular_strips_in_the_placed_local_frame() {
        use solidcraft_kernel::api::Vec3;
        for axis in 0..3 {
            for placed in [false, true] {
                let mut s = symmetric_loop_fixture(axis, true);
                if placed {
                    let matrix = crate::doc::rigid(Vec3::new(20.0, -8.0, 3.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.6);
                    s.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
                }
                let f = s.forms_prototype.as_ref().unwrap();
                let h = f.hierarchy.as_ref().unwrap();
                let id = h.leaves.iter().position(|leaf| leaf.active && leaf.domain[0] == 0 && leaf.domain[1] == 0).unwrap();
                let face = &f.logical.faces[id];
                let seed = [face[0], face[1]];
                let original_records = f.hierarchical_loop_records(seed, 0.3).unwrap();
                let mirror = mirrored_loop_records(f, &original_records);
                let source_parents: std::collections::BTreeSet<_> =
                    original_records.windows(2).map(|p| h.insert_target(p[0].0, p[1].0).unwrap().0).collect();
                let mirror_parents: std::collections::BTreeSet<_> = mirror.windows(2).map(|p| h.insert_target(p[0].0, p[1].0).unwrap().0).collect();
                assert!(source_parents.is_disjoint(&mirror_parents), "fixture must exercise distinct mirrored strips");
                let records: Vec<_> = original_records.iter().chain(&mirror).copied().collect();
                let before = f.definition();
                let curves = crate::doc::forms::edge_curves(&before, 0.01, &records.iter().map(|record| record.0).collect::<Vec<_>>()).unwrap();
                let targets: Vec<_> = curves.iter().zip(&records).map(|(curve, record)| curve.at(record.1).unwrap()).collect();
                let undo = f.inspect()["undo"].as_u64().unwrap();
                s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap();
                let f = s.forms_prototype.as_ref().unwrap();
                let after = f.definition();
                let old_h = before.hierarchy.as_ref().unwrap();
                let h = after.hierarchy.as_ref().unwrap();
                let symmetry = f.symmetry.as_ref().unwrap();
                let old_symmetry = before.symmetry.as_ref().unwrap();
                assert_eq!(&symmetry.partners[..old_symmetry.partners.len()], old_symmetry.partners.as_slice());
                assert_eq!(after.placement, before.placement);
                assert_eq!(h.base, old_h.base);
                assert_eq!(h.sharpness, old_h.sharpness);
                for (&id, &birth) in &old_h.controls {
                    assert_eq!(h.controls.get(&id), Some(&birth));
                }
                for (level, details) in old_h.details.iter().enumerate() {
                    for detail in details {
                        assert!(h.details[level].contains(detail));
                    }
                }
                let endpoints: std::collections::BTreeSet<_> = original_records
                    .windows(2)
                    .chain(mirror.windows(2))
                    .flat_map(|p| {
                        let (parent, axis) = old_h.insert_target(p[0].0, p[1].0).unwrap();
                        h.seam_endpoints(parent, axis).unwrap()
                    })
                    .collect();
                let unique: std::collections::BTreeSet<_> = records.iter().map(|record| record.0).collect();
                assert_eq!(endpoints.len(), unique.len());
                for &id in &endpoints {
                    assert!(!old_h.controls.contains_key(&id));
                    assert!(endpoints.contains(&symmetry.partners[id]));
                    assert_eq!(h.controls.get(&id), h.controls.get(&symmetry.partners[id]));
                }
                for target in targets {
                    assert!(endpoints.iter().any(|&id| f.surface.vertices[id].dist(target) <= 0.01));
                }
                symmetry.validate_reflection(&f.cage).unwrap();
                assert_eq!(f.inspect()["undo"].as_u64().unwrap(), undo + 1);
                s.execute("form.prototype.undo", &json!({})).unwrap();
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
                s.execute("form.prototype.redo", &json!({})).unwrap();
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
                let decoded = serde_json::from_slice(&serde_json::to_vec(&after).unwrap()).unwrap();
                assert_eq!(crate::forms_prototype::Form::from_definition(decoded, 0, None).unwrap().definition(), after);
            }
        }
    }

    #[test]
    fn hierarchical_loop_deduplicates_self_mirrors_and_refuses_distinct_source_stations_atomically() {
        for primitive in ["face", "box"] {
            let mut s = symmetric_loop_fixture(0, false);
            if primitive == "box" {
                s.execute("form.prototype.create", &json!({"primitive":"box","size":10,"segments":[1,1,1],"levels":0})).unwrap();
                let mut definition = s.forms_prototype.as_ref().unwrap().definition();
                definition.hierarchy = Some(solidcraft_feature_forms::hierarchy::Hierarchy::new(definition.cage.clone()).unwrap());
                s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 0, None).unwrap()));
                s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            }
            let f = s.forms_prototype.as_ref().unwrap();
            let face = &f.logical.faces[0];
            let seed = [face[0], face[1]];
            let records = f.hierarchical_loop_records(seed, 0.5).unwrap();
            assert_eq!(records.first().unwrap().0 == records.last().unwrap().0, primitive == "box");
            let h = f.hierarchy.as_ref().unwrap();
            let plan: Vec<_> = records.windows(2).map(|p| h.insert_target(p[0].0, p[1].0).unwrap()).collect();
            let active = h.leaves.iter().filter(|leaf| leaf.active).count();
            let before = f.definition();
            let inspect = f.inspect();
            let recovery = crate::recovery::capture_bytes(&s).unwrap();
            let refusal = s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap_err();
            assert!(refusal.to_string().contains("crosses the mirror plane"), "{refusal}");
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), inspect);
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
            let undo = inspect["undo"].as_u64().unwrap();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.5})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            let h = f.hierarchy.as_ref().unwrap();
            assert_eq!(h.leaves.iter().filter(|leaf| leaf.active).count(), active + plan.len(), "a self-mirror must refine each parent once");
            let endpoints: std::collections::BTreeSet<_> = plan.iter().flat_map(|&(parent, axis)| h.seam_endpoints(parent, axis).unwrap()).collect();
            for id in endpoints {
                assert_eq!(f.symmetry.as_ref().unwrap().partners[id], id);
                assert!(f.surface.vertices[id].x.abs() < 1e-8);
            }
            assert_eq!(f.inspect()["undo"].as_u64().unwrap(), undo + 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        }
    }

    #[test]
    fn hierarchical_loop_refuses_cross_axis_mirror_overlap_without_partial_refinement() {
        use solidcraft_kernel::api::Vec3;
        let mut s = symmetric_loop_fixture(0, false);
        let mut definition = s.forms_prototype.as_ref().unwrap().definition();
        // A diamond's X mirror exchanges its root U/V axes. Each strip is
        // individually regular, but the pair would split this parent twice.
        for p in &mut definition.cage.points {
            *p = Vec3::new(p.x - p.y, p.x + p.y, 0.0);
        }
        definition.symmetry = Some(solidcraft_feature_forms::symmetry::Symmetry::new(&definition.cage, 0).unwrap());
        definition.hierarchy = Some(solidcraft_feature_forms::hierarchy::Hierarchy::new(definition.cage.clone()).unwrap());
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 0, None).unwrap()));
        let f = s.forms_prototype.as_ref().unwrap();
        let face = &f.logical.faces[0];
        let seed = [face[0], face[1]];
        let before = f.inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let refusal = s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.5})).unwrap_err();
        assert!(refusal.to_string().contains("different parent seams"), "{refusal}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
    }

    #[test]
    fn hierarchical_loop_mirrors_matched_targets_without_rebinding_old_native_stations() {
        use solidcraft_kernel::api::Vec3;
        for order in [0, 1, 2] {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":8,"width":8,"height":1,"corner":[-4,-4,-1],"body_name":"Support"})).unwrap();
            let body = s.model.state().bodies[0].body.clone();
            let top = (0..body.face_count()).find(|&id| body.planar_face(id).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":2})).unwrap();
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            let ring = crate::doc::forms::match_openings(&s.forms_prototype.as_ref().unwrap().cage, None).unwrap().remove(0);
            s.execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[ring[0],ring[1]],"order":order})).unwrap();
            s.execute("form.prototype.refine", &json!({"faces":(0..16).collect::<Vec<_>>(),"counts":[2,2]})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let h = f.hierarchy.as_ref().unwrap();
            let parent = h.leaves.iter().position(|leaf| leaf.active && leaf.root == 0 && leaf.domain[0] == 0 && leaf.domain[1] == 0).unwrap();
            let face = &f.logical.faces[parent];
            let seed = [face[0], face[1]];
            let records = f.hierarchical_loop_records(seed, 0.3).unwrap();
            let mirror = mirrored_loop_records(f, &records);
            let all: Vec<_> = records.iter().chain(&mirror).copied().collect();
            let before = f.definition();
            let original = before.matching.as_ref().unwrap();
            let old_ring = crate::doc::forms::match_openings(&before.cage, before.hierarchy.as_ref()).unwrap().remove(0);
            let curves = crate::doc::forms::edge_curves(&before, 0.01, &all.iter().map(|r| r.0).collect::<Vec<_>>()).unwrap();
            let targets: Vec<_> = curves.iter().zip(&all).map(|(curve, record)| curve.at(record.1).unwrap()).collect();
            let undo = f.inspect()["undo"].as_u64().unwrap();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.3})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            let matching = f.matching.as_ref().unwrap();
            let new_ring = crate::doc::forms::match_openings(&after.cage, after.hierarchy.as_ref()).unwrap().remove(0);
            assert_eq!(matching.source, original.source);
            assert_eq!(matching.binding, original.binding);
            for (&id, coordinate) in old_ring.iter().zip(&original.coordinates) {
                let station = new_ring.iter().position(|&v| v == id).unwrap();
                assert_eq!(&matching.coordinates[station], coordinate, "G{order}: old native station");
            }
            let h = f.hierarchy.as_ref().unwrap();
            let endpoints: std::collections::BTreeSet<_> = records
                .windows(2)
                .chain(mirror.windows(2))
                .flat_map(|p| {
                    let (parent, axis) = before.hierarchy.as_ref().unwrap().insert_target(p[0].0, p[1].0).unwrap();
                    h.seam_endpoints(parent, axis).unwrap()
                })
                .collect();
            for target in targets {
                assert!(endpoints.iter().any(|&id| f.surface.vertices[id].dist(target) <= 0.01), "G{order}: original CAD target");
            }
            let report = f.match_report.as_ref().unwrap();
            assert!(report.position_mm <= matching.config.tolerances.position_mm);
            if order >= 1 {
                assert!(report.tangent_deg <= matching.config.tolerances.tangent_deg);
            }
            if order == 2 {
                assert!(report.curvature_relative <= matching.config.tolerances.curvature_relative);
            }
            f.symmetry.as_ref().unwrap().validate_reflection(&f.cage).unwrap();
            assert_eq!(f.inspect()["undo"].as_u64().unwrap(), undo + 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        }
    }

    #[test]
    fn hierarchical_loop_mirror_union_budget_counts_both_strips_without_partial_refinement() {
        use solidcraft_feature_forms::{Cage, hierarchy::Hierarchy};
        use solidcraft_kernel::api::Vec3;
        let mut s = symmetric_loop_fixture(0, false);
        let mut definition = s.forms_prototype.as_ref().unwrap().definition();
        let cage = Cage {
            points: (0..=128).flat_map(|y| (0..=2).map(move |x| Vec3::new(f64::from(x) - 1.0, f64::from(y), 0.0))).collect(),
            faces: (0..128).flat_map(|y| (0..2).map(move |x| vec![3 * y + x, 3 * y + x + 1, 3 * (y + 1) + x + 1, 3 * (y + 1) + x])).collect(),
            ..Default::default()
        };
        definition.symmetry = Some(solidcraft_feature_forms::symmetry::Symmetry::new(&cage, 0).unwrap());
        definition.hierarchy = Some(Hierarchy::new(cage.clone()).unwrap());
        definition.cage = cage;
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 0, None).unwrap()));
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        let refusal = s.execute("form.prototype.insert_loop", &json!({"edge":[0,1],"fraction":0.3})).unwrap_err();
        assert!(refusal.to_string().contains("256 unique"), "{refusal}");
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
    }

    fn aligned_loop_fixture() -> (Session, [usize; 2]) {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,4,1],"segments":[2,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[1],"counts":[2,2]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let vertex = *f.hierarchy.as_ref().unwrap().controls.iter().find(|(_, birth)| **birth == 1).unwrap().0;
        let p = f.control_positions()[vertex] + Vec3::new(0.0, 0.0, 0.08);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]]})).unwrap();
        let sides = s.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().parameter_sides().unwrap();
        let seed = sides.iter().find(|leaf| leaf.id == 0).unwrap().sides[3][0].edge;
        (s, seed)
    }

    #[test]
    fn insert_loop_contract_accepts_legacy_edges_and_requires_one_unambiguous_seed() {
        let legacy = serde_json::from_value::<params::InsertLoop>(json!({"edge":[2,1]})).unwrap();
        let params::InsertLoop::Edge(legacy) = legacy else { panic!("legacy edge shape must remain valid") };
        assert_eq!(legacy.edge, [2, 1]);
        assert_eq!(legacy.fraction, 0.5);
        let face = serde_json::from_value::<params::InsertLoop>(json!({"face":1,"axis":0,"tolerance":0.05})).unwrap();
        let params::InsertLoop::Face(face) = face else { panic!("face/axis must use its own seed") };
        assert_eq!((face.face, face.axis, face.tolerance), (1, 0, Some(0.05)));
        for invalid in [json!({"edge":[2,1],"face":1,"axis":0}), json!({"face":1,"axis":0,"fraction":0.5}), json!({"face":1})] {
            assert!(serde_json::from_value::<params::InsertLoop>(invalid).is_err());
        }
    }
    #[test]
    fn hierarchical_loop_aligned_t_continuation_reuses_fine_seams_and_preserves_history_and_placement() {
        for (placed, fraction) in [(false, 0.25), (true, 0.25), (false, 0.5), (true, 0.5)] {
            let (mut s, seed) = aligned_loop_fixture();
            if placed {
                let matrix = crate::doc::rigid(Vec3::new(12.0, -4.0, 9.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.7);
                s.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
            }
            let f = s.forms_prototype.as_ref().unwrap();
            let before = f.definition();
            let old = before.hierarchy.as_ref().unwrap();
            let plan = old.aligned_loop(seed, fraction).unwrap();
            assert_eq!(plan.existing_edges.len(), if fraction == 0.5 { 2 } else { 0 });
            let undo = f.inspect()["undo"].as_u64().unwrap();
            let curves =
                crate::doc::forms::edge_curves(&before, 0.01, &plan.points.iter().map(|point| point.source_edge).collect::<Vec<_>>()).unwrap();
            let targets: Vec<_> = curves.iter().zip(&plan.points).map(|(curve, point)| curve.at(point.fraction).unwrap()).collect();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":fraction})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            let h = after.hierarchy.as_ref().unwrap();
            assert_eq!(h.evaluate().unwrap(), old.evaluate().unwrap().refined(h.depth - old.depth).unwrap());
            assert_eq!(&h.details[..old.details.len()], old.details.as_slice());
            assert_eq!(after.placement, before.placement);
            assert_eq!(h.leaves.iter().filter(|leaf| leaf.active).count(), if fraction == 0.5 { 6 } else { 8 });
            let ids = h.aligned_loop_vertices(&plan.points).unwrap();
            for ((point, &id), target) in plan.points.iter().zip(&ids).zip(targets) {
                assert!(f.surface.vertices[id].dist(target) <= 0.01);
                if let Some(old) = point.existing {
                    assert_eq!(old, id);
                }
            }
            let layout = h.layout().unwrap();
            for edge in &plan.existing_edges {
                assert!(layout.paths.iter().any(|(other, _)| other == edge));
            }
            assert_eq!(f.inspect()["undo"].as_u64().unwrap(), undo + 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
            let decoded = serde_json::from_slice(&serde_json::to_vec(&after).unwrap()).unwrap();
            assert_eq!(crate::forms_prototype::Form::from_definition(decoded, 0, None).unwrap().definition(), after);
        }
    }
    #[test]
    fn hierarchical_loop_aligned_mixed_depth_closed_and_mirrored_plans_do_not_balance_extra_faces() {
        for symmetric in [false, true] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
            if symmetric {
                s.execute("form.prototype.symmetry", &json!({"axis":2})).unwrap();
            }
            s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let before = f.definition();
            let h = before.hierarchy.as_ref().unwrap();
            let face = f.logical.faces.iter().find(|face| face.len() > 4).unwrap();
            let seed = [face[0], face[1]];
            let mut cuts = h.aligned_loop(seed, 0.5).unwrap().cuts;
            if let Some(symmetry) = &before.symmetry {
                cuts.extend(h.aligned_loop(seed.map(|id| symmetry.partners[id]), 0.5).unwrap().cuts);
            }
            let unique: std::collections::BTreeSet<_> = cuts.iter().map(|cut| (cut.parent, cut.axis, cut.coordinate)).collect();
            let active = h.leaves.iter().filter(|leaf| leaf.active).count();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.5})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let h = f.hierarchy.as_ref().unwrap();
            assert_eq!(h.leaves.iter().filter(|leaf| leaf.active).count(), active + unique.len());
            assert_eq!(h.base, before.hierarchy.as_ref().unwrap().base);
            if let Some(symmetry) = &f.symmetry {
                symmetry.validate_reflection(&f.cage).unwrap();
            }
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }
    #[test]
    fn hierarchical_loop_aligned_mixed_depth_match_keeps_original_g0_g1_g2_native_stations() {
        for order in [0, 1, 2] {
            let (mut s, _, _) = matched_extrusion_case(order, false);
            s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let before = f.definition();
            let h = before.hierarchy.as_ref().unwrap();
            let sides = h.parameter_sides().unwrap();
            let coarse = sides.iter().find(|leaf| leaf.id == 1).unwrap();
            let seed = coarse.sides[1][0].edge;
            let plan = h.aligned_loop(seed, 0.5).unwrap();
            assert!(!plan.existing_edges.is_empty());
            let old = before.matching.as_ref().unwrap();
            let old_ring = crate::doc::forms::match_openings(&before.cage, Some(h)).unwrap().remove(0);
            let undo = f.inspect()["undo"].as_u64().unwrap();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.5})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            let matching = f.matching.as_ref().unwrap();
            let new_ring = crate::doc::forms::match_openings(&after.cage, after.hierarchy.as_ref()).unwrap().remove(0);
            assert_eq!(matching.source, old.source);
            assert_eq!(matching.binding, old.binding);
            for (&vertex, coordinate) in old_ring.iter().zip(&old.coordinates) {
                let index = new_ring.iter().position(|&id| id == vertex).unwrap();
                assert_eq!(&matching.coordinates[index], coordinate, "G{order}: reused rim controls keep their original native station");
            }
            let report = f.match_report.as_ref().unwrap();
            assert!(report.position_mm <= matching.config.tolerances.position_mm);
            if order > 0 {
                assert!(report.tangent_deg <= matching.config.tolerances.tangent_deg);
            }
            if order == 2 {
                assert!(report.curvature_relative <= matching.config.tolerances.curvature_relative);
            }
            assert_eq!(f.inspect()["undo"].as_u64().unwrap(), undo + 1);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        }
    }

    fn aligned_match_seam_band(cage: &solidcraft_feature_forms::Cage, rim: &[usize], rows: usize) -> std::collections::BTreeSet<usize> {
        let edges = cage.edges().unwrap();
        let mut band: std::collections::BTreeSet<_> = rim.iter().copied().collect();
        for _ in 0..rows {
            let mut next = band.clone();
            for &[a, b] in &edges {
                if band.contains(&a) || band.contains(&b) {
                    next.extend([a, b]);
                }
            }
            band = next;
        }
        band
    }

    fn refine_aligned_match_and_sculpt(s: &mut Session, sculpt_face: usize, order: usize, amount: f64) -> [usize; 2] {
        assert!(sculpt_face > 1, "keep the original refinement root and adjacent coarse seed");
        let f = s.forms_prototype.as_ref().unwrap();
        // One subdivision step retains old IDs, appends edge points, then
        // appends face points in source face order. Refine an interior face
        // as well as root 0 so the sculpt uses a genuinely new control.
        let control = f.cage.points.len() + f.cage.edges().unwrap().len() + sculpt_face;
        s.execute("form.prototype.refine", &json!({"faces":[0,sculpt_face],"counts":[2,2]}))
            .unwrap_or_else(|error| panic!("G{order} initial mixed-depth refinement: {error}"));
        let f = s.forms_prototype.as_ref().unwrap();
        let h = f.hierarchy.as_ref().unwrap();
        assert_eq!(h.depth, 1);
        assert_eq!(h.controls.get(&control), Some(&1));
        let rim = crate::doc::forms::match_openings(&f.cage, Some(h)).unwrap().remove(0);
        assert_eq!(rim.len(), 32);
        assert!(!aligned_match_seam_band(&f.cage, &rim, 2).contains(&control), "the fine sculpt must lie beyond both inward seam rows");
        let rest = f.control_positions()[control];
        let evaluated_rest = f.surface.vertices[control];
        let old_detail = h.details[1].iter().find(|d| d.vertex == control).map_or(Vec3::ZERO, |d| d.delta);
        let target = rest + Vec3::Z * amount;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[control],"positions":[[target.x,target.y,target.z]]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert!(f.control_positions()[control].dist(target) < 1e-8, "G{order}: the edit must first reach the fine control");
        let source = f.definition();
        let (resolved, report) = source
            .matching
            .as_ref()
            .unwrap()
            .recompute(&source, &match_state(s).unwrap(), 0.01)
            .unwrap_or_else(|error| panic!("G{order} sculpted baseline Match: {error}"));
        s.forms_prototype.as_mut().unwrap().refresh_match_preview(resolved, report).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let h = f.hierarchy.as_ref().unwrap();
        let detail = h.details[1].iter().find(|d| d.vertex == control).unwrap();
        assert!((detail.delta - old_detail).dist(Vec3::Z * amount) < 1e-8, "G{order}: retain the authored fine detail after Match");
        assert!(f.control_positions()[control].dist(target) < 1e-8, "G{order}: Match must retain the interior control target");
        assert!(f.surface.vertices[control].dist(evaluated_rest) > 0.001, "G{order}: the source baseline must retain a real evaluated fine sculpt");
        let sides = h.parameter_sides().unwrap();
        sides.iter().find(|leaf| leaf.id == 1).unwrap().sides[1][0].edge
    }

    #[cfg(feature = "solidcore")]
    fn curved_aligned_loop_match_fixture(order: usize) -> (Session, [usize; 2]) {
        use solidcraft_geom::bspline::NurbsSurface;
        let mut s = Session::default();
        // The pinned 5Ã—5 cage is a uniform cubic tensor spline. At each
        // endpoint reflect the first interior coefficient through the endpoint.
        // The extended interior cubic mask then reduces to the open boundary
        // mask on the rim and the pinned mask at corners. A polynomial through
        // the unextended control points is a different surface.
        let coordinates = [-6.0, -4.0, -2.0, 0.0, 2.0, 4.0, 6.0];
        let squares = [28.0, 16.0, 4.0, 0.0, 4.0, 16.0, 28.0];
        let points: Vec<_> =
            (0..7).flat_map(|v| (0..7).map(move |u| Vec3::new(coordinates[u], coordinates[v], 0.005 * squares[u] + 0.004 * squares[v]))).collect();
        let knots: Vec<_> = (-3..=7).map(|i| f64::from(i) / 4.0).collect();
        let patch = NurbsSurface::new([3, 3], [knots.clone(), knots], &points, &[1.0; 49]).unwrap();
        assert!(patch.eval(0.1, 0.2).unwrap().z > patch.eval(0.5, 0.5).unwrap().z + 0.05);
        let body = crate::kernel::nurbs_sheet(&patch).unwrap();
        let step = crate::kernel::step_export(&[&body], "SolidCraft").unwrap();
        let id = s
            .doc_mut()
            .add_feature(
                crate::doc::FeatureKind::Import {
                    file: "original-cubic-support.step".into(),
                    step: step.into(),
                    components: vec![],
                    skip: vec![],
                    records: None,
                    body_index: None,
                },
                Some("CurvedSupport"),
            )
            .unwrap();
        s.doc_mut().feature_mut(id).unwrap().body_names = vec!["CurvedSupport".into()];
        s.refresh();
        assert!(s.model.result(id).unwrap().error.is_none());
        assert!(
            s.model.state().body("CurvedSupport").unwrap().body.planar_face(0).is_none(),
            "the native source must remain curved after STEP roundtrip"
        );
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":1})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let ids: Vec<_> = (0..f.cage.points.len()).collect();
        let positions: Vec<_> = f.cage.points.iter().map(|p| [p.x, p.y, 0.005 * p.x * p.x + 0.004 * p.y * p.y]).collect();
        s.execute("form.prototype.set_vertices", &json!({"vertices":ids,"positions":positions})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let ring = crate::doc::forms::match_openings(&f.cage, None).unwrap().remove(0);
        s.execute("form.prototype.match", &json!({"body":"CurvedSupport","face":0,"edge":[ring[0],ring[1]],"order":order}))
            .unwrap_or_else(|error| panic!("G{order} initial cornered Match: {error}"));
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.vertex_creases.iter().filter(|v| v.sharpness == 10.0 && ring.contains(&v.vertex)).count(), 4);
        // Root 5 is interior to the 4Ã—4 grid. Its fine face point is
        // three control edges from the nearest rim vertex.
        let seed = refine_aligned_match_and_sculpt(&mut s, 5, order, 0.025);
        (s, seed)
    }

    fn aligned_old_seam_view(before: &crate::doc::forms::Definition, after: &crate::doc::forms::Definition) -> crate::doc::forms::Definition {
        let mut view = after.clone();
        // The actual continued evaluator/Matching basis remains authoritative.
        // Restore only original logical regions so their exact old restrictions
        // can still be requested after insertion splits those visible edges.
        view.hierarchy.as_mut().unwrap().leaves = before.hierarchy.as_ref().unwrap().leaves.clone();
        assert_eq!(view.hierarchy.as_ref().unwrap().evaluate().unwrap(), after.cage);
        view
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn hierarchical_loop_aligned_quarter_sculpted_cornered_support_preserves_actual_old_cad_seams() {
        for order in [1, 2] {
            let (mut s, seed) = curved_aligned_loop_match_fixture(order);
            let f = s.forms_prototype.as_ref().unwrap();
            let before = f.definition();
            let old = before.hierarchy.as_ref().unwrap();
            let plan = old.aligned_loop(seed, 0.25).unwrap();
            let refined = old.split_at(&plan.cuts).unwrap();
            assert_eq!(old.depth, 1);
            assert_eq!(refined.depth, 2, "this fixture must raise the evaluator depth");
            let old_edges: Vec<_> = old.layout().unwrap().paths.iter().map(|(edge, _)| *edge).collect();
            let old_curves = crate::doc::forms::edge_curves(&before, 0.01, &old_edges).unwrap();
            let anchors = f.surface.vertices.clone();
            let undo = f.inspect()["undo"].as_u64().unwrap();
            let expected =
                if order == 2 { solidcraft_feature_forms::matching::refine_g2(&before.cage, 1).unwrap() } else { before.cage.refined(1).unwrap() };
            if order == 2 {
                let ordinary = before.cage.refined(1).unwrap();
                assert_eq!(
                    solidcraft_feature_forms::matching::quadratic_extension(&before.cage).unwrap(),
                    before.cage,
                    "a rectangular native rim exercises pinned-corner G2, not a ghost ring"
                );
                assert_eq!(expected, ordinary);
            }
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.25})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            f.verify_aligned_continuation(&before).unwrap();
            let h = after.hierarchy.as_ref().unwrap();
            assert_eq!(&h.details[..old.details.len()], old.details.as_slice());
            for (&id, &birth) in &old.controls {
                assert_eq!(h.controls.get(&id), Some(&birth));
                assert!(f.surface.vertices[id].dist(anchors[id]) < 1e-7, "G{order}: original evaluated control {id}");
            }
            for (a, b) in after.cage.points.iter().zip(&expected.points) {
                assert!(a.dist(*b) < 1e-8);
            }
            // The independent seam oracle is fitted CAD from actual old and
            // Match-continued sources, never ordinary hierarchy refinement.
            let view = aligned_old_seam_view(&before, &after);
            let next_curves = crate::doc::forms::edge_curves(&view, 0.01, &old_edges).unwrap();
            for (a, b) in old_curves.iter().zip(&next_curves) {
                for index in 0..=40 {
                    let t = index as f64 / 40.0;
                    assert!(a.at(t).unwrap().dist(b.at(t).unwrap()) < 1e-8, "G{order}: original CAD restriction {:?} t={t}", a.edge);
                }
            }
            let old_matching = before.matching.as_ref().unwrap();
            let matching = after.matching.as_ref().unwrap();
            assert_eq!(matching.source, old_matching.source);
            assert_eq!(matching.binding, old_matching.binding);
            let old_ring = crate::doc::forms::match_openings(&before.cage, Some(old)).unwrap().remove(0);
            let ring = crate::doc::forms::match_openings(&after.cage, Some(h)).unwrap().remove(0);
            for (&id, coordinate) in old_ring.iter().zip(&old_matching.coordinates) {
                let at = ring.iter().position(|&other| other == id).unwrap();
                assert_eq!(&matching.coordinates[at], coordinate);
            }
            let report = f.match_report.as_ref().unwrap();
            assert!(report.position_mm <= matching.config.tolerances.position_mm);
            assert!(report.tangent_deg <= matching.config.tolerances.tangent_deg);
            if order == 2 {
                assert!(report.curvature_relative <= matching.config.tolerances.curvature_relative);
            }
            assert_eq!(f.inspect()["undo"].as_u64(), Some(undo + 1));
            let restored = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
            assert_eq!(restored.forms_prototype.as_ref().unwrap().definition(), after);
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        }
    }

    #[test]
    fn aligned_tensor_coefficient_certificate_covers_interior_without_sampling_and_keeps_rational_basis_exact() {
        use solidcraft_geom::bspline::NurbsSurface;
        let points: Vec<_> = (0..4).flat_map(|v| (0..4).map(move |u| Vec3::new(u as f64, v as f64, 0.0))).collect();
        let mut weights = vec![1.0; 16];
        weights[5] = 2.0;
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]];
        let original = NurbsSurface::new([3, 3], knots.clone(), &points, &weights).unwrap();
        assert!(crate::forms_prototype::Form::aligned_surface_difference_bound(&original, &original).unwrap() < 1e-12);
        let mut changed = points.clone();
        changed[5].z = 0.02;
        let changed = NurbsSurface::new([3, 3], knots.clone(), &changed, &weights).unwrap();
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            assert_eq!(original.eval(u, v).unwrap(), changed.eval(u, v).unwrap());
        }
        let bound = crate::forms_prototype::Form::aligned_surface_difference_bound(&original, &changed).unwrap();
        assert!((0.02..0.020000000001).contains(&bound), "the coefficient certificate is uniform even when all corner witnesses agree");
        assert!(original.eval(0.4, 0.4).unwrap().dist(changed.eval(0.4, 0.4).unwrap()) > 0.001);
        let mut changed_weights = weights.clone();
        changed_weights[5] = f64::from_bits(changed_weights[5].to_bits() + 1);
        let changed_weight = NurbsSurface::new([3, 3], knots.clone(), &points, &changed_weights).unwrap();
        assert!(
            crate::forms_prototype::Form::aligned_surface_difference_bound(&original, &changed_weight).is_err(),
            "nearby rational weights are not the same basis"
        );
        let reparameterized = NurbsSurface::new([3, 3], [knots[0].iter().map(|u| u + 2.0).collect(), knots[1].clone()], &points, &weights).unwrap();
        assert!(crate::forms_prototype::Form::aligned_surface_difference_bound(&original, &reparameterized).is_err());
    }

    fn smooth_circular_aligned_match_fixture(order: usize) -> (Session, [usize; 2]) {
        use solidcraft_feature_forms::primitives::Parameters;
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius":1,"height":1,"body_name":"RoundSupport"})).unwrap();
        let body = s.model.state().body("RoundSupport").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&face| body.planar_face(face).is_some_and(|plane| plane.normal().dot(Vec3::Z) > 0.99)).unwrap();
        let parameters = Parameters { kind: "cylinder".into(), dimensions: [2.0; 3], segments: [2, 3, 1], ..Default::default() };
        let closed = parameters.build().unwrap();
        let removed: Vec<_> =
            closed.faces.iter().enumerate().filter_map(|(id, face)| face.iter().all(|&v| closed.points[v].z == 1.0).then_some(id)).collect();
        let cage = closed.delete_faces(&removed).unwrap();
        let ring = cage.boundary_loops().unwrap().remove(0);
        assert_eq!(ring.len(), 16);
        let definition = crate::doc::forms::Definition {
            cage,
            parameters,
            imported: None,
            pipe: None,
            profile: None,
            matching: None,
            symmetry: None,
            hierarchy: None,
            placement: Default::default(),
            frozen: Default::default(),
            result: None,
        };
        s.forms_prototype = Some(Box::new(crate::forms_prototype::Form::from_definition(definition, 0, None).unwrap()));
        s.execute("form.prototype.match", &json!({"body":"RoundSupport","face":top,"edge":[ring[0],ring[1]],"order":order})).unwrap();
        if order == 2 {
            let f = s.forms_prototype.as_ref().unwrap();
            assert!(
                solidcraft_feature_forms::matching::quadratic_extension(&f.cage).unwrap().points.len() > f.cage.points.len(),
                "the circular opening must really use ghost continuation"
            );
        }
        // Root 0 starts at the top opening. Its first non-rim child can
        // still be one of the controls that Match solves. Use the centre of
        // a separate coarse face entirely beyond the first inward row.
        let f = s.forms_prototype.as_ref().unwrap();
        let rim = crate::doc::forms::match_openings(&f.cage, None).unwrap().remove(0);
        let band = aligned_match_seam_band(&f.cage, &rim, 1);
        let sculpt_face = f.cage.faces.iter().enumerate().find(|(id, face)| *id > 1 && face.iter().all(|v| !band.contains(v))).unwrap().0;
        let seed = refine_aligned_match_and_sculpt(&mut s, sculpt_face, order, 0.015);
        (s, seed)
    }
    #[test]
    fn hierarchical_loop_aligned_smooth_circular_g2_quarter_preserves_real_continuation_and_old_cad_seams() {
        for order in [1, 2] {
            let (mut s, seed) = smooth_circular_aligned_match_fixture(order);
            let f = s.forms_prototype.as_ref().unwrap();
            let before = f.definition();
            let old = before.hierarchy.as_ref().unwrap();
            let plan = old.aligned_loop(seed, 0.25).unwrap();
            let proposed = old.split_at(&plan.cuts).unwrap();
            assert_eq!((old.depth, proposed.depth), (1, 2));
            let expected =
                if order == 2 { solidcraft_feature_forms::matching::refine_g2(&before.cage, 1).unwrap() } else { before.cage.refined(1).unwrap() };
            if order == 2 {
                assert!(expected.points.iter().zip(before.cage.refined(1).unwrap().points).any(|(a, b)| a.dist(b) > 1e-10));
            }
            let edges: Vec<_> = old.layout().unwrap().paths.iter().map(|(edge, _)| *edge).collect();
            let curves = crate::doc::forms::edge_curves(&before, 0.01, &edges).unwrap();
            let undo = f.inspect()["undo"].as_u64().unwrap();
            s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.25})).unwrap();
            let f = s.forms_prototype.as_ref().unwrap();
            let after = f.definition();
            f.verify_aligned_continuation(&before).unwrap();
            assert_eq!(&after.hierarchy.as_ref().unwrap().details[..old.details.len()], old.details.as_slice());
            assert_eq!(crate::doc::forms::match_openings(&after.cage, after.hierarchy.as_ref()).unwrap()[0].len(), 64);
            let view = aligned_old_seam_view(&before, &after);
            let actual = crate::doc::forms::edge_curves(&view, 0.01, &edges).unwrap();
            for (a, b) in curves.iter().zip(&actual) {
                for index in 0..=40 {
                    let t = index as f64 / 40.0;
                    let residual = a.at(t).unwrap().dist(b.at(t).unwrap());
                    assert!(residual < 1e-8, "smooth G{order}: original CAD restriction {:?} t={t}, residual {residual:.12} mm", a.edge);
                }
            }
            let old_matching = before.matching.as_ref().unwrap();
            let matching = after.matching.as_ref().unwrap();
            assert_eq!(matching.source, old_matching.source);
            assert_eq!(matching.binding, old_matching.binding);
            let old_ring = crate::doc::forms::match_openings(&before.cage, Some(old)).unwrap().remove(0);
            let ring = crate::doc::forms::match_openings(&after.cage, after.hierarchy.as_ref()).unwrap().remove(0);
            for (&id, coordinate) in old_ring.iter().zip(&old_matching.coordinates) {
                let at = ring.iter().position(|&v| v == id).unwrap();
                assert_eq!(&matching.coordinates[at], coordinate);
            }
            assert!(f.match_report.as_ref().unwrap().meets_tolerances(&matching.config));
            let restored = crate::recovery::restore_bytes(&crate::recovery::capture_bytes(&s).unwrap(), None).unwrap();
            let saved = restored.forms_prototype.as_ref().unwrap().definition();
            assert_eq!(saved, after);
            let state = match_state(&restored).unwrap();
            let (recomputed, report) = saved.matching.as_ref().unwrap().recompute(&saved, &state, 0.01).unwrap();
            assert_eq!(recomputed, saved, "unchanged support must retain the authored CAD chart after reopening");
            assert!(report.meets_tolerances(&saved.matching.as_ref().unwrap().config));
            if order == 1 {
                // An actual fine detail changes the current evaluator rather
                // than being hidden by the old fitted surface recipe.
                let mut sculpted = saved.clone();
                let hierarchy = sculpted.hierarchy.as_ref().unwrap();
                let rim = crate::doc::forms::match_openings(&sculpted.cage, Some(hierarchy)).unwrap().remove(0);
                let band = aligned_match_seam_band(&sculpted.cage, &rim, 2);
                let vertex = (before.cage.points.len()..sculpted.cage.points.len()).find(|id| !band.contains(id)).unwrap();
                sculpted.cage.points[vertex].z += 0.005;
                sculpted.hierarchy = Some(hierarchy.with_evaluator(&sculpted.cage).unwrap());
                let (updated, _) = sculpted.matching.as_ref().unwrap().recompute(&sculpted, &state, 0.01).unwrap();
                assert!(updated.cage.points[vertex].dist(sculpted.cage.points[vertex]) < 1e-8);
                let saved_match = serde_json::to_value(updated.matching.as_ref().unwrap()).unwrap();
                assert!(saved_match.get("continued_surface").is_none(), "later fine sculpt uses a newly qualified current evaluator fit");
            }
            assert_eq!(f.inspect()["undo"].as_u64(), Some(undo + 1));
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        }
    }

    #[test]
    fn hierarchical_loop_aligned_preservation_guard_rejects_an_unselected_old_control_correction() {
        let (s, seed) = aligned_loop_fixture();
        let f = s.forms_prototype.as_ref().unwrap();
        let before = f.definition();
        let h = before.hierarchy.as_ref().unwrap();
        let plan = h.aligned_loop(seed, 0.25).unwrap();
        let refined = h.split_at(&plan.cuts).unwrap();
        let mut after = before.clone();
        after.cage = refined.evaluate().unwrap();
        after.hierarchy = Some(refined);
        let candidate = crate::forms_prototype::Form::from_definition(after.clone(), 0, None).unwrap();
        candidate.verify_aligned_continuation(&before).unwrap();
        let inserted: std::collections::BTreeSet<_> =
            candidate.hierarchy.as_ref().unwrap().aligned_loop_vertices(&plan.points).unwrap().into_iter().collect();
        let old = *h.controls.keys().find(|id| !inserted.contains(id)).unwrap();
        after.cage.points[old] += Vec3::Z * 0.001;
        after.hierarchy = Some(after.hierarchy.as_ref().unwrap().with_evaluator(&after.cage).unwrap());
        let moved = crate::forms_prototype::Form::from_definition(after, 0, None).unwrap();
        assert!(moved.verify_aligned_continuation(&before).is_err(), "a passing target residual cannot hide another original control moving");
    }

    #[test]
    fn hierarchical_loop_aligned_conflicting_mirror_and_subgrid_fraction_refuse_atomically() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let seed = {
            let c = f.hierarchy.as_ref().unwrap().leaf_corners().unwrap()[4].unwrap();
            [c[0], c[1]]
        };
        assert!(f.logical.faces.iter().any(|face| face.len() > 4));
        let before = f.definition();
        let inspect = f.inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        for fraction in [0.25, 1.0 / 32.0, 0.0, 1.0] {
            assert!(s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":fraction})).is_err());
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), inspect);
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        }
        // A refusal must not poison the next supported self-mirrored station.
        s.execute("form.prototype.insert_loop", &json!({"edge":seed,"fraction":0.5})).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
    }
    fn insert_records(form: &crate::forms_prototype::Form, face: usize) -> (Value, usize, usize) {
        let h = form.hierarchy.clone().unwrap_or_else(|| solidcraft_feature_forms::hierarchy::Hierarchy::new(form.cage.clone()).unwrap());
        let f = &form.logical.faces[face];
        let edges: Vec<_> = f.iter().zip(f.iter().cycle().skip(1)).take(f.len()).map(|(&a, &b)| [a, b]).collect();
        for &first in &edges {
            for &second in &edges {
                if let Ok((parent, axis)) = h.insert_target(first, second) {
                    return (json!({"points":[{"edge":first,"fraction":0.3},{"edge":second,"fraction":0.65}]}), parent, axis);
                }
            }
        }
        panic!("fixture has no supported opposite-edge insertion route")
    }
    #[test]
    fn exact_insert_points_ignore_preview_quality_and_keep_reverse_parameter_undo_and_reopen() {
        use solidcraft_kernel::api::Vec3;
        let mut outputs = Vec::new();
        for (levels, reverse) in [(0, false), (3, false), (3, true)] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":levels})).unwrap();
            let p = s.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::new(2.0, 0.0, 3.0);
            s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[p.x,p.y,p.z]]})).unwrap();
            let before = s.forms_prototype.as_ref().unwrap().definition();
            let depth = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
            let (mut parameters, parent, axis) = insert_records(s.forms_prototype.as_ref().unwrap(), 0);
            let records: params::InsertPoints = serde_json::from_value(parameters.clone()).unwrap();
            let curves = crate::doc::forms::edge_curves(&before, 0.01, &records.points.iter().map(|p| p.edge).collect::<Vec<_>>()).unwrap();
            let targets: Vec<_> = curves.iter().zip(&records.points).map(|(curve, record)| curve.at(record.fraction).unwrap()).collect();
            if reverse {
                for record in parameters["points"].as_array_mut().unwrap() {
                    record["edge"].as_array_mut().unwrap().reverse();
                }
            }
            s.execute("form.prototype.insert_points", &parameters).unwrap();
            let form = s.forms_prototype.as_ref().unwrap();
            assert_eq!(form.inspect()["undo"].as_u64().unwrap(), depth + 1);
            let endpoints = form.hierarchy.as_ref().unwrap().seam_endpoints(parent, axis).unwrap();
            for target in targets {
                assert!(endpoints.iter().any(|&id| form.surface.vertices[id].dist(target) < 1e-8));
            }
            let after = form.definition();
            assert_eq!(after.cage.faces.len(), 24);
            assert_eq!(after.cage.points.len(), 26);
            assert_eq!(after.hierarchy.as_ref().unwrap().leaves.iter().filter(|leaf| leaf.active).count(), 7);
            outputs.push(after.clone());
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
            let feature = s.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
            assert!(s.model.result(feature).unwrap().error.is_none());
            let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
            let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
            reopened.execute("form.edit", &json!({"feature":feature})).unwrap();
            assert_eq!(reopened.forms_prototype.as_ref().unwrap().definition(), after);
        }
        for other in &outputs[1..] {
            assert_eq!(outputs[0].cage.faces, other.cage.faces);
            for (a, b) in outputs[0].cage.points.iter().zip(&other.cage.points) {
                assert!(a.dist(*b) < 1e-8, "preview quality changed authored insertion geometry");
            }
            assert_eq!(outputs[0].hierarchy.as_ref().unwrap().leaves, other.hierarchy.as_ref().unwrap().leaves);
        }
    }
    #[test]
    fn exact_insert_points_preserve_original_matched_basis_coordinates_and_fail_atomically() {
        for order in [0, 1, 2] {
            for refined in [false, true] {
                let (mut s, face, _) = matched_extrusion_case(order, refined);
                let before = s.forms_prototype.as_ref().unwrap().definition();
                let matching = before.matching.as_ref().unwrap();
                let coordinates = matching.coordinates.clone();
                let depth = s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
                let (parameters, parent, axis) = insert_records(s.forms_prototype.as_ref().unwrap(), face);
                let records: params::InsertPoints = serde_json::from_value(parameters.clone()).unwrap();
                let original_curves =
                    crate::doc::forms::edge_curves(&before, 0.01, &records.points.iter().map(|p| p.edge).collect::<Vec<_>>()).unwrap();
                let targets: Vec<_> = original_curves.iter().zip(&records.points).map(|(curve, point)| curve.at(point.fraction).unwrap()).collect();
                s.execute("form.prototype.insert_points", &parameters).unwrap();
                let after = s.forms_prototype.as_ref().unwrap();
                assert_eq!(after.inspect()["undo"].as_u64().unwrap(), depth + 1);
                assert!(after.match_report.as_ref().unwrap().position_mm <= matching.config.tolerances.position_mm);
                let updated = after.matching.as_ref().unwrap();
                let endpoints = after.hierarchy.as_ref().unwrap().seam_endpoints(parent, axis).unwrap();
                for target in targets {
                    assert!(
                        endpoints.iter().any(|&id| after.surface.vertices[id].dist(target) <= 0.01),
                        "Match must retain the authored insertion endpoint within the CAD tolerance"
                    );
                }
                // Refinement can add stations, but original named curve coordinates remain.
                for coordinate in &coordinates {
                    assert!(updated.coordinates.contains(coordinate));
                }
                let valid = after.inspect();
                let recovery = crate::recovery::capture_bytes(&s).unwrap();
                assert!(
                    s.execute(
                        "form.prototype.insert_points",
                        &json!({"points":[{"edge":[99999,99998],"fraction":0.3},{"edge":[99997,99996],"fraction":0.65}]})
                    )
                    .is_err()
                );
                assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), valid);
                assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
                let after = s.forms_prototype.as_ref().unwrap().definition();
                s.execute("form.prototype.undo", &json!({})).unwrap();
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
                s.execute("form.prototype.redo", &json!({})).unwrap();
                assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
            }
        }
    }
    #[test]
    fn exact_insert_points_refuse_endpoint_nonfinite_and_malformed_records_atomically() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1]})).unwrap();
        let face = s.forms_prototype.as_ref().unwrap().cage.faces[0].clone();
        let first = [face[0], face[1]];
        let second = [face[2], face[3]];
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let recovery = crate::recovery::capture_bytes(&s).unwrap();
        for fraction in [0.0, 1.0, f64::NAN, f64::INFINITY, -0.1] {
            assert!(s.forms_prototype.as_mut().unwrap().insert_points(&[(first, fraction), (second, 0.65)], None, 0.01).is_err());
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
        }
        for points in [json!([]), json!([{"edge":first,"fraction":0.3}]), json!([{"edge":first,"fraction":0.3},{"edge":first,"fraction":0.65}])] {
            assert!(s.execute("form.prototype.insert_points", &json!({"points":points})).is_err());
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        }
        assert!(
            s.execute(
                "form.prototype.insert_points",
                &json!({"points":[{"edge":first,"fraction":0.3},{"edge":second,"fraction":0.65}],"tolerance":0.0})
            )
            .is_err()
        );
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        s.execute("form.prototype.topology", &json!({"tool":"dissolve","edges":[first]})).unwrap();
        let dissolved = s.forms_prototype.as_ref().unwrap().inspect();
        let form = s.forms_prototype.as_ref().unwrap();
        let ngon = form.logical.faces.iter().find(|face| face.len() > 4).unwrap();
        let first = [ngon[0], ngon[1]];
        let second = [ngon[2], ngon[3]];
        assert!(form.cage.faces.iter().all(|face| face.len() == 4), "logical dissolution retains the quad evaluator");
        let curves = crate::forms_prototype::insertion_curves(&s, 0.01, &[first, second]).unwrap();
        assert_eq!(curves.len(), 2);
        assert!(curves.iter().all(|curve| curve.at(0.3).unwrap().is_finite()));
        assert!(
            s.execute("form.prototype.insert_points", &json!({"points":[{"edge":first,"fraction":0.3},{"edge":second,"fraction":0.65}]})).is_err()
        );
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), dissolved, "ordinary n-gon source queries must not broaden Insert Point topology");
    }
    #[test]
    fn exact_insert_points_follow_support_recompute_before_insertion_and_after_saved_reopen() {
        let (mut s, face, _) = matched_extrusion_case(1, false);
        let support = s.model.state().bodies[0].feature;
        let original = s.forms_prototype.as_ref().unwrap().definition();
        let (parameters, _, _) = insert_records(s.forms_prototype.as_ref().unwrap(), face);
        let coordinates = original.matching.as_ref().unwrap().coordinates.clone();
        let set_height = |session: &mut Session, height: &str| {
            let feature = session.doc_mut().features.iter_mut().find(|feature| feature.id == support).unwrap();
            let crate::doc::FeatureKind::Box { height: stored, .. } = &mut feature.kind else { panic!("support box") };
            *stored = height.into();
            session.refresh();
        };
        set_height(&mut s, "1.2 mm");
        s.execute("form.prototype.insert_points", &parameters).unwrap();
        let inserted = s.forms_prototype.as_ref().unwrap().definition();
        for coordinate in &coordinates {
            assert!(inserted.matching.as_ref().unwrap().coordinates.contains(coordinate));
        }
        assert!(s.forms_prototype.as_ref().unwrap().match_report.as_ref().unwrap().position_mm <= 0.001);
        let feature = s.execute("form.prototype.commit", &json!({"operation":"new","tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        let mut s = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design(s.doc.as_ref()).unwrap()).unwrap());
        set_height(&mut s, "1.4 mm");
        assert!(s.model.result(feature).unwrap().error.is_none());
        let body = s.model.state().bodies.iter().find(|body| body.feature == feature).unwrap().body.clone();
        let edges: std::collections::BTreeSet<_> = (0..body.face_count())
            .flat_map(|face| crate::kernel::face_boundaries(&body, face).unwrap().into_iter().flatten())
            .filter_map(|edge| edge.neighbor.is_none().then_some(edge.edge))
            .collect();
        for curve in crate::kernel::edge_geometry(&body, &edges.into_iter().collect::<Vec<_>>()).unwrap() {
            for t in [0.0, 0.3, 0.65, 1.0] {
                assert!((curve.at(t).unwrap().0.z - 0.4).abs() < 0.002);
            }
        }
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().hierarchy.is_some());
    }

    #[test]
    fn surface_extrusion_targets_evaluated_caps_absolutely_and_preserves_one_history_action() {
        use solidcraft_kernel::api::Vec3;
        for (whole, hierarchical, placed) in [(false, false, false), (true, false, false), (false, true, false), (false, true, true)] {
            let mut s = Session::default();
            s.execute(
                "form.prototype.create",
                &json!({"primitive":"face","dimensions":[12,12,1],"segments":if whole {[1,1,1]} else {[2,2,1]},"levels":1}),
            )
            .unwrap();
            let face = if hierarchical {
                s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
                let form = s.forms_prototype.as_ref().unwrap();
                let id = form.hierarchy.as_ref().unwrap().base.faces.len();
                let vertex = form.logical.faces[id][0];
                let p = form.surface.vertices[vertex] + Vec3::Z * 0.03;
                s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]]})).unwrap();
                id
            } else {
                0
            };
            if placed {
                let matrix = crate::doc::rigid(Vec3::new(11.0, -7.0, 9.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.6);
                s.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
            }
            let form = s.forms_prototype.as_ref().unwrap();
            let before = form.definition();
            let recovery = crate::recovery::capture_bytes(&s).unwrap();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let anchors: Vec<_> = form.logical.faces[face].iter().map(|&id| form.surface.vertices[id]).collect();
            let delta = form.placement.vector(Vec3::new(0.2, -0.1, 1.0));
            assert!(
                s.execute("form.prototype.extrude_drag", &json!({"surface":true,"faces":[face],"displacement":[0,0,1],"checkpoint":false})).is_err()
            );
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
            for (checkpoint, distance) in [(true, 2.0), (false, 4.0)] {
                let d = delta * distance;
                s.execute(
                    "form.prototype.extrude_drag",
                    &json!({"surface":true,"faces":[face],"displacement":[d.x,d.y,d.z],"checkpoint":checkpoint}),
                )
                .unwrap();
                let form = s.forms_prototype.as_ref().unwrap();
                for (&id, &anchor) in form.logical.faces[face].iter().zip(&anchors) {
                    assert!(form.surface.vertices[id].dist(anchor + d) < 1e-7, "whole={whole}, hierarchy={hierarchical}, placement={placed}");
                }
                assert_eq!(form.cage.faces.len(), before.cage.faces.len() + 4);
                assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
                assert_eq!(form.placement, before.placement);
            }
            let after = s.forms_prototype.as_ref().unwrap().definition();
            let accepted = crate::recovery::capture_bytes(&s).unwrap();
            for params in [
                json!({"surface":true,"faces":[99999],"displacement":[0,0,5],"checkpoint":false}),
                json!({"faces":[face],"displacement":[0,0,5],"checkpoint":false}),
                json!({"surface":true,"faces":[face],"displacement":[0,0,0],"checkpoint":false}),
            ] {
                assert!(s.execute("form.prototype.extrude_drag", &params).is_err());
                assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), accepted);
            }
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
            s.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
            let decoded = serde_json::from_slice(&serde_json::to_vec(&after).unwrap()).unwrap();
            assert_eq!(crate::forms_prototype::Form::from_definition(decoded, 1, None).unwrap().definition(), after);
        }
        // Omission keeps the existing coefficient-space programmatic contract.
        let args: params::ExtrudeDrag = serde_json::from_value(json!({"faces":[0],"displacement":[0,0,2]})).unwrap();
        assert!(!args.surface);
        let mut raw = Session::default();
        raw.execute("form.prototype.create", &json!({"primitive":"face","segments":[2,2,1],"levels":1})).unwrap();
        let before = raw.forms_prototype.as_ref().unwrap().cage.clone();
        raw.execute("form.prototype.extrude_drag", &json!({"faces":[0],"displacement":[0,0,2]})).unwrap();
        assert_eq!(raw.forms_prototype.as_ref().unwrap().cage, before.extrude_faces(&[0], Vec3::Z * 2.0).unwrap());
    }

    #[test]
    fn oblique_surface_extrusion_retains_coarse_box_cap_profile_and_converts_to_cad() {
        use solidcraft_kernel::api::Vec3;
        use std::collections::BTreeSet;

        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":2})).unwrap();
        let original = s.forms_prototype.as_ref().unwrap();
        let before = original.definition();
        let before_recovery = crate::recovery::capture_bytes(&s).unwrap();
        let evaluator = before.cage.refined(1).unwrap();
        let source_points = evaluator.limit_vertices().unwrap();
        // The first subdivision appends edge points and then face centres.
        // Cell slots 0..4 are the four children of the original top face.
        let centre = before.cage.points.len() + before.cage.edges().unwrap().len();
        let cap_grid: BTreeSet<_> = evaluator.faces[..4].iter().flatten().copied().collect();
        assert_eq!(cap_grid.len(), 9);
        assert!(cap_grid.contains(&centre));
        assert!(source_points[centre].dist(Vec3::new(0.0, 0.0, 680.0 / 81.0)) < 1e-12);

        // Actual displacement captured from the native Shift gesture.
        let target = Vec3::new(0.9044602749883381, 2.1739930145698736, 1.2695327395815355);
        let first = target + Vec3::Z * 0.4;
        let ghost = original.prepare_surface_extrusion_preview(&[0], &[], first, true).unwrap().preview(target).unwrap();
        let axis = original.prepare_surface_extrusion_preview_on_axis(&[0], &[], first, true, Vec3::Z).unwrap();
        let axis_preview = axis.preview(target).unwrap();
        assert_eq!(axis_preview.mesh.triangles, ghost.mesh.triangles);
        assert_eq!(axis_preview.mesh.tri_face, ghost.mesh.tri_face);
        assert!(axis_preview.mesh.positions.iter().zip(&ghost.mesh.positions).all(|(a, b)| a.dist(*b) < 1e-9));
        assert!(axis.preview(target + Vec3::X * 0.02).is_err());
        assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), before_recovery);
        let mut first_topology = None;
        for (checkpoint, displacement) in [(true, first), (false, target)] {
            s.execute(
                "form.prototype.extrude_drag",
                &json!({"surface":true,"faces":[0],"displacement":[displacement.x,displacement.y,displacement.z],"checkpoint":checkpoint}),
            )
            .unwrap();
            let form = s.forms_prototype.as_ref().unwrap();
            let hierarchy = form.hierarchy.as_ref().unwrap();
            assert_eq!(hierarchy.base, before.cage);
            assert_eq!(hierarchy.depth, 1);
            assert!(hierarchy.details.iter().all(Vec::is_empty), "the authored base and its original levels stay intact");
            assert_eq!(form.logical.faces.len(), 14);
            assert_eq!(form.cage.faces.len(), 32);
            assert!(!hierarchy.controls.contains_key(&centre), "the cap centre is not a new selectable control");
            assert_eq!(form.inspect()["undo"], 1);
            for (face, cells) in hierarchy.layout().unwrap().owners[..24].as_chunks::<4>().0.iter().enumerate() {
                assert!(cells.iter().all(|owner| *owner == Some(face)), "every original logical face retains its four cell owners");
                if face != 0 {
                    let corners = &before.cage.faces[face];
                    let retained: Vec<_> = form.logical.faces[face].iter().copied().filter(|id| corners.contains(id)).collect();
                    assert_eq!(&retained, corners, "neighbors retain their original boundary corner identities");
                }
            }
            let cap: BTreeSet<_> = form.cage.faces[..4].iter().flatten().copied().collect();
            for (id, &point) in evaluator.points.iter().enumerate() {
                if !cap.contains(&id) {
                    assert_eq!(form.cage.points[id], point, "existing wall-base and neighboring coefficients stay in place");
                }
            }
            for (old, new) in evaluator.faces[..4].iter().zip(&form.cage.faces[..4]) {
                for (&old, &new) in old.iter().zip(new) {
                    let expected = source_points[old] + displacement;
                    assert!(form.surface.vertices[new].dist(expected) < 1e-7, "retain every cap grid station, including its centre");
                    if !checkpoint {
                        assert!(ghost.vertices[new].dist(expected) < 1e-7, "the same affine cap response drives the ghost and authored continuation");
                    }
                }
            }
            if let Some(topology) = &first_topology {
                assert_eq!(&form.cage.faces, topology);
                assert_eq!(ghost.mesh.triangles, form.surface.mesh.triangles);
                assert_eq!(ghost.mesh.tri_face, form.surface.mesh.tri_face);
            } else {
                first_topology = Some(form.cage.faces.clone());
            }
        }

        let after = s.forms_prototype.as_ref().unwrap().definition();
        for tolerance in [0.05, 0.01] {
            let (body, report) = crate::doc::forms::convert(&after, tolerance).unwrap();
            assert!(report.solid && !body.is_surface() && !body.is_mesh());
            assert!(report.sampled_deviation_mm <= tolerance);
            let owners: BTreeSet<_> = report.patch_roots.into_iter().collect();
            assert_eq!(owners, (0..14).collect(), "CAD conversion keeps all original and new logical face owners");
        }
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let restored = s.forms_prototype.as_ref().unwrap();
        assert_eq!(restored.definition(), before);
        assert!(restored.hierarchy.is_none(), "one Undo restores the original base cage");
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        let finished = s.execute("form.prototype.commit", &json!({"operation":"new","tolerance":0.01})).unwrap();
        let feature = finished["feature"].as_u64().unwrap();
        assert!(s.model.result(feature).unwrap().error.is_none());
        assert!(s.forms_prototype.is_none());
    }

    #[test]
    fn surface_boundary_extrusion_maps_translated_rim_to_original_evaluated_points() {
        use solidcraft_kernel::api::Vec3;
        for hierarchical in [false, true] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":1})).unwrap();
            if hierarchical {
                s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
            }
            let form = s.forms_prototype.as_ref().unwrap();
            let before = form.definition();
            let anchors = form.surface.vertices.clone();
            let ring = form.cage.boundary_loops().unwrap().remove(0);
            let rim: std::collections::BTreeSet<_> = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a, &b)| [a.min(b), a.max(b)]).collect();
            let edge = if let Some(h) = &form.hierarchy {
                h.layout()
                    .unwrap()
                    .paths
                    .into_iter()
                    .find(|(_, path)| path.len() > 2 && path.windows(2).all(|p| rim.contains(&[p[0].min(p[1]), p[0].max(p[1])])))
                    .unwrap()
                    .0
            } else {
                *rim.first().unwrap()
            };
            let undo = form.inspect()["undo"].as_u64().unwrap();
            for (checkpoint, z) in [(true, 1.0), (false, 3.0)] {
                s.execute("form.prototype.extrude_drag", &json!({"surface":true,"edges":[edge],"displacement":[0,0,z],"checkpoint":checkpoint}))
                    .unwrap();
                let form = s.forms_prototype.as_ref().unwrap();
                for wall in form.cage.faces.iter().skip(before.cage.faces.len()) {
                    for (old, new) in [(wall[0], wall[3]), (wall[1], wall[2])] {
                        assert!(form.surface.vertices[new].dist(anchors[old] + Vec3::Z * z) < 1e-7);
                    }
                }
                assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
            }
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }
    #[test]
    fn surface_extrusion_keeps_mirrored_component_motion_and_projects_joined_seams() {
        use solidcraft_kernel::api::Vec3;
        for (joined, edge_mode, placed) in [(false, false, false), (false, true, true), (true, false, true), (true, true, false)] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[16,12,1],"segments":[4,3,1],"levels":1})).unwrap();
            s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
            if placed {
                let matrix = crate::doc::rigid(Vec3::new(7.0, 3.0, -4.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.5);
                s.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
            }
            let form = s.forms_prototype.as_ref().unwrap();
            let before = form.definition();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let anchors = form.surface.vertices.clone();
            let face = form
                .logical
                .faces
                .iter()
                .position(|f| {
                    f.iter().all(|&id| form.cage.points[id].x >= if joined { 0.0 } else { 4.0 })
                        && (!joined || f.iter().any(|&id| form.cage.points[id].x == 0.0))
                })
                .unwrap();
            let ring = form.cage.boundary_loops().unwrap().remove(0);
            let edge = ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .find_map(|(&a, &b)| {
                    let x = [form.cage.points[a].x, form.cage.points[b].x];
                    (x.iter().all(|&x| x >= if joined { 0.0 } else { 4.0 }) && (!joined || x.contains(&0.0))).then_some([a, b])
                })
                .unwrap();
            let original_faces = form.logical.faces.clone();
            let selected = form.mirror_face_selection(&[face]).unwrap();
            for (checkpoint, z) in [(true, 1.0), (false, 3.0)] {
                let delta = before.placement.vector(Vec3::new(0.5, 0.0, z));
                s.execute("form.prototype.extrude_drag", &json!({"surface":true,"faces":if edge_mode {vec![]} else {vec![face]},"edges":if edge_mode {vec![edge]} else {vec![]},"displacement":[delta.x,delta.y,delta.z],"checkpoint":checkpoint})).unwrap();
                let form = s.forms_prototype.as_ref().unwrap();
                let assert_pair = |old: usize, new: usize| {
                    let x = if joined {
                        0.0
                    } else if before.cage.points[old].x > 0.0 {
                        0.5
                    } else {
                        -0.5
                    };
                    let expected = anchors[old] + before.placement.vector(Vec3::new(x, 0.0, z));
                    assert!(form.surface.vertices[new].dist(expected) < 1e-7, "joined={joined}, edge={edge_mode}, placed={placed}");
                };
                if edge_mode {
                    for wall in form.cage.faces.iter().skip(before.cage.faces.len()) {
                        assert_pair(wall[0], wall[3]);
                        assert_pair(wall[1], wall[2]);
                    }
                } else {
                    for &id in &selected {
                        for (&old, &new) in original_faces[id].iter().zip(&form.logical.faces[id]) {
                            assert_pair(old, new);
                        }
                    }
                }
                form.symmetry.as_ref().unwrap().validate_reflection(&form.cage).unwrap();
                assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
            }
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }
    #[test]
    fn surface_extrusion_qualifies_match_and_feedback_without_moving_original_native_stations() {
        use solidcraft_kernel::api::Vec3;
        for order in [0, 1, 2] {
            let (mut s, face, _) = matched_extrusion_case(order, false);
            let form = s.forms_prototype.as_ref().unwrap();
            let before = form.definition();
            let recovery = crate::recovery::capture_bytes(&s).unwrap();
            let original_ids = form.logical.faces[face].clone();
            let anchors: Vec<_> = original_ids.iter().map(|&id| form.surface.vertices[id]).collect();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let feedback = form.prepare_surface_extrusion_preview(&[face], &[], Vec3::Z * 0.2, true).unwrap();
            let preview = feedback.preview(Vec3::Z * 0.8).unwrap();
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
            for (checkpoint, z) in [(true, 0.4), (false, 0.8)] {
                s.execute("form.prototype.extrude_drag", &json!({"surface":true,"faces":[face],"displacement":[0,0,z],"checkpoint":checkpoint}))
                    .unwrap();
                let form = s.forms_prototype.as_ref().unwrap();
                for (&id, &point) in form.logical.faces[face].iter().zip(&anchors) {
                    assert!(form.surface.vertices[id].dist(point + Vec3::Z * z) < 1e-7, "G{order}");
                    if !checkpoint {
                        assert!(preview.vertices[id].dist(point + Vec3::Z * z) < 1e-7, "G{order} ghost");
                    }
                }
                let matching = form.matching.as_ref().unwrap();
                let old = before.matching.as_ref().unwrap();
                assert_eq!(matching.coordinates, old.coordinates);
                assert_eq!(matching.source, old.source);
                assert_eq!(matching.binding, old.binding);
                assert_eq!(form.placement, before.placement);
                let report = form.match_report.as_ref().unwrap();
                assert!(report.position_mm <= matching.config.tolerances.position_mm);
                if order > 0 {
                    assert!(report.tangent_deg <= matching.config.tolerances.tangent_deg);
                }
                if order > 1 {
                    assert!(report.curvature_relative <= matching.config.tolerances.curvature_relative);
                }
                assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
            }
            s.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }
    #[test]
    fn surface_extrusion_feedback_follows_evaluated_targets_without_authoring_history() {
        use solidcraft_kernel::api::Vec3;
        for placed in [false, true] {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":1})).unwrap();
            if placed {
                let matrix = crate::doc::rigid(Vec3::new(31.0, -17.0, 29.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.7);
                s.execute("form.prototype.transform", &json!({"matrix":matrix})).unwrap();
            }
            let form = s.forms_prototype.as_ref().unwrap();
            let recovery = crate::recovery::capture_bytes(&s).unwrap();
            let anchors: Vec<_> = form.logical.faces[0].iter().map(|&id| form.surface.vertices[id]).collect();
            let a = form.placement.vector(Vec3::Z * 0.2);
            let b = form.placement.vector(Vec3::new(0.3, -0.1, 2.0));
            let response = form.prepare_surface_extrusion_preview(&[0], &[], a, true).unwrap();
            let preview = response.preview(b).unwrap();
            assert_eq!(crate::recovery::capture_bytes(&s).unwrap(), recovery);
            s.execute("form.prototype.extrude_drag", &json!({"surface":true,"faces":[0],"displacement":[b.x,b.y,b.z]})).unwrap();
            let form = s.forms_prototype.as_ref().unwrap();
            for (&id, &point) in form.logical.faces[0].iter().zip(&anchors) {
                assert!(preview.vertices[id].dist(point + b) < 1e-7);
                assert!(form.surface.vertices[id].dist(preview.vertices[id]) < 1e-7);
            }
        }
    }
    #[test]
    fn surface_extrusion_feedback_reverses_a_zero_forward_probe() {
        use solidcraft_kernel::api::Vec3;
        for axis in [None, Some(Vec3::X), Some(-Vec3::X)] {
            let mut session = Session::default();
            session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[12,12,1],"segments":[2,2,1],"levels":1})).unwrap();
            let before = crate::recovery::capture_bytes(&session).unwrap();
            let form = session.forms_prototype.as_ref().unwrap();
            let direction = axis.unwrap_or(Vec3::X);
            let initial = direction * -0.5;
            let target = direction * -0.75;
            let response = match axis {
                Some(axis) => form.prepare_surface_extrusion_preview_on_axis(&[0], &[], initial, true, axis),
                None => form.prepare_surface_extrusion_preview(&[0], &[], initial, true),
            }
            .unwrap();
            let preview = response.preview(target).unwrap();
            assert_eq!(crate::recovery::capture_bytes(&session).unwrap(), before);
            session.execute("form.prototype.extrude_drag", &json!({"surface":true,"faces":[0],"displacement":[target.x,target.y,target.z]})).unwrap();
            let form = session.forms_prototype.as_ref().unwrap();
            for &id in &form.logical.faces[0] {
                assert!(form.surface.vertices[id].dist(preview.vertices[id]) < 1e-7);
            }
        }
    }
    #[test]
    fn local_refinement_insertion_detail_and_drag_extrusion_are_atomic() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"segments":[1,1,1],"size":10})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().cage.clone();
        s.execute("form.prototype.insert_edge", &json!({"face":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        assert_eq!(f.logical.faces.iter().filter(|f| !f.is_empty()).count(), 7);
        assert_eq!(f.cage, before.refined(1).unwrap());
        let id = f.hierarchy.as_ref().unwrap().seam_endpoints(0, 0).unwrap()[0];
        let p = f.surface.vertices[id] + solidcraft_kernel::api::Vec3::Z;
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[id],"positions":[[p.x,p.y,p.z]]})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().surface.vertices[id].dist(p) < 1e-8);
        let definition = s.forms_prototype.as_ref().unwrap().definition();
        let encoded = serde_json::to_string(&definition).unwrap();
        let restored: crate::doc::forms::Definition = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored, definition);
        s.execute("form.prototype.refine", &json!({"faces":[6],"counts":[2,2]})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().leaves[7].active);
        for _ in 0..3 {
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, before);
        let f = s.forms_prototype.as_ref().unwrap().cage.faces[0].clone();
        let a = [f[0], f[1]];
        let b = [f[2], f[3]];
        s.execute("form.prototype.insert_points", &json!({"points":[{"edge":a,"fraction":0.3},{"edge":b,"fraction":0.65}]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        for (checkpoint, z) in [(true, 1.0), (false, 3.0)] {
            s.execute("form.prototype.extrude_drag", &json!({"faces":[0],"displacement":[0,0,z],"checkpoint":checkpoint})).unwrap();
        }
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.faces.len(), 10);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, before);
    }
    #[test]
    fn hierarchical_face_drag_keeps_one_undo_step_and_reopens_from_design() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        let old = before.hierarchy.as_ref().unwrap();
        let cap = old.base.faces.len();
        let mut numeric = s.scratch();
        let reply = numeric.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[cap],"displacement":[0,0,3]})).unwrap();
        assert_eq!(reply["undo"], 2);
        assert!(numeric.execute("form.prototype.extrude_drag", &json!({"faces":[cap],"displacement":[0,0,4],"checkpoint":false})).is_err());
        for (checkpoint, z) in [(true, 1.0), (false, 3.0)] {
            s.execute("form.prototype.extrude_drag", &json!({"faces":[cap],"displacement":[0,0,z],"checkpoint":checkpoint})).unwrap();
        }
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], 2);
        let after = form.definition();
        assert_eq!(numeric.forms_prototype.as_ref().unwrap().definition(), after);
        let hierarchy = after.hierarchy.as_ref().unwrap();
        assert_eq!(hierarchy.base, old.base);
        assert_eq!(after.cage.faces.len(), before.cage.faces.len() + 4);
        assert_eq!(hierarchy.leaves.len(), old.leaves.len() + 4);
        assert_eq!(form.logical.faces, hierarchy.layout().unwrap().faces);
        assert_eq!(after.cage, old.extrude_faces(&[cap], solidcraft_kernel::api::Vec3::Z * 3.0).unwrap().evaluate().unwrap());
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        let finish = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
        let id = finish["feature"].as_u64().unwrap();
        let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
        let reopened = solidcraft_io::read_design(&saved).unwrap();
        assert_eq!(reopened.feature(id).unwrap(), s.doc.feature(id).unwrap());
        let mut s = Session::new(reopened);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.definition(), after);
        assert_eq!(form.logical.faces, hierarchy.layout().unwrap().faces);
        assert!(s.model.result(id).unwrap().error.is_none());
    }

    #[test]
    fn hierarchical_boundary_drag_preserves_old_controls_and_reopens_from_design() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[10,10,1],"segments":[2,2,1],"levels":1})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().definition();
        let old = before.hierarchy.as_ref().unwrap();
        let ring = before.cage.boundary_loops().unwrap().remove(0);
        let rim: std::collections::BTreeSet<_> =
            ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).take(ring.len()).map(|(a, b)| (a.min(b), a.max(b))).collect();
        let (edge, path) = old
            .layout()
            .unwrap()
            .paths
            .into_iter()
            .find(|(_, path)| path.len() > 2 && path.windows(2).all(|p| rim.contains(&(p[0].min(p[1]), p[0].max(p[1])))))
            .unwrap();
        let mut numeric = s.scratch();
        let reply = numeric.execute("form.prototype.topology", &json!({"tool":"extrude_edges","edges":[edge],"displacement":[0,0,3]})).unwrap();
        assert_eq!(reply["undo"], 2);
        assert!(numeric.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,4],"checkpoint":false})).is_err());
        for (checkpoint, z) in [(true, 1.0), (false, 3.0)] {
            s.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,z],"checkpoint":checkpoint})).unwrap();
        }
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], 2);
        assert_eq!(form.extruded_edges().len(), path.len() - 1);
        let after = form.definition();
        assert_eq!(numeric.forms_prototype.as_ref().unwrap().definition(), after);
        let hierarchy = after.hierarchy.as_ref().unwrap();
        assert_eq!(hierarchy.base, old.base);
        assert_eq!(&after.cage.faces[..before.cage.faces.len()], before.cage.faces);
        assert_eq!(&after.cage.points[..before.cage.points.len()], before.cage.points);
        assert_eq!(hierarchy.leaves.len(), old.leaves.len() + path.len() - 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let saved = solidcraft_io::write_design(s.doc.as_ref()).unwrap();
        let reopened = solidcraft_io::read_design(&saved).unwrap();
        assert_eq!(reopened.feature(id).unwrap(), s.doc.feature(id).unwrap());
        let mut s = Session::new(reopened);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.definition(), after);
        assert_eq!(form.logical.faces, hierarchy.layout().unwrap().faces);
        assert!(s.model.result(id).unwrap().error.is_none());
    }

    #[test]
    fn symmetric_hierarchical_face_drag_reflects_the_picked_side_and_reopens() {
        use solidcraft_kernel::api::Vec3;

        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[16,12,1],"segments":[4,3,1],"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let root = form.logical.faces.iter().position(|f| f.iter().all(|&v| form.cage.points[v].x >= 4.0)).unwrap();
        let mut numeric = s.scratch();
        let base_faces = form.cage.faces.len();
        numeric.execute("form.prototype.topology", &json!({"tool":"extrude_faces","faces":[root],"displacement":[1.5,0,3]})).unwrap();
        let base = numeric.forms_prototype.as_ref().unwrap();
        assert_eq!(base.hierarchy.as_ref().unwrap().depth, 0);
        assert_eq!(base.cage.faces.len(), base_faces + 8);
        base.symmetry.as_ref().unwrap().validate_reflection(&base.cage).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[root],"counts":[2,2]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let root_count = before.hierarchy.as_ref().unwrap().base.faces.len();
        let seed = form
            .logical
            .faces
            .iter()
            .enumerate()
            .skip(root_count)
            .find_map(|(id, f)| f.iter().all(|&v| form.cage.points[v].x > 3.5).then_some(id))
            .unwrap();
        let depth = form.inspect()["undo"].as_u64().unwrap();
        let seam = form
            .logical
            .faces
            .iter()
            .position(|f| {
                !f.is_empty()
                    && f.iter().any(|&v| form.cage.points[v].x == 0.0)
                    && f.iter().any(|&v| form.cage.points[v].x > 0.0)
                    && f.iter().all(|&v| form.cage.points[v].x >= 0.0)
            })
            .unwrap();
        assert!(s.execute("form.prototype.extrude_drag", &json!({"faces":[seam],"displacement":[1,0,0]})).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        for (checkpoint, x, z) in [(true, 0.5, 1.0), (false, 1.5, 3.0)] {
            s.execute("form.prototype.extrude_drag", &json!({"faces":[seed],"displacement":[x,0,z],"checkpoint":checkpoint})).unwrap();
        }
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], depth + 1);
        let after = form.definition();
        assert_eq!(after.cage.faces.len(), before.cage.faces.len() + 8);
        after.symmetry.as_ref().unwrap().validate_reflection(&after.cage).unwrap();
        assert_eq!(
            after.cage,
            before
                .hierarchy
                .as_ref()
                .unwrap()
                .extrude_symmetric_faces(&[seed], Vec3::new(1.5, 0.0, 3.0), before.symmetry.as_ref().unwrap())
                .unwrap()
                .evaluate()
                .unwrap()
        );
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let design = solidcraft_io::read_design(&solidcraft_io::write_design(s.doc.as_ref()).unwrap()).unwrap();
        let mut s = Session::new(design);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.definition(), after);
        assert!(s.model.result(id).unwrap().error.is_none());
    }

    #[test]
    fn mirrored_boundary_drag_preserves_reflection_and_reopens_from_design() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[16,12,1],"segments":[4,3,1],"levels":1})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let root = form.logical.faces.iter().position(|f| f.iter().all(|&v| form.cage.points[v].x >= 4.0)).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[root],"counts":[2,2]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let ring = before.cage.boundary_loops().unwrap().remove(0);
        let rim: std::collections::BTreeSet<_> = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a, &b)| (a.min(b), a.max(b))).collect();
        let (edge, path) = before
            .hierarchy
            .as_ref()
            .unwrap()
            .layout()
            .unwrap()
            .paths
            .into_iter()
            .find(|(_, path)| {
                path.iter().all(|&v| before.cage.points[v].x >= 3.5) && path.windows(2).all(|p| rim.contains(&(p[0].min(p[1]), p[0].max(p[1]))))
            })
            .unwrap();
        let mut numeric = s.scratch();
        numeric.execute("form.prototype.topology", &json!({"tool":"extrude_edges","edges":[edge],"displacement":[1.5,0,3]})).unwrap();
        for (checkpoint, x, z) in [(true, 0.5, 1.0), (false, 1.5, 3.0)] {
            s.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[x,0,z],"checkpoint":checkpoint})).unwrap();
        }
        let form = s.forms_prototype.as_ref().unwrap();
        let after = form.definition();
        assert_eq!(numeric.forms_prototype.as_ref().unwrap().definition(), after);
        assert_eq!(form.inspect()["undo"], undo + 1);
        assert_eq!(form.extruded_edges().len(), 2 * (path.len() - 1));
        after.symmetry.as_ref().unwrap().validate_reflection(&after.cage).unwrap();
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let design = solidcraft_io::read_design(&solidcraft_io::write_design(s.doc.as_ref()).unwrap()).unwrap();
        let mut s = Session::new(design);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), after);
        assert!(s.model.result(id).unwrap().error.is_none());
    }

    #[test]
    fn trimmed_edge_drag_preserves_stencil_edits_rim_and_finishes_after_reopen() {
        use solidcraft_kernel::api::Vec3;

        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
        let deleted = 16;
        let old_face = s.forms_prototype.as_ref().unwrap().logical.faces[deleted].clone();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[deleted]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let h = before.hierarchy.as_ref().unwrap();
        let edge = old_face
            .iter()
            .copied()
            .zip(old_face.iter().copied().cycle().skip(1))
            .take(old_face.len())
            .find_map(|(a, b)| h.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
            .unwrap();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let mut surface = s.scratch();
        surface.execute("form.prototype.extrude_drag", &json!({"surface":true,"edges":[edge],"displacement":[0,0,2]})).unwrap();
        let surface_form = surface.forms_prototype.as_ref().unwrap();
        let wall = surface_form.logical.faces.last().unwrap();
        for (old, new) in [(wall[0], wall[3]), (wall[1], wall[2])] {
            assert!(surface_form.surface.vertices[new].dist(form.surface.vertices[old] + Vec3::Z * 2.0) < 1e-7);
        }
        for (checkpoint, z) in [(true, 1.0), (false, 2.0)] {
            s.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,z],"checkpoint":checkpoint})).unwrap();
        }
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], undo + 1);
        assert_eq!(form.cage, before.cage);
        let extruded = form.definition();
        let [front] = form.extruded_edges() else { panic!("missing translated trim rim") };
        let front = *front;
        let mut unsupported = s.scratch();
        let recovery = crate::recovery::capture_bytes(&unsupported).unwrap();
        let error = unsupported.execute("form.prototype.topology", &json!({"tool":"crease","edges":[front],"distance":10})).unwrap_err();
        assert!(error.to_string().contains("remove the derived trim wall"), "{error}");
        assert_eq!(crate::recovery::capture_bytes(&unsupported).unwrap(), recovery);
        let targets = front.map(|v| {
            let p = form.surface.vertices[v] + Vec3::Z;
            [p.x, p.y, p.z]
        });
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":front,"positions":targets})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage, before.cage);
        let edited = form.definition();
        assert_eq!(front.map(|v| form.surface.vertices[v].z), [3.0; 2]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), extruded);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), before);
        for _ in 0..2 {
            s.execute("form.prototype.redo", &json!({})).unwrap();
        }
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), edited);

        let mut placed = s.scratch();
        placed.execute("form.prototype.transform", &json!({"matrix":crate::doc::rigid(Vec3::Z * 99_996.0, Vec3::ZERO, Vec3::Z, 0.0)})).unwrap();
        let form = placed.forms_prototype.as_ref().unwrap();
        let points = form.control_positions();
        let ids: std::collections::BTreeSet<_> = form.logical.faces.iter().flatten().copied().collect();
        let targets: Vec<_> = ids
            .iter()
            .map(|&v| {
                let p = points[v];
                [p.x, p.y, 99_996.0 + 2.0 * (p.z - 99_996.0)]
            })
            .collect();
        let snapshot = form.inspect();
        assert!(placed.execute("form.prototype.set_vertices", &json!({"vertices":ids,"positions":targets})).is_err());
        assert_eq!(placed.forms_prototype.as_ref().unwrap().inspect(), snapshot);

        let (skin, _) = crate::doc::forms::convert(&before, 0.05).unwrap();
        let (wall, report) = crate::doc::forms::convert(&edited, 0.05).unwrap();
        assert!(report.trimmed_roots && !report.solid);
        assert_eq!(wall.face_count(), skin.face_count() + 1);
        assert_eq!(wall.edge_count(), skin.edge_count() + 3);
        assert_eq!(wall.shell_count(), skin.shell_count());
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        let doc = solidcraft_io::read_design(&solidcraft_io::write_design(s.doc.as_ref()).unwrap()).unwrap();
        let mut s = Session::new(doc);
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let reopened = s.forms_prototype.as_ref().unwrap();
        assert_eq!(reopened.definition(), edited);
        assert!(front.iter().all(|&v| reopened.selectable_control(v)));
        assert!(s.model.result(id).unwrap().error.is_none());
    }

    #[test]
    fn projection_targets_the_surface_and_undoes_atomically() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let ids = form.cage.faces[0].clone();
        let center_z = ids.iter().map(|&i| form.surface.vertices[i].z).sum::<f64>() / ids.len() as f64;
        let before = form.inspect();
        s.execute("form.prototype.project", &json!({"tool":"flatten","vertices":ids,"direction":[0,0,1]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(ids.iter().all(|&i| (form.surface.vertices[i].z - center_z).abs() < 1e-8));
        assert_eq!(form.inspect()["undo"], 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["points"], before["points"]);
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        for bad in [
            json!({"tool":"straighten","vertices":[0,0]}),
            json!({"tool":"flatten","vertices":[0,1,999999]}),
            json!({"tool":"flatten","vertices":ids,"direction":[0,0,0]}),
        ] {
            assert!(s.execute("form.prototype.project", &bad).is_err());
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        }
        s.execute("form.prototype.project", &json!({"tool":"straighten","points":"control","vertices":[0,1],"direction":[1,0,0],"origin":[0,2,3]}))
            .unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        for i in [0, 1] {
            assert_eq!(form.cage.points[i].y, 2.0);
            assert_eq!(form.cage.points[i].z, 3.0);
        }
    }
    /// A flat sheet of 4 by 4 faces of 10 mm about the origin, as the active Form.
    fn smooth_sheet() -> Session {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[40,40,1],"segments":[4,4,1],"levels":1})).unwrap();
        s
    }
    /// The control of the active Form above (x, y), and where a control is.
    fn smooth_id(s: &Session, x: f64, y: f64) -> usize {
        s.forms_prototype.as_ref().unwrap().control_positions().iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap()
    }
    fn smooth_at(s: &Session, id: usize) -> [f64; 3] {
        let p = s.forms_prototype.as_ref().unwrap().control_positions()[id];
        [p.x, p.y, p.z].map(|v| (v * 1e9).round() / 1e9 + 0.0)
    }
    const SMOOTH_NOTHING: &str = "nothing moves: the points are already in place or are held; frozen points, the corners of a rim, sharp points, crease ends and the rim of a Form Surface always stay";
    #[test]
    fn smooth_steps_points_toward_their_neighbours_in_one_undo_step() {
        let mut s = smooth_sheet();
        let [centre, beside, rim, corner] = [[0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [20.0, 20.0]].map(|[x, y]| smooth_id(&s, x, y));
        s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[0,0,6]]})).unwrap();
        let lifted = s.forms_prototype.as_ref().unwrap().definition();
        // Control points move unless surface points are asked for. Half the way to the average of
        // the four neighbours, which lie at 0.
        s.execute("form.prototype.smooth", &json!({"vertices":[centre]})).unwrap();
        assert_eq!(smooth_at(&s, centre), [0.0, 0.0, 3.0]);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 2);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), lifted);
        // Every point at full strength: the centre comes down, and each neighbour rises to a
        // quarter of the 6 mm it saw. The rim is evenly spaced and stays.
        s.execute("form.prototype.smooth", &json!({"strength":1})).unwrap();
        assert_eq!(
            [centre, beside, rim, corner].map(|id| smooth_at(&s, id)),
            [[0.0, 0.0, 0.0], [10.0, 0.0, 1.5], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0]]
        );
        s.execute("form.prototype.undo", &json!({})).unwrap();
        // Slid aside by 4 mm it comes back along the cage with Even out, and keeps its height.
        s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[4,0,6]]})).unwrap();
        s.execute("form.prototype.smooth", &json!({"vertices":[centre],"mode":"even_out","strength":1})).unwrap();
        assert_eq!(smooth_at(&s, centre), [0.0, 0.0, 6.0]);
        // Refusals leave the Form as it is, without an undo step. Nothing moves where Even out has
        // nowhere to take the point along a flat cage, where a point is held, and at no weight.
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        for (bad, message) in [
            (json!({"vertices":[centre],"mode":"even_out","strength":1}), SMOOTH_NOTHING),
            (json!({"vertices":[corner]}), SMOOTH_NOTHING),
            (json!({"vertices":[rim],"strength":1,"iterations":3}), SMOOTH_NOTHING),
            (json!({"vertices":[centre],"weights":[0]}), SMOOTH_NOTHING),
            (json!({"vertices":[centre],"weights":[1,1]}), "give one weight from 0 to 1 per point"),
            (json!({"vertices":[centre],"weights":[2]}), "give one weight from 0 to 1 per point"),
            (json!({"vertices":[999_999]}), "point 999999 is not a point of this Form, or is listed twice"),
            (json!({"vertices":[rim,rim]}), &*format!("point {rim} is not a point of this Form, or is listed twice")),
            (json!({"vertices":[centre],"iterations":0}), "subdivision: form cage: invalid input: iterations must be 1 to 100"),
            (json!({"vertices":[centre],"iterations":101}), "subdivision: form cage: invalid input: iterations must be 1 to 100"),
            (json!({"vertices":[centre],"strength":0}), "subdivision: form cage: invalid input: strength must be above 0 and at most 1"),
            (json!({"vertices":[centre],"strength":1.5}), "subdivision: form cage: invalid input: strength must be above 0 and at most 1"),
        ] {
            assert_eq!(s.execute("form.prototype.smooth", &bad).unwrap_err().to_string(), message);
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        }
        for mode in ["even", "relax"] {
            assert!(s.execute("form.prototype.smooth", &json!({"vertices":[centre],"mode":mode})).is_err());
        }
    }
    #[test]
    fn smooth_of_surface_points_moves_the_surface_and_previews_like_any_tool() {
        let mut s = smooth_sheet();
        let centre = smooth_id(&s, 0.0, 0.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[0,0,6]]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let lifted = form.definition();
        // The surface points of the four neighbours, which the bump has raised too.
        let around = [[10.0, 0.0], [-10.0, 0.0], [0.0, 10.0], [0.0, -10.0]].map(|[x, y]| form.surface.vertices[smooth_id(&s, x, y)].z);
        let average = around.iter().sum::<f64>() / 4.0;
        assert!(around.iter().all(|z| *z > 0.1) && form.surface.vertices[centre].z > average + 1.0);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = json!({"smooth":{"vertices":[centre],"points":"surface","strength":1}});
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        assert!((s.forms_prototype.as_ref().unwrap().surface.vertices[centre].z - average).abs() < 1e-9);
        s.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), lifted);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 1);
        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        s.execute("form.prototype.tool.preview", &preview).unwrap();
        s.execute("form.prototype.tool.apply", &json!({})).unwrap();
        assert!((s.forms_prototype.as_ref().unwrap().surface.vertices[centre].z - average).abs() < 1e-9);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 2);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), lifted);
    }
    #[test]
    fn smooth_moves_the_mirror_side_alike_and_scales_by_weight() {
        let mut s = smooth_sheet();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let [left, centre, right] = [-10.0, 0.0, 10.0].map(|x| smooth_id(&s, x, 0.0));
        // The right side follows the pull.
        s.execute("form.prototype.set_vertices", &json!({"vertices":[left],"positions":[[-10,0,6]]})).unwrap();
        assert_eq!(smooth_at(&s, right), [10.0, 0.0, 6.0]);
        // One side and the point on the plane, two steps. First both sides come down to 0 and the
        // centre rises to (6 + 6) / 4 = 3; then the sides rise to 3 / 4 and the centre comes down.
        // Had only the left side come down in the first step, the centre would end at 6 / 4.
        s.execute("form.prototype.smooth", &json!({"vertices":[left,centre],"points":"control","strength":1,"iterations":2})).unwrap();
        assert_eq!([left, centre, right].map(|id| smooth_at(&s, id)), [[-10.0, 0.0, 0.75], [0.0, 0.0, 0.0], [10.0, 0.0, 0.75]]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        // A weight of a half takes half the step, on both sides.
        s.execute("form.prototype.smooth", &json!({"vertices":[left],"weights":[0.5],"points":"control","strength":1})).unwrap();
        assert_eq!([left, right].map(|id| smooth_at(&s, id)), [[-10.0, 0.0, 3.0], [10.0, 0.0, 3.0]]);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        // Both sides given with different weights: both take the larger, whichever side has it.
        for weights in [[0.5, 1.0], [1.0, 0.5]] {
            s.execute("form.prototype.smooth", &json!({"vertices":[left,right],"weights":weights,"points":"control","strength":1})).unwrap();
            assert_eq!([left, right].map(|id| smooth_at(&s, id)), [[-10.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
            s.execute("form.prototype.undo", &json!({})).unwrap();
        }
        // A weight outside 0 to 1 is refused, though the mirror side has a good one.
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        for weights in [[-1.0, 1.0], [0.5, 2.0]] {
            let request = json!({"vertices":[left,right],"weights":weights,"points":"control","strength":1});
            assert_eq!(s.execute("form.prototype.smooth", &request).unwrap_err().to_string(), "give one weight from 0 to 1 per point");
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        }
        // The same on a refined Form: a face on each side refined, away from the lifted points.
        // One split shows a control at 9/16 of its own lift plus 3/32 of each edge neighbour's and
        // 1/64 of each diagonal neighbour's. With both sides lifted by 6: the sides at 3.375, the
        // centre at 2 * 6 * 3/32 = 1.125, (±10, ±10) at 0.5625, (0, ±10) at 2 * 6 / 64 = 0.1875 and
        // the rim at 0. First the sides come down to (0 + 1.125 + 2 * 0.5625) / 4 = 0.5625 and the
        // centre rises to (2 * 3.375 + 2 * 0.1875) / 4 = 1.78125. Then the sides end at
        // (0 + 1.78125 + 2 * 0.5625) / 4 and the centre at (2 * 0.5625 + 2 * 0.1875) / 4.
        // Had only the left side come down, the centre would end at (0.5625 + 3.375 + 0.375) / 4.
        s.execute("form.prototype.symmetry", &json!({"axis":null})).unwrap();
        for x in [10.0, -20.0] {
            let form = s.forms_prototype.as_ref().unwrap();
            let corners = [smooth_id(&s, x, 10.0), smooth_id(&s, x + 10.0, 20.0)];
            let face = form.logical.faces.iter().position(|face| corners.iter().all(|id| face.contains(id))).unwrap();
            s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
        }
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().hierarchy.is_some());
        assert_eq!([left, centre, right].map(|id| smooth_at(&s, id)), [[-10.0, 0.0, 3.375], [0.0, 0.0, 1.125], [10.0, 0.0, 3.375]]);
        s.execute("form.prototype.smooth", &json!({"vertices":[left,centre],"points":"control","strength":1,"iterations":2})).unwrap();
        assert_eq!([left, centre, right].map(|id| smooth_at(&s, id)), [[-10.0, 0.0, 0.7265625], [0.0, 0.0, 0.375], [10.0, 0.0, 0.7265625]]);
    }
    #[test]
    fn smooth_keeps_the_rim_of_a_form_surface() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let base = s.model.state().bodies[0].body.clone();
        let top = (0..base.face_count()).find(|&i| base.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        s.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
        // Three by three guides: 4 is the one inside, the others lie on the rim of the face.
        let original = s.forms_prototype.as_ref().unwrap().control_positions();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[4],"positions":[[original[4].x + 1.0, original[4].y, original[4].z + 1.0]]}))
            .unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        // A point in the middle of a side, slid along it, would slide back on an ordinary Form.
        assert_eq!(s.execute("form.prototype.smooth", &json!({"vertices":[1]})).unwrap_err().to_string(), SMOOTH_NOTHING);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // With every point given, the inner guide goes to the average of the middles of the sides.
        s.execute("form.prototype.smooth", &json!({"strength":1})).unwrap();
        let after = s.forms_prototype.as_ref().unwrap().control_positions();
        assert!(after[4].dist(original[4]) < 1e-9);
        assert!((0..9).filter(|&id| id != 4).all(|id| after[id] == original[id]));
    }
    #[test]
    fn smooth_of_a_refined_form_uses_each_level() {
        let mut s = smooth_sheet();
        let form = s.forms_prototype.as_ref().unwrap();
        let corners = [smooth_id(&s, -10.0, -10.0), smooth_id(&s, 0.0, 0.0)];
        let face = form.logical.faces.iter().position(|face| corners.iter().all(|id| face.contains(id))).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[face]})).unwrap();
        // The middle of the refined face, lifted, comes down to its four neighbours of the same level.
        let middle = smooth_id(&s, -5.0, -5.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[middle],"positions":[[-5,-5,4]]})).unwrap();
        s.execute("form.prototype.smooth", &json!({"vertices":[middle],"strength":1})).unwrap();
        assert_eq!(smooth_at(&s, middle), [-5.0, -5.0, 0.0]);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], 3);
        // The middle of a side of the refined face is a control of the finer level, and the centre
        // of the sheet beside it one of the base level. With that middle lifted the centre stays:
        // its neighbours of its own level lie 10 mm away and flat, and the lifted point 5 mm away
        // does not pull it. The lifted point comes down to its four neighbours of its level.
        let [side, centre] = [smooth_id(&s, -5.0, 0.0), smooth_id(&s, 0.0, 0.0)];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[side],"positions":[[-5,0,4]]})).unwrap();
        assert_eq!(s.execute("form.prototype.smooth", &json!({"vertices":[centre],"strength":1})).unwrap_err().to_string(), SMOOTH_NOTHING);
        s.execute("form.prototype.smooth", &json!({"vertices":[side],"strength":1})).unwrap();
        assert_eq!(smooth_at(&s, side), [-5.0, 0.0, 0.0]);
        // The Form is flat and even again. Its points beside faces of the other depth have three
        // neighbours on show, and stay: nothing off the rim moves.
        let flat = s.forms_prototype.as_ref().unwrap().inspect();
        let form = s.forms_prototype.as_ref().unwrap();
        let inside: Vec<usize> = (0..form.logical.points.len())
            .filter(|&id| form.selectable_control(id) && smooth_at(&s, id).iter().take(2).all(|v| v.abs() < 19.0))
            .collect();
        assert!(inside.contains(&middle) && inside.len() >= 10);
        for mode in ["smooth", "even_out"] {
            let request = json!({"vertices":inside,"mode":mode,"strength":1,"iterations":3});
            assert_eq!(s.execute("form.prototype.smooth", &request).unwrap_err().to_string(), SMOOTH_NOTHING);
            assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), flat);
        }
    }
    #[test]
    fn smooth_with_its_defaults_moves_control_points_at_the_default_display_level() {
        // A flat, even sheet at the display level a new Form has: nothing to do.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[80,80,1],"segments":[8,8,1]})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        assert_eq!(before["levels"], 3);
        assert_eq!(s.execute("form.prototype.smooth", &json!({})).unwrap_err().to_string(), SMOOTH_NOTHING);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // The centre control lifted by 6: it comes half the way down to its four neighbours, and
        // each of them rises by half of the quarter it saw. One undo step.
        let [centre, beside] = [smooth_id(&s, 0.0, 0.0), smooth_id(&s, 10.0, 0.0)];
        s.execute("form.prototype.set_vertices", &json!({"vertices":[centre],"positions":[[0,0,6]]})).unwrap();
        s.execute("form.prototype.smooth", &json!({})).unwrap();
        assert_eq!([centre, beside].map(|id| smooth_at(&s, id)), [[0.0, 0.0, 3.0], [10.0, 0.0, 0.75]]);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap(), before["undo"].as_u64().unwrap() + 2);
    }
    #[test]
    fn a_refused_smooth_of_solved_points_says_how_many_would_move() {
        // A sheet of 17 by 17 points bent to a bowl, at display level 1. Its 4 corners stay, and
        // so does the middle of each side, whose two rim neighbours lie at one height: the other
        // 281 would move. Surface points are solved for, 256 at once at most.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"plane","dimensions":[160,160,1],"segments":[16,16,1],"levels":1})).unwrap();
        let flat = s.forms_prototype.as_ref().unwrap().control_positions();
        assert_eq!(flat.len(), 289);
        let (all, bowl): (Vec<usize>, Vec<[f64; 3]>) = flat.iter().map(|p| [p.x, p.y, (p.x * p.x + p.y * p.y) / 100.0]).enumerate().unzip();
        s.execute("form.prototype.set_vertices", &json!({"vertices":all,"positions":bowl})).unwrap();
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        assert_eq!(
            s.execute("form.prototype.smooth", &json!({"points":"surface"})).unwrap_err().to_string(),
            "surface edits require 1..256 matching vertices and positions; 281 points would move"
        );
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        // Control points of an unrefined Form are not solved for; those of a refined Form are.
        s.execute("form.prototype.smooth", &json!({"points":"control"})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0]})).unwrap();
        let message = s.execute("form.prototype.smooth", &json!({"points":"control"})).unwrap_err().to_string();
        assert!(message.starts_with("select at most256 matching hierarchical targets; ") && message.ends_with(" points would move"), "{message}");
    }
    #[test]
    fn a_form_command_refuses_a_wrong_or_missing_parameter_naming_the_command_and_the_parameter() {
        // Each call is refused before anything else is looked at. The refusal named neither the
        // command nor the parameter: it was serde's own text ("invalid type: string \"x\", expected f64").
        let cases = [
            ("form.blend.import", json!({}), "invalid parameters for `form.blend.import`: `path` is required"),
            ("form.prototype.transform", json!({}), "invalid parameters for `form.prototype.transform`: `matrix` is required"),
            ("form.blend.import", json!({"path":42}), "invalid parameters for `form.blend.import`: `path`"),
            ("form.mesh.import", json!({}), "invalid parameters for `form.mesh.import`: `path` is required"),
            ("form.mesh.import", json!({"path":"a.stl","units":"furlong"}), "invalid parameters for `form.mesh.import`: `units`"),
            ("form.pipe", json!({"diameter":"x"}), "invalid parameters for `form.pipe`: `diameter`"),
            ("form.surface", json!({"body":"Support","face":null}), "invalid parameters for `form.surface`: `face`"),
            ("form.prototype.match", json!({"body":"Support","edge":"x"}), "invalid parameters for `form.prototype.match`: `edge`"),
            ("form.refined_weld.remove", json!({"feature":1,"zz":1}), "invalid parameters for `form.refined_weld.remove`: `zz`"),
        ];
        let mut wrong = Vec::new();
        for (command, params, expected) in cases {
            let mut s = Session::default();
            let message = s.execute(command, &params).unwrap_err().to_string();
            // The whole text for a missing parameter, the start of it for the others: the wording of a
            // type ("must be a number") is the contract's, and is not pinned here.
            let right = if expected.ends_with("is required") { message == expected } else { message.starts_with(expected) };
            if !right {
                wrong.push(format!("{command} {params}: {message}"));
            }
        }
        assert!(wrong.is_empty(), "refusals that do not name the command and the parameter:\n{}", wrong.join("\n"));
    }
    #[test]
    fn smooth_leaves_the_rim_of_a_trim_wall_to_the_form() {
        // A refined sheet with one small face deleted and a wall drawn up from a side of the hole.
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
        let hole = s.forms_prototype.as_ref().unwrap().logical.faces[16].clone();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[16]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let hierarchy = form.hierarchy.as_ref().unwrap();
        let edge = hole
            .iter()
            .zip(hole.iter().cycle().skip(1))
            .find_map(|(&a, &b)| hierarchy.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
            .unwrap();
        s.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,2]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        // The two points of the wall's upper rim are points of the Form that its evaluator does
        // not have.
        let wall = form.cage.points.len();
        assert!(form.hierarchy.as_ref().unwrap().has_trim_wall() && form.logical.points.len() == wall + 2 && form.selectable_control(wall));
        // A control away from the hole, lifted, comes down to the average of its four neighbours
        // when every point is taken, the wall's among them.
        let lifted = smooth_id(&s, 5.0, 5.0);
        s.execute("form.prototype.set_vertices", &json!({"vertices":[lifted],"positions":[[5,5,4]]})).unwrap();
        let around = [[0.0, 5.0], [10.0, 5.0], [5.0, 0.0], [5.0, 10.0]].map(|[x, y]| smooth_at(&s, smooth_id(&s, x, y))[2]);
        // The wall's rim stands 2 mm above its foot, an end of the hole's side.
        let above = |s: &Session| {
            let points = s.forms_prototype.as_ref().unwrap().control_positions();
            let off = edge.map(|foot| points[wall] - points[foot]).map(|up| up.x.abs().max(up.y.abs()).max((up.z - 2.0).abs()));
            off[0].min(off[1])
        };
        assert!(above(&s) < 1e-9);
        s.execute("form.prototype.smooth", &json!({"strength":1})).unwrap();
        assert!((smooth_at(&s, lifted)[2] - around.iter().sum::<f64>() / 4.0).abs() < 1e-8 && smooth_at(&s, lifted)[2] < 2.0);
        // The wall's rim still stands there: it follows the Form. Alone it does not move at all.
        assert!(above(&s) < 1e-9);
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        assert_eq!(s.execute("form.prototype.smooth", &json!({"vertices":[wall, wall + 1]})).unwrap_err().to_string(), SMOOTH_NOTHING);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }
    #[test]
    fn changing_a_primitive_preserves_the_previous_sculpt_in_undo() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({})).unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[-20,-20,30]]})).unwrap();
        let sculpt = s.forms_prototype.as_ref().unwrap().cage.clone();
        s.execute("form.prototype.create", &json!({"primitive":"torus"})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().parameters.kind, "torus");
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, sculpt);
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        let started = s.execute("form.prototype.create", &json!({})).unwrap();
        assert!(started["finished_sketch"].is_string());
        assert!(s.active_sketch.is_none());
        assert!(s.forms_prototype.is_some());
    }
    #[test]
    fn an_unfinished_form_is_unsaved_and_cannot_be_silently_left_out_of_a_save() {
        let mut s = Session::default();
        assert!(!s.is_dirty());
        s.execute("form.prototype.create", &json!({})).unwrap();
        assert!(s.is_dirty());
        let error = s.execute("file.save_as", &json!({"path":"target/forms-save-must-not-be-written.solidcraft"})).unwrap_err();
        assert!(error.to_string().contains("finish or cancel"));
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let error = s.design_container(solidcraft_io::DesignCompression::Fast, false, false).unwrap_err();
        assert!(error.to_string().contains("finish or cancel"));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        s.execute("form.prototype.close", &json!({})).unwrap();
        assert!(!s.is_dirty());
        assert!(s.design_container(solidcraft_io::DesignCompression::Fast, false, false).is_ok());
    }
    #[test]
    fn mirror_face_pull_handles_the_complete_cubes_limit_null_mode() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"segments":[1,1,1],"size":10})).unwrap();
        s.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let ids = f.cage.faces.iter().find(|face| face.iter().all(|&i| f.cage.points[i].x > 0.0)).unwrap().clone();
        let targets: Vec<_> = ids
            .iter()
            .map(|&i| {
                let p = f.surface.vertices[i];
                [p.x + 1.0, p.y, p.z]
            })
            .collect();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":ids,"positions":targets})).unwrap();
        let f = s.forms_prototype.as_ref().unwrap();
        let symmetry = f.symmetry.as_ref().unwrap();
        for (&i, target) in ids.iter().zip(targets) {
            assert!(f.surface.vertices[i].dist(solidcraft_kernel::api::Vec3::new(target[0], target[1], target[2])) < 1e-8);
        }
        for (i, &j) in symmetry.partners.iter().enumerate() {
            assert!(f.cage.points[i].dist(symmetry.reflect(f.cage.points[j])) < 1e-8);
        }
    }
    #[test]
    fn sculpted_face_fits_to_cad_at_default_tolerance_and_failed_fits_are_atomic() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let ids = form.cage.faces[0].clone();
        let points: Vec<_> = ids.iter().map(|&i| form.surface.vertices[i]).collect();
        let center = points.iter().copied().fold(solidcraft_kernel::api::Vec3::ZERO, |a, b| a + b) / points.len() as f64;
        let positions: Vec<_> = points
            .iter()
            .map(|&p| {
                let q = p - center;
                let (sn, cs) = 30_f64.to_radians().det_sin_cos();
                let p = center + solidcraft_kernel::api::Vec3::new(q.x * cs - q.y * sn, q.x * sn + q.y * cs, q.z);
                [p.x, p.y, p.z]
            })
            .collect();
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":ids,"positions":positions})).unwrap();
        let source = s.forms_prototype.as_ref().unwrap().inspect();
        let document = s.doc.clone();
        assert!(s.execute("form.prototype.commit", &json!({"tolerance":1e-7})).is_err());
        assert!(std::sync::Arc::ptr_eq(&document, &s.doc));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), source);
        let result = s.execute("form.prototype.commit", &json!({})).unwrap();
        let feature = result["feature"].as_u64().unwrap();
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert!(!body.is_mesh());
        assert!(!body.is_surface());
        let crate::doc::FeatureKind::Form { definition, .. } = &s.doc.features.iter().find(|f| f.id == feature).unwrap().kind else {
            panic!("lost Form source")
        };
        assert_eq!(definition.cage.faces.len(), 24);
        assert!(body.validity().is_empty());
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        let saved = serde_json::to_vec(&*s.doc).unwrap();
        s.execute("form.prototype.commit", &json!({})).unwrap();
        assert_eq!(serde_json::to_vec(&*s.doc).unwrap(), saved);
    }
    #[test]
    fn surface_targets_topology_and_saved_cad_are_editable() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"segments":[1,1,1],"size":10})).unwrap();
        let old = s.forms_prototype.as_ref().unwrap().surface.vertices[0];
        let target = old + solidcraft_kernel::api::Vec3::new(1.0, 2.0, 0.0);
        s.execute("form.prototype.set_surface_vertices", &json!({"vertices":[0],"positions":[[target.x,target.y,target.z]]})).unwrap();
        assert!(s.forms_prototype.as_ref().unwrap().surface.vertices[0].dist(target) < 1e-8);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        let definition = s.forms_prototype.as_ref().unwrap().cage.clone();
        let reply = s.execute("form.prototype.commit", &json!({"name":"Rounded box","tolerance":0.05})).unwrap();
        let feature = reply["feature"].as_u64().unwrap();
        assert!(s.forms_prototype.is_none());
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(!s.model.state().bodies[0].body.is_mesh());
        let data = serde_json::to_vec(&*s.doc).unwrap();
        let restored: crate::doc::Document = serde_json::from_slice(&data).unwrap();
        assert!(matches!(&restored.feature(feature).unwrap().kind,crate::doc::FeatureKind::Form{definition:d,..} if d.cage==definition));
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[0]})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage.faces.len(), 5);
        s.execute("form.prototype.close", &json!({})).unwrap();
        assert_eq!(serde_json::to_vec(&*s.doc).unwrap(), data);
        s.execute("form.edit", &json!({"feature":feature})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().cage, definition);
    }
    #[test]
    fn prepared_form_transforms_match_the_commands_and_preserve_live_document_state() {
        use crate::forms_prototype::FormTargetSpace;
        use solidcraft_kernel::api::Vec3;
        use std::sync::Arc;

        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.redo.is_empty(), "the CAD redo is real document history");
        s.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let form = s.forms_prototype.as_ref().unwrap();
        let vertex = *form.hierarchy.as_ref().unwrap().controls.iter().find(|(_, level)| **level == 1).unwrap().0;
        let start = form.surface.vertices[vertex];
        let original = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let snapshot = s.checkpoint();
        let doc = s.doc.clone();
        let model = s.model.state();
        let redo = s.redo.last().unwrap().doc.clone();
        let revision = s.revision;
        s.pending_moves.insert(999, crate::doc::rigid(Vec3::X * 3.0, Vec3::ZERO, Vec3::Z, 0.0));
        let moves = s.pending_moves.clone();
        let frame = |delta: Vec3, checkpoint| {
            let p = start + delta;
            json!({"vertices":[vertex],"positions":[[p.x,p.y,p.z]],"checkpoint":checkpoint})
        };

        let preview = s.forms_prototype.as_ref().unwrap().surface.clone();
        let shares = Arc::strong_count(&preview);
        let noop = s.prepare_form_transform(FormTargetSpace::Surface, frame(Vec3::ZERO, true)).unwrap();
        assert_eq!(Arc::strong_count(&preview), shares + 1, "capture pins the existing preview instead of cloning its mesh");
        let (changed, _) = s.accept_form_transform(noop.compute().unwrap()).unwrap();
        assert!(!changed);
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);

        let mut sync = s.scratch();
        for (delta, first) in [(Vec3::Z * 0.4, true), (Vec3::new(0.2, 0.0, 0.7), false)] {
            let p = frame(delta, first);
            let prepared = s.prepare_form_transform(FormTargetSpace::Surface, p.clone()).unwrap().compute().unwrap();
            let expected = sync.execute("form.prototype.set_surface_vertices", &p).unwrap();
            // A view selection can change while the worker runs. Keep the new
            // live selection, not a worker copy of it.
            let selection = vec![crate::Sel::Feature { id: 999 }];
            s.selection = selection.clone();
            let (changed, reply) = s.accept_form_transform(prepared).unwrap();
            assert!(changed);
            assert_eq!(reply, expected);
            assert_eq!(s.selection, selection);
            assert!(Arc::ptr_eq(&s.doc, &doc));
            assert!(Arc::ptr_eq(&s.model.state(), &model));
            assert!(Arc::ptr_eq(&s.redo.last().unwrap().doc, &redo));
            assert!(s.undo.is_empty());
            assert_eq!(s.pending_moves, moves);
            assert_eq!(s.revision, revision);
        }
        let form = s.forms_prototype.as_ref().unwrap();
        assert!(form.surface.vertices[vertex].dist(start + Vec3::new(0.2, 0.0, 0.7)) < 1e-8);
        let authored = form.definition();
        assert_eq!(form.inspect()["undo"], undo + 1);
        s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
        s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), authored);
        s.restore_checkpoint(snapshot).unwrap();
        assert_eq!(s.forms_prototype.as_ref().unwrap().definition(), original);
    }

    #[test]
    fn prepared_form_transforms_refuse_stale_sources_and_preserve_command_checks() {
        use crate::forms_prototype::FormTargetSpace;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        let params = json!({"vertices":[0],"positions":[[-20,-20,4]]});
        let before = s.forms_prototype.as_ref().unwrap().inspect();
        let checks = Arc::new(AtomicUsize::new(0));
        let host_checks = checks.clone();
        s.set_command_check(Some(Arc::new(move |id, p, live| {
            host_checks.fetch_add(1, Ordering::Relaxed);
            if id == "form.prototype.set_vertices" && p["vertices"] == json!([0]) && live.forms_prototype.is_some() {
                Ok(())
            } else {
                Err("unexpected command or source".into())
            }
        })));
        let job = s.prepare_form_transform(FormTargetSpace::Control, params.clone()).unwrap();
        assert_eq!(checks.load(Ordering::Relaxed), 1);
        let ready = job.compute().unwrap();
        assert_eq!(checks.load(Ordering::Relaxed), 1, "the worker does not repeat the host check on a copy");
        s.pending_moves.insert(99, crate::doc::IDENTITY);
        assert!(s.accept_form_transform(ready).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
        s.pending_moves.clear();

        let ready = s.prepare_form_transform(FormTargetSpace::Control, params.clone()).unwrap().compute().unwrap();
        s.active_occurrence_path = Some(vec![12]);
        assert!(s.accept_form_transform(ready).is_err(), "a moved authoring context invalidates the job");
        s.active_occurrence_path = None;

        s.param_check = crate::schema::ParamCheck::Strict;
        let malformed = json!({"vertices":[0],"positions":[[-20,-20,4]],"positons":[]});
        let mut sync = s.scratch();
        sync.set_command_check(None);
        let expected = sync.execute("form.prototype.set_vertices", &malformed).unwrap_err().to_string();
        let job = s.prepare_form_transform(FormTargetSpace::Control, malformed).unwrap();
        assert!(matches!(job.compute(), Err(e) if e.to_string() == expected));

        let ready = s.prepare_form_transform(FormTargetSpace::Control, params.clone()).unwrap().compute().unwrap();
        s.set_command_check(None);
        s.execute("form.prototype.close", &json!({})).unwrap();
        s.execute("form.prototype.create", &json!({"levels":1})).unwrap();
        s.set_command_check(Some(Arc::new(|_, _, _| Ok(()))));
        assert!(s.accept_form_transform(ready).is_err());
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before, "identical geometry from a new draft cannot accept old work");

        s.set_command_check(Some(Arc::new(|_, _, _| Err("denied by host".into()))));
        assert!(matches!(s.prepare_form_transform(FormTargetSpace::Control, params), Err(EngineError::Refused { .. })));
        assert_eq!(s.forms_prototype.as_ref().unwrap().inspect(), before);
    }

    #[test]
    fn drag_is_atomic_one_undo_and_never_changes_the_cad_document() {
        let mut s = Session::default();
        let doc = s.doc.clone();
        let rev = s.revision;
        s.execute("form.prototype.create", &json!({})).unwrap();
        let before = s.execute("form.prototype.inspect", &json!({})).unwrap();
        let p = before["points"][0].as_array().unwrap();
        let x = p[0].as_f64().unwrap();
        let y = p[1].as_f64().unwrap();
        let z = p[2].as_f64().unwrap();
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[x+5.,y,z]],"checkpoint":true})).unwrap();
        let after = s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[x+10.,y,z]],"checkpoint":false})).unwrap();
        assert_eq!(after["undo"], 1);
        assert!(s.execute("form.prototype.set_vertices", &json!({"vertices":[99999],"positions":[[1,2,3]]})).is_err());
        assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap(), after);
        let undone = s.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(undone["points"], before["points"]);
        let redone = s.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(redone["points"], after["points"]);
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(s.revision, rev);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn a_finished_form_moved_into_a_component_shells_under_its_own_names() {
        // #24961, as a new design runs it: "Certify geometry" off. A long box has straight seams.
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            assert!(!s.doc.certify_geometry);
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[160,40,40],"segments":[4,1,1]})).unwrap();
            s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap();
            let form = s.doc.features.iter().find(|f| matches!(f.kind, crate::doc::FeatureKind::Form { .. })).unwrap().id;
            s.execute("solid.move", &json!({"bodies":["Body1"],"translate":[5,0,300],"axis":[0,0.6,0.8],"angle":30})).unwrap();
            s.execute("component.from_bodies", &json!({"bodies":["Body1"]})).unwrap();
            let names = |s: &Session| {
                let body = &s.model.state().bodies[0];
                assert!((0..body.body.face_count()).all(|face| crate::doc::naming::face_name_exact(body, face)));
                crate::doc::naming::face_names(body).as_ref().clone()
            };
            let made = |s: &Session| s.model.result(form).unwrap().state.bodies[0].body.clone();
            let (form_names, before) = (names(&s), made(&s));
            s.execute("solid.shell", &json!({"faces":[],"thickness":0.8,"body":"Body1"})).unwrap();
            assert!(made(&s).same(&before), "the Form builds the same with a Shell after it");
            assert!(form_names.iter().all(|n| names(&s).contains(n)), "{form_names:?} {:?}", names(&s));
            let wall = s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["kernel"].clone();
            // The 18 patches and their offsets, each inner seam one edge.
            assert_eq!(wall, json!({"faces": 36, "edges": 72, "vertices": 40, "shells": 2}));
            let unchecked: usize = s.model.state().bodies.iter().map(|b| b.body.unchecked_faces().len()).sum();
            assert!(unchecked > 0, "built with the setting off, not again certified");
        });
    }

    #[test]
    fn a_finished_form_with_a_hole_shells_as_it_is() {
        // #24961: its patches' offsets part at each star point, and an edge spans the gap there.
        // "Certify geometry" off, as a new design has it.
        solidcraft_kernel::rigor::following_designs(|| {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1]})).unwrap();
            s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap();
            s.execute("solid.cylinder", &json!({"radius":3,"height":60,"base":[0,0,-30],"operation":"cut","targets":["Body1"]})).unwrap();
            s.execute("solid.shell", &json!({"faces":[],"thickness":0.1,"body":"Body1"})).unwrap();
            let wall = s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["kernel"].clone();
            // The six patches and the hole, and their offsets.
            assert_eq!(wall, json!({"faces": 14, "edges": 30, "vertices": 20, "shells": 2}));
        });
    }

    #[test]
    fn a_finished_open_box_thickens_into_a_closed_wall() {
        // #24961
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,40],"segments":[1,1,1]})).unwrap();
        s.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[0]})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap();
        s.execute("surface.thicken", &json!({"bodies":["Body1"],"thickness":-0.8})).unwrap();
        let measured = s.execute("inspect.measure", &json!({})).unwrap();
        let wall = measured["bodies"].as_array().unwrap().iter().find(|b| b["closed"] == true).cloned().unwrap_or_default();
        // Five patches, their offsets and the four strips round the rim.
        assert_eq!(wall["kernel"], json!({"faces": 14, "edges": 28, "vertices": 16, "shells": 1}), "{measured}");
    }

    /// A Form is an ordinary feature: made solid, joined with a box and filleted, then its cage
    /// changed through Form mode, the join and the fillet still build on the new shape.
    #[test]
    fn a_form_edited_after_a_join_and_a_fillet_keeps_both() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[20,20,20],"segments":[1,1,1],"levels":0})).unwrap();
        let form = s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap()["feature"].as_u64().unwrap();
        let body = s.model.state().bodies.iter().find(|b| b.feature == form).map(|b| b.name.clone()).unwrap();
        s.execute("solid.box", &json!({"length":30,"width":30,"height":30,"corner":[0,0,0],"operation":"join","targets":[body]})).unwrap();
        s.execute("solid.fillet", &json!({"edges":[[30,15,30]],"radius":2})).unwrap();
        let features = s.doc.features.len();
        let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
        assert!(errors(&s).is_empty(), "{:?}", errors(&s));
        assert_eq!(s.model.state().bodies.len(), 1, "the box joined the Form");

        s.execute("form.edit", &json!({"feature":form})).unwrap();
        let corner = s.forms_prototype.as_ref().unwrap().cage.points[0];
        let moved = corner * 1.2;
        s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[moved.x,moved.y,moved.z]]})).unwrap();
        s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap();
        assert!(s.forms_prototype.is_none());
        assert_eq!(s.doc.features.len(), features, "the edit changed the Form in place");
        assert!(errors(&s).is_empty(), "the join and the fillet build on the edited Form: {:?}", errors(&s));
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        assert!(!state.bodies[0].body.is_surface());
        let Some(crate::doc::FeatureKind::Form { definition, .. }) = s.doc.feature(form).map(|f| &f.kind) else { panic!("Form") };
        assert!((definition.cage.points[0] - moved).len() < 1e-9, "the Form keeps the edited cage");
    }

    /// A saved and reopened Form can still be edited under later features: a hole through its own
    /// faces and a fillet on the hole's rim follow the changed cage. Where the hole misses the
    /// changed Form, the fillet's error names the lost edge; with the cage back, both build again.
    #[test]
    fn a_reopened_form_edited_under_a_hole_and_a_fillet_keeps_both_or_names_the_lost_edge() {
        let volume = |s: &Session| {
            assert_eq!(s.model.state().bodies.len(), 1);
            crate::kernel::measure(&s.model.state().bodies[0].body).unwrap().volume
        };
        // A box Form 40 x 40 mm and this high, centred on the origin, with a hole along Z clear of
        // its seams and the hole's upper rim filleted.
        let build = |height: f64| {
            let mut s = Session::default();
            s.execute("form.prototype.create", &json!({"primitive":"box","dimensions":[40,40,height],"segments":[2,2,2]})).unwrap();
            let form = s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap()["feature"].as_u64().unwrap();
            s.execute("solid.hole", &json!({"position":[6,4,60],"direction":[0,0,-1],"depth":200,"diameter":6})).unwrap();
            let edges = s.execute("model.edges", &json!({"body":s.model.state().bodies[0].name})).unwrap()["edges"].as_array().unwrap().clone();
            let rims: Vec<_> =
                edges.iter().filter(|e| e["name"].as_str().unwrap().contains(":bore:") && e["mid"][2].as_f64().unwrap() > 0.0).collect();
            assert_eq!(rims.len(), 1, "the bore's upper rim: {edges:?}");
            let drilled = volume(&s);
            s.execute("solid.fillet", &json!({"edges":[rims[0]["mid"]],"radius":1})).unwrap();
            assert!(volume(&s) < drilled, "the fillet rounds the rim");
            (s, form, rims[0]["name"].as_str().unwrap().to_owned())
        };
        let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
        let (first, form, rim) = build(20.0);
        let before = volume(&first);
        let mut s = Session::new(solidcraft_io::read_design(&solidcraft_io::write_design(first.doc.as_ref()).unwrap()).unwrap());
        assert!(errors(&s).is_empty(), "{:?}", errors(&s));
        let edit = |s: &mut Session, change: &dyn Fn([f64; 3]) -> [f64; 3]| {
            s.execute("form.edit", &json!({"feature":form})).unwrap();
            let moved: Vec<_> = s.forms_prototype.as_ref().unwrap().control_positions().iter().map(|p| change([p.x, p.y, p.z])).collect();
            s.execute("form.prototype.set_vertices", &json!({"vertices":(0..moved.len()).collect::<Vec<_>>(),"positions":moved})).unwrap();
            s.execute("form.prototype.commit", &json!({"tolerance":0.02})).unwrap();
        };
        // Half as high again: the same part as one drawn 30 mm high from the start.
        edit(&mut s, &|[x, y, z]| [x, y, 1.5 * z]);
        assert!(errors(&s).is_empty(), "the hole and the fillet build on the edited Form: {:?}", errors(&s));
        let (after, drawn) = (volume(&s), volume(&build(30.0).0));
        assert!((after - drawn).abs() < 1e-6 * drawn, "{after} {drawn}");
        // Back to 20 mm high and out from under the hole: it cuts nothing, and the fillet's edge is gone.
        edit(&mut s, &|[x, y, z]| [x + 100.0, y, z / 1.5]);
        let lost = errors(&s);
        assert_eq!(lost.iter().map(|e| crate::doc::reselect_parts(e)).collect::<Vec<_>>(), [Some(("Fillet1", rim.as_str()))]);
        let warnings: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.as_deref()).collect();
        assert!(warnings.iter().any(|w| w.starts_with("the hole removes no material")), "{warnings:?}");
        // And back.
        edit(&mut s, &|[x, y, z]| [x - 100.0, y, z]);
        assert!(errors(&s).is_empty(), "{:?}", errors(&s));
        assert!((volume(&s) - before).abs() < 1e-6 * before, "{} {before}", volume(&s));
    }
}
