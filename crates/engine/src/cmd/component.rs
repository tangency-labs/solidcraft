//! Components and occurrences: the design as a tree (see `solidcraft_doc` assembly docs).
//! New sketches and features go into the active component, authored in its frame; bodies
//! belong to their feature's component unless moved; occurrences place components (instances
//! share contents, "paste new" copies them) and can be grounded and moved.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::bom;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::metadata::{BOM_QUANTITY, VIRTUAL};
use solidcraft_doc::{CapturedJoint, CapturedOccurrenceMove, Document, Expr, Feature, FeatureKind, Mat, MoveSpace, Occurrence};

use super::CommandSpec;
use crate::params::{bad, bool_, name_or_id_values, str_, string_list, vec3};
use crate::schema::component::{
    ActivateParams, ActivateParentParams, ActivateResult, CapturePositionParams, CapturePositionResult, ChildEntry, CompactPlacement, ComponentNode,
    CopyParams, CopyResult, CreateParams, CreateResult, CycleColorParams, CycleColorResult, DeleteParams, DeleteResult, DragParams, DragResult,
    EditInPlaceParams, EditInPlaceResult, FinishEditParams, FinishEditResult, FromBodiesParams, FromBodiesResult, GroundParams, GroundResult,
    HistoryVisibilityParams, HistoryVisibilityResult, ListParams, ListResult, MirrorComponentsParams, MirrorComponentsResult, MoveBodiesParams,
    MoveBodiesResult, MoveFeaturesParams, MoveFeaturesResult, MoveParams, MoveResult, MoveSketchesParams, MoveSketchesResult,
    MoveSketchesToPartsParams, MoveSketchesToPartsResult, NamesOrCount, OccurrenceAlignParams, OccurrenceAlignResult, OccurrencePropertiesParams,
    OccurrencePropertiesResult, PasteNewParams, PasteNewResult, PlacementEntry, PlacementInfo, PropertiesParams, PropertiesResult,
    RenameOccurrenceParams, RenameOccurrenceResult, RenameParams, RenameResult, ReparentItemsParams, ReparentItemsResult, RevertPositionParams,
    RevertPositionResult, SetColorParams, SetColorResult, UnlockParams, UnlockResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ACTIVATE_CONTRACT: TypedContract<ActivateParams> = TypedContract::new();
const ACTIVATE_PARENT_CONTRACT: TypedContract<ActivateParentParams> = TypedContract::new();
const CREATE_CONTRACT: TypedContract<CreateParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<DeleteParams> = TypedContract::new();
const FROM_BODIES_CONTRACT: TypedContract<FromBodiesParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListParams> = TypedContract::new();
const PROPERTIES_CONTRACT: TypedContract<PropertiesParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<RenameParams> = TypedContract::new();
const UNLOCK_CONTRACT: TypedContract<UnlockParams> = TypedContract::new();
const HISTORY_VISIBILITY_CONTRACT: TypedContract<HistoryVisibilityParams> = TypedContract::new();
const CYCLE_COLOR_CONTRACT: TypedContract<CycleColorParams> = TypedContract::new();
const SET_COLOR_CONTRACT: TypedContract<SetColorParams> = TypedContract::new();
const EDIT_IN_PLACE_CONTRACT: TypedContract<EditInPlaceParams> = TypedContract::new();
const FINISH_EDIT_CONTRACT: TypedContract<FinishEditParams> = TypedContract::new();
const MIRROR_CONTRACT: TypedContract<MirrorComponentsParams> = TypedContract::new();
const MOVE_FEATURES_CONTRACT: TypedContract<MoveFeaturesParams> = TypedContract::new();
const MOVE_SKETCHES_TO_PARTS_CONTRACT: TypedContract<MoveSketchesToPartsParams> = TypedContract::new();
const REPARENT_ITEMS_CONTRACT: TypedContract<ReparentItemsParams> = TypedContract::new();
const CAPTURE_POSITION_CONTRACT: TypedContract<CapturePositionParams> = TypedContract::new();
const COPY_CONTRACT: TypedContract<CopyParams> = TypedContract::new();
const DRAG_CONTRACT: TypedContract<DragParams> = TypedContract::new();
const GROUND_CONTRACT: TypedContract<GroundParams> = TypedContract::new();
const RENAME_OCCURRENCE_CONTRACT: TypedContract<RenameOccurrenceParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<MoveParams> = TypedContract::new();
/// How close `occurrence.move` with `until_contact` stops to touching, by default (mm).
const UNTIL_CONTACT_TOLERANCE: f64 = 0.01;
const MOVE_BODIES_CONTRACT: TypedContract<MoveBodiesParams> = TypedContract::new();
const MOVE_SKETCHES_CONTRACT: TypedContract<MoveSketchesParams> = TypedContract::new();
const OCCURRENCE_PROPERTIES_CONTRACT: TypedContract<OccurrencePropertiesParams> = TypedContract::new();
const PASTE_NEW_CONTRACT: TypedContract<PasteNewParams> = TypedContract::new();
const REVERT_POSITION_CONTRACT: TypedContract<RevertPositionParams> = TypedContract::new();

#[path = "component_align.rs"]
pub(crate) mod align;
#[path = "component_body_history.rs"]
mod body_history;
#[path = "component_capture_in_place.rs"]
mod capture_in_place;
#[path = "component_drag.rs"]
mod drag;
#[path = "component_foreign.rs"]
mod foreign;
#[path = "component_inertia_about.rs"]
pub(crate) mod inertia_about;
#[path = "component_matrix.rs"]
pub(super) mod matrix;
#[path = "component_mirror.rs"]
pub(super) mod mirror;
#[path = "component_move_features.rs"]
mod move_features;
#[path = "component_placing.rs"]
pub(super) mod placing;
#[path = "component_properties.rs"]
pub(super) mod properties;
#[path = "component_reparent.rs"]
pub(super) mod reparent;
#[path = "component_reparent_items.rs"]
mod reparent_items;
#[path = "component_sketches_to_parts.rs"]
mod sketches_to_parts;
#[path = "component_transfer.rs"]
mod transfer;

#[cfg(test)]
#[path = "occurrence_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod occurrence_tests;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("component.cycle_color", "Cycle Component Color", crate::checked!("component.cycle_color", cycle_color))
        .icon("colored_components").doc_only().contract(&CYCLE_COLOR_CONTRACT).output(output_schema_for::<CycleColorResult>)
        .params("component: id or name; saves the next identification colour and turns Component Colors on; shared by every instance, separate from appearances"),
    CommandSpec::new("component.set_color", "Component Color", crate::checked!("component.set_color", set_color))
        .icon("colored_components").doc_only().contract(&SET_COLOR_CONTRACT).output(output_schema_for::<SetColorResult>)
        .params(
            "component: id or name; color: \"#rrggbb\" or [r, g, b] for a colour of its own, left out for the automatic one; \
             marks the component in the Browser and leaves the Component Colors switch alone",
        ),
    CommandSpec::new("component.hide_history", "Hide Component History", crate::checked!("component.hide_history", hide_history))
        .icon("eye").doc_only().contract(&HISTORY_VISIBILITY_CONTRACT).output(output_schema_for::<HistoryVisibilityResult>)
        .params("component: id or name; keeps the component's features in the design but leaves them out of the History bar (#10393)"),
    CommandSpec::new("component.show_history", "Show Component History", crate::checked!("component.show_history", show_history))
        .icon("eye").doc_only().contract(&HISTORY_VISIBILITY_CONTRACT).output(output_schema_for::<HistoryVisibilityResult>)
        .params("component: id or name; puts a component's features back in the History bar after Hide Component History (#10393)"),
    CommandSpec::new("component.create", "New Component", crate::checked!("component.create", new_component)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("component")
        .contract(&CREATE_CONTRACT)
        .output(output_schema_for::<CreateResult>)
        .params(
            "name?, parent?: component id or name (default: the active one); parent_path?: exact parent placement; activate?: bool \
             (default true); grounded?: bool (default: true for the design's first part, false otherwise); bom_quantity?: what \
             one placement means in a bill of materials (component.metadata.set's); virtual?: true, a component with no geometry \
             (grease, paint, a label): listed in bills of materials with its quantity, never active (default activate false; true \
             is refused), and nothing can be put in it",
        ),
    CommandSpec::new("component.from_bodies", "Create Components from Bodies", crate::checked!("component.from_bodies", from_bodies)).begins_edit()
        .icon("component")
        .contract(&FROM_BODIES_CONTRACT)
        .output(output_schema_for::<FromBodiesResult>)
        .params(
            "bodies: [names], history?: bool (default false) → one new component per body in the active component, named after it; a \
             Body Transfer feature moves each body into its component and keeps it where it is in the world. With `history`, the \
             features that built the body, and the sketches and construction geometry only they use, move into its component \
             instead; a body whose history something else depends on moves as without it, and `notices` says why. All or none, in \
             one undo step; refused while the timeline is rolled back → components: [{component, body, feature?, history?: [names]}] \
             in the order of bodies, notices?",
        ),
    CommandSpec::new("component.activate", "Activate Component", crate::checked!("component.activate", activate))
        .icon("activate")
        .noundo()
        .doc_only()
        .contract(&ACTIVATE_CONTRACT)
        .output(output_schema_for::<ActivateResult>)
        .params("component: id or name (0 or \"root\" for the design); occurrence?, path?: exact placement used to author shared geometry"),
    CommandSpec::new("component.activate.parent", "Activate Parent", crate::checked!("component.activate.parent", activate_parent))
        .icon("finish_edit")
        .noundo()
        .doc_only()
        .enabled(below_the_design)
        .contract(&ACTIVATE_PARENT_CONTRACT)
        .output(output_schema_for::<ActivateResult>)
        .params(
            "no parameters → active: activates the parent of the active component, at the placement the active one sits in \
             (one level up a call; the design at the top); refused while the design itself is active",
        ),
    CommandSpec::new("component.edit_in_place", "Edit in Place", crate::checked!("component.edit_in_place", edit_in_place))
        .icon("edit")
        .noundo()
        .doc_only()
        .contract(&EDIT_IN_PLACE_CONTRACT)
        .output(output_schema_for::<EditInPlaceResult>)
        .params(
            "component: id or name of a linked component; path?: its placement (occurrence ids, default its first) → in the app \
             window: open the design it links in a tab of its own with the assembly drawn around it (component.finish_edit goes \
             back); fails when it is not linked, the assembly has no file yet, something is open or running in it, or the file is \
             missing, on a network location not allowed yet or open in another SolidCraft; asked during the agent's turn it opens \
             once the turn ends (queued: true); elsewhere it only checks",
        ),
    CommandSpec::new("component.finish_edit", "Finish Edit", crate::checked!("component.finish_edit", finish_edit))
        .icon("finish_edit")
        .noundo()
        .doc_only()
        .contract(&FINISH_EDIT_CONTRACT)
        .output(output_schema_for::<FinishEditResult>)
        .params(
            "no parameters → in the app window: go back from the linked design edited in place to its assembly, which reads it again; \
             fails while the design has unsaved changes (run file.save first) or something is open in it; asked during the agent's \
             turn it finishes once the turn ends (queued: true); elsewhere nothing changes",
        ),
    CommandSpec::new("component.list", "List Components", crate::checked!("component.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ListResult>)
        .params(
            "compact?: bool (counts of bodies, features, sketches and construction planes instead of their names; occurrences leave out \
             identity transforms; children as occurrence ids); bodies?: bool (with compact: body names, not their count). An occurrence's \
             transform is a column-major 4×4 (m[column][row]) with the translation in the last column. occurrence.move's matrix is that \
             same placement row by row: three rows, the translation in the last column of each",
        ),
    CommandSpec::new("component.properties", "Component Physical Properties", crate::checked!("component.properties", properties::component))
        .icon("mass_properties").noundo()
        .contract(&PROPERTIES_CONTRACT)
        .output(output_schema_for::<PropertiesResult>)
        .params("component?: id or name (default active); descendants?: bool (default true); about?: [x, y, z] | {point} | {axis} (what to give the moment of inertia about too: a point in mm; point: {vertex: [x, y, z]} or a construction point's name; axis: {edge: [x, y, z]} (straight or circular), {face: [x, y, z]} (cylinder, cone or torus), X, Y, Z, a construction axis's name, {sketch, curve} (a sketch line) or {origin?, dir}. A pick is a point on it in world mm, and body beside it, the body's name as the view shows it such as `Block (Block:2)`, says which placement of a part is meant; one that finds nothing, or an edge with no axis, is refused with the reason); measures the first placement, or all placements for root, including pending moves; material-aware mass and center of mass in world coordinates; volume, density, mass, center of mass and inertia_g_mm2 (the inertia tensor about the body's center of mass, world axes, integrated on its exact surfaces; a mesh body's from its triangles) only for closed, consistently oriented bodies; total.open_bodies_skipped counts open bodies excluded from volume/mass totals; a body the kernel cannot measure (degenerate or zero volume) is left out and named in unmeasured_bodies and warnings; when a closed body's inertia is unknown (a mesh body whose mesh does not close, or a failed exact integration, named in warnings), total.inertia_g_mm2 stays null and total.partial_inertia_g_mm2 (the other bodies, about the same centre) and total.inertia_omitted_bodies appear; total.first_moment_g_mm (mass × center of mass), inertia_g_mm2 about the total center of mass, principal_moments_g_mm2 (smallest first) and principal_axes (unit, right-handed); with about, total.inertia_about: {point, inertia_g_mm2} (the tensor about the point, world axes) or {axis: {origin, direction}, moment_g_mm2, radius_of_gyration_mm} (one moment about the line, the same either way along it); while total.inertia_g_mm2 is null, its inertia_g_mm2, or its moment_g_mm2 and radius_of_gyration_mm, are null too. A placement inside it that counts as a reference (its occurrence's bom_type, else its component's) adds nothing, nor does anything inside that; the placement measured counts whatever its type"),
    CommandSpec::new("body.collision", "Collision Shape", crate::checked!("body.collision", properties::body_collision))
        .icon("body")
        .contract(&properties::BODY_COLLISION_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::component::BodyCollisionResult>)
        .params("body: its name, or component: id or name for all its bodies; shape: auto|mesh|box|cylinder|sphere|none: what it looks like to a simulator (URDF export; box, cylinder and sphere are set in the body's bounding box). Copies of the body that still have the shape it had follow"),
    CommandSpec::new("body.mass", "Include in Mass", crate::checked!("body.mass", properties::body_mass))
        .icon("mass_properties")
        .contract(&properties::BODY_MASS_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::component::BodyMassResult>)
        .params("body: its name, or bodies: several, or component: id or name for all its own bodies; include: bool: false leaves the bodies out of the mass (a body there only to be seen, such as a cable or tendon drawn along its route): they keep their material and look but add no mass, centre of mass or inertia to component.properties, occurrence.properties, assembly.mass_properties, the bill of materials' weight or a URDF, MJCF, SDF or USD export, where they are still drawn and collide as body.collision says; a link holding only such bodies is written as a link with no closed body is (URDF, MJCF and SDF give it their token mass, USD writes its placement with no rigid body or mass); true counts them again; mass?: kg (one body; null takes it off): the body weighs that instead of its volume times its material's density, in all of those and the joint tools, its centre of mass its shape's and its inertia scaled with it; include or mass or both; saved in the design"),
    CommandSpec::new("body.visual_style", "Body Visual Style", crate::checked!("body.visual_style", properties::body_visual_style))
        .icon("style")
        .contract(&properties::BODY_VISUAL_STYLE_CONTRACT)
        .output(output_schema_for::<crate::schema::component::BodyVisualStyleResult>)
        .params("body: name, or bodies: [names], style: inherit|shaded_with_edges|shaded|wireframe|shaded_with_hidden_edges → bodies, style. Saves the style on each body. Use inherit to follow the view again"),
    CommandSpec::new("body.edge_lines", "Edge Lines", crate::checked!("body.edge_lines", properties::body_edge_lines))
        .icon("eye")
        .contract(&properties::BODY_EDGE_LINES_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::component::BodyEdgeLinesResult>)
        .params("body: its name, or bodies: several names; show?: bool (default true): false draws the bodies without their edge lines in every visual style (an overlay such as a thin label), true draws them as the style says; saved in the design"),
    CommandSpec::new("body.triangle_edges", "Triangle Edges", crate::checked!("body.triangle_edges", properties::body_triangle_edges))
        .icon("eye")
        .contract(&properties::BODY_TRIANGLE_EDGES_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::component::BodyTriangleEdgesResult>)
        .params("body: a mesh body's name, or bodies: several; show?: bool (default true): true draws each side of their triangles as a faint line in every visual style, edge lines shown or not, to inspect a mesh; false draws only their outlines; refused for a body that is not a mesh; saved in the design"),
    CommandSpec::new("component.physical_override", "Mass Override", crate::checked!("component.physical_override", properties::physical_override))
        .icon("mass_properties")
        .contract(&properties::PHYSICAL_OVERRIDE_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::component::PhysicalOverrideResult>)
        .params("component; mass?: kg; com?: [x, y, z] mm; inertia?: [xx, yy, zz, xy, xz, yz] kg m² (omit all to clear): what robot exports use for the component's own bodies. An opposite-hand part that follows it and still has the mirror image of its values takes the new ones'"),
    CommandSpec::new("occurrence.properties", "Occurrence Physical Properties", crate::checked!("occurrence.properties", properties::occurrence))
        .icon("mass_properties").noundo()
        .contract(&OCCURRENCE_PROPERTIES_CONTRACT)
        .output(output_schema_for::<OccurrencePropertiesResult>)
        .params("occurrence: id or name; path?: [occurrence ids] (required if nested under multiple instances); descendants?: bool (default true); about?: [x, y, z] | {point} | {axis} (a point in mm, or a point or axis picked or named, as in component.properties); with?: [[occurrence ids]…] (other placements measured together with this one, each a path from the top: bodies and total cover them all and placements has a row for each, with its mass, volume and area). Physical properties of this placement in world coordinates, including pending moves; volume, density, mass, center of mass and inertia_g_mm2 only for closed, consistently oriented bodies; total.open_bodies_skipped counts open bodies excluded from volume/mass totals; bodies the kernel cannot measure are left out and named in unmeasured_bodies and warnings; total inertia as in component.properties. A placement inside it that counts as a reference (its occurrence's bom_type, else its component's) adds nothing, nor does anything inside that; this placement counts whatever its type. placement: where the occurrence sits, in_parent and world, each {position (mm), axis, angle_deg, matrix (the 3×4 rows occurrence.move takes)}"),
    CommandSpec::new("component.rename", "Rename Component", crate::checked!("component.rename", rename))
        .icon("rename")
        .contract(&RENAME_CONTRACT)
        .output(output_schema_for::<RenameResult>)
        .params(
            "component: id or name (0 or \"root\" for the design); name: 1 to 128 characters, trimmed. Placements still named \
             after it follow. Refused for a component a linked design keeps → component, name",
        ),
    CommandSpec::new("component.delete", "Delete Component", crate::checked!("component.delete", delete))
        .icon("delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DeleteResult>)
        .params(
            "component: id or name, or components: [ids or names] (deleted together: the design is computed once, not once for \
             each); deletes it, its subcomponents, their placements and features, the joints and motion records on those \
             placements, and the components' images and decals; a part that a component outside it still places stays. Timeline \
             folders it empties go too, and the design becomes active when the active component went. Refused for the design \
             itself, for a component a linked design keeps, and for one that supplies a body transfer recorded outside it → \
             deleted: component ids, features: feature ids",
        ),
    CommandSpec::new("component.unlock", "Unlock Contents", crate::checked!("component.unlock", unlock))
        .icon("rigid_group")
        .contract(&UNLOCK_CONTRACT)
        .output(output_schema_for::<UnlockResult>)
        .params(
            "component: removes the rigid joints that hold its contents together (an imported assembly's rigid group), so its parts \
             move and take joints one by one → joints (the ids removed)",
        ),
    CommandSpec::new("component.move_bodies", "Move Bodies to Component", crate::checked!("component.move_bodies", move_bodies)).begins_edit()
        .icon("move")
        .contract(&MOVE_BODIES_CONTRACT)
        .output(output_schema_for::<MoveBodiesResult>)
        .params(
        "bodies: [names], component; component_path?: its placement to place them by (default: its only one, else the active \
         one; a component placed more than once gets them in every instance); from_path?: the placement of their component they \
         move from (default: its only one, else its first, where its bodies have their own names)",
    ),
    CommandSpec::new("component.copy_bodies", "Paste Bodies", copy_bodies).begins_edit().icon("paste").params(
        "bodies: [names, as the Browser shows them: a body seen in another placement of its component (`Cube (B:2)`) is copied \
         from there]; component?: where the copies go (default: the active one); component_path?: its placement to place them \
         by (default: its only one, else the active one; a component placed more than once gets them in every instance). Each \
         copy stays where its body is in the world; the copies' names come back as `bodies`",
    ),
    CommandSpec::new("component.paste_from_design", "Paste from Another Design", foreign::paste_from_design).begins_edit().icon("paste").params(
        "component?: where it goes (default: the active one); component_path?: its placement (default: the active one, else its \
         only one); placement?: `world` (default) or `origin`, where copied components go: at the same world coordinates, or \
         with the first one's origin on the target's origin, the others kept where they are from it (bodies always keep \
         their world coordinates). Pastes what was copied in another design: its bodies as imported bodies \
         (no history) in one Import feature, or its components as independent copies with their history, appearances, \
         joints and motion (as `component.paste_new`); the user parameters they use come along, renamed `w_2` when taken. \
         A component that uses what isn't in it (another body, sketch or parameter) is refused, saying what. Returns \
         `bodies` and `feature`, or the pasted components' `paths` (and `notices` naming what could not come across, such as a part's move typed in another design's units)",
    ),
    CommandSpec::new("component.move_sketches", "Move Sketches to Component", crate::checked!("component.move_sketches", move_sketches)).begins_edit()
        .icon("move")
        .contract(&MOVE_SKETCHES_CONTRACT)
        .output(output_schema_for::<MoveSketchesResult>)
        .params("sketches: [ids or names] (a number is an id; a string is an exact name, then an id), component; the sketches keep their own coordinates (component.move_features keeps them where they are in the world), except that a sketch on an exactly attached face stays where it is on the face"),
    CommandSpec::new(
        "component.move_sketches.to_parts",
        "Move Sketches to Their Parts",
        crate::checked!("component.move_sketches.to_parts", sketches_to_parts::to_parts),
    ).begins_edit()
    .icon("move")
    .contract(&MOVE_SKETCHES_TO_PARTS_CONTRACT)
    .output(output_schema_for::<MoveSketchesToPartsResult>)
    .params(
        "sketches?: [ids or names] (default: every sketch in the design) → moved, stayed, sketches [{sketch, name, component, part}], \
         kept [{sketch, name, code, reason}]. Each sketch whose plane is an exactly attached face of a part's body goes to that part, as \
         component.move_sketches moves it, and stays where it is on the face; the others (on an origin, construction or fixed \
         plane, on a body of the design itself, or already in their part) stay where they are. One undo step",
    ),
    CommandSpec::new("component.move_features", "Move Features to Component", crate::checked!("component.move_features", move_features::move_features)).begins_edit()
        .icon("move")
        .contract(&MOVE_FEATURES_CONTRACT)
        .output(output_schema_for::<MoveFeaturesResult>)
        .params(
            "features: [ids or names] (sketches too); component?: where they go (default: the active one) → moved, component, bodies. \
             Ids, names and timeline order stay; the geometry stays where it is in the world; the bodies the features made move with \
             them. Refused while the timeline is rolled back, for a component placed more than once, and for a move that would break \
             a feature or shift a body in the world, such as the copies a pattern left behind makes of a moved feature (nothing changes)",
        ),
    CommandSpec::new("browser.reparent", "Move to Component", crate::checked!("browser.reparent", reparent_items::reparent_items))
        .icon("move")
        .contract(&REPARENT_ITEMS_CONTRACT)
        .output(output_schema_for::<ReparentItemsResult>)
        .params(
            "Moves placements, features and bodies into a component. occurrences?: [ids or paths], features?: [ids or names], bodies?: [names], component?: where they go (default: the active \
             one), component_path?: its placement → component, occurrences, features, bodies (what moved). One undo step, all or \
             nothing: placements move first (taking what they hold), then features (taking the bodies they made), then the bodies \
             still elsewhere (a body transfer, which leaves its features behind)",
        ),
    CommandSpec::new("component.mirror", "Mirror Components", crate::checked!("component.mirror", mirror::mirror_components))
        .icon("mirror")
        .contract(&MIRROR_CONTRACT)
        .output(output_schema_for::<MirrorComponentsResult>)
        .params(
            "components: [component or occurrence names]; plane: XY|XZ|YZ|construction plane|{origin, normal}; as?: instance (default: the \
             same part, for a part symmetric about one of its own mid-planes) | opposite_hand (a new `<name> (mirror)` part, the exact \
             mirror image, with its mass override and collision shapes); symmetry?: auto|X|Y|Z (the part's own mid-plane); follow?: bool (default true: follows the source and the \
             plane). Joints are not copied. An instance of a part a Combine used up a body of, tools not kept, is a copy of its own \
             (`independent`), as occurrence.copy places it",
        ),
    CommandSpec::new("occurrence.copy", "Paste (Instance)", crate::checked!("occurrence.copy", copy_occurrence)).begins_edit()
        .icon("copy")
        .contract(&COPY_CONTRACT)
        .output(output_schema_for::<CopyResult>)
        .params("component (or occurrence): what to place again; path?: validates selected occurrence; parent?: component (default: the same parent); translate?: [x,y,z]; in_place?: bool (default false: the selected transform within the parent; true: where the selected placement is in the world, translate in world axes; a parent placed more than once is placed by parent_path?, else the active placement, and every instance gets the copy). Copies the selected effective transform, including pending moves. A part a Combine used up a body of, tools not kept, would lose it at every placement: it is placed as a copy of its own, made as Paste New makes it, and `independent` says so"),
    CommandSpec::new("component.paste_new", "Paste New", crate::checked!("component.paste_new", paste_new)).begins_edit()
        .icon("paste")
        .contract(&PASTE_NEW_CONTRACT)
        .output(output_schema_for::<PasteNewResult>)
        .params("component: independently copy its nested definition graph and history, materials and styles; occurrence?, path?: selected source placement; parent?: component the copy goes in (default: the source placement's; not the component or one inside it); in_place?, parent_path?: as occurrence.copy; translate?: [x,y,z]. Reassigned external bodies become base geometry; retained external links and omitted boundary joints are reported"),
    CommandSpec::new("occurrence.move", "Move Occurrence", crate::checked!("occurrence.move", move_occurrence)).begins_edit_when(crate::edit_start::captures_history)
        .icon("move")
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<MoveResult>)
        .params("occurrence; path?: exact placement; space?: local|world (default local); translate?: [x,y,z] (numbers or length expressions: an occurrence moved by expressions that name parameters keeps them and moves with them when the parameters change, along the axes the move was given in; other moves of it stay; a parameter they use can't be deleted, and a renamed one carries into them); axis?: [x,y,z], angle?: radians (a plain number; the reply adds angle_note saying so) or \"30 deg\", origin?: [x,y,z] (numbers or length expressions, kept like translate's: the point the turn is about moves the part by what the turn leaves behind when a parameter in it changes); to?: {position: [x,y,z], axis?: [x,y,z], angle?} or to_matrix?: [12 or 16 numbers] (absolute placement: where it goes in space, not a move; row-major like matrix, so component.list's column-major transform goes in transposed; not with translate/axis/angle/origin/matrix); matrix?: [12 or 16 numbers] (instead of translate/axis/angle/origin: a rigid move as a row-major 3x4 rotation-and-translation or 4x4 matrix, flat or as rows, its translation column (entries 4, 8 and 12) numbers or length expressions that are kept and followed like translate's; one that is a rotation only up to rounding is orthonormalised, a scale, shear or mirror is refused); tolerance?: largest accepted |RᵀR − I| (default 1e-9, at most 1e-3); capture?: bool (default true; false keeps it pending until Capture Position); move_grounded?: bool (default false: a grounded occurrence refuses; true moves it and it stays grounded). Nested occurrence definitions remain shared. Replies {occurrence, transform, pending} (with capture: false, also a warning when joints will put it back at the capture); when joints hold it to something fixed and put it back, transform is where it is and the reply adds reverted: true and a warning naming the joint. keep_joints?: true changes the plain rigid joints holding it in place (same names and partners) so they hold it where a translation puts it, as joint.edit translate_world, an offset that follows an expression keeping it with the shift added; a joint toward the fixed parts that is not plain rigid refuses the move, and parts it carries follow; one undo step (default false). until_contact?: {against?: [bodies or occurrences] (default every other solid body), clearance?: mm (default 0: stop this far short of touching), tolerance?: mm (above 0, at most 1, default 0.01)}: translate gives the direction and the longest travel, and the occurrence moves only as far as it can before one of its bodies comes within clearance of another, on the exact bodies (it ends on the clear side, within tolerance of the stop); found on the exact swept volume of each moving body, so nothing is passed through and no contact is missed; a body it touches, or is within clearance of, where it starts stops it only where the move brings them closer (into each other, when touching), one it overlaps does not stop it (a plug partly in its socket is pushed home); a body that cannot be swept refuses the move; translate's expressions are not kept; not with axis, angle, origin, matrix, to, to_matrix, base_transform, keep_joints or capture: false; the reply adds until_contact: {travel_mm (0 when joints put it back: reverted), requested_mm, stopped_by: {a: a body of the occurrence, b} | null (it met nothing and moved the whole translate), touching_at_start, overlapping_at_start, unchecked: [{a, b}] (mesh or open bodies: not measured, never a stop)}"),
    CommandSpec::new("occurrence.drag", "Drag Occurrence", crate::checked!("occurrence.drag", drag::drag)).begins_edit()
        .icon("move")
        .contract(&DRAG_CONTRACT)
        .output(output_schema_for::<DragResult>)
        .params(
        "occurrence or path: exact placement; at: [x,y,z] world point on it; point: [x,y,z] where it goes; or instead of at/point \
         rotate: {origin: [x,y,z], axis: [x,y,z], angle: radians}, a turn about that world line. Moves the placement by \
         point - at, or turns it, (with any chain of joints it is in that is joined to nothing grounded) and captures its position; other pending \
         moves stay pending. Shared definitions move in all placements. Grounded parts and parts joints hold to something fixed are refused (joint.reach moves those)",
    ),
    CommandSpec::new("occurrence.align", "Align Occurrence", crate::checked!("occurrence.align", align::align)).begins_edit()
        .icon("align")
        .contract(&ALIGN_CONTRACT)
        .output(output_schema_for::<OccurrenceAlignResult>)
        .params(
            "occurrence?, occurrences?, path?, paths?: placements to move together; from | from_face | from_plane; to | to_face | to_plane; or from_frame and to_frame (joint origins) with match_axes: [tx, ty, tz, rx, ry, rz] (six booleans for movement and rotation in source axes), angle?: extra turn in degrees; \
             flip?: bool; coaxial?: bool (two circle_center sides: onto the target's axis, keeping the place along it); capture?: bool (default true); move_grounded?: bool (default false). Moves only the chosen occurrence placements in \
             world coordinates without changing shared component geometry; a placement inside a component placed more than once moves in \
             every placement of it, and the reply's `shared` lists those paths; when joints hold a placement to something fixed and put \
             it back, the reply adds reverted: true and a warning naming the joint",
        ),
    CommandSpec::new("occurrence.ground", "Ground", crate::checked!("occurrence.ground", ground))
        .icon("ground")
        .contract(&GROUND_CONTRACT)
        .output(output_schema_for::<GroundResult>)
        .params("occurrence; path?: exact placement (only checked); grounded?: bool (default toggles) → grounded; transform: placement within its parent; moved: names of occurrences whose world placement changed; errors, conflicts: joint issues in the assembly solve"),
    CommandSpec::new("occurrence.rename", "Rename Instance", crate::checked!("occurrence.rename", rename_occurrence))
        .icon("rename")
        .contract(&RENAME_OCCURRENCE_CONTRACT)
        .output(output_schema_for::<RenameOccurrenceResult>)
        .params(
            "occurrence: id or name; name: 1 to 128 characters, trimmed (one another placement or component has takes the next free \
             number; a bare number or `root` is refused). Names this placement only: its component and the other placements keep \
             theirs. One inside a component placed more than once has the name in every copy of it. Named `Component:3`, it follows component.rename \
             again. Refused for a placement a linked design keeps → occurrence, name",
        ),
    CommandSpec::new("occurrence.reparent", "Move to Component", reparent::reparent).icon("move").params(
        "occurrence; path?: exact placement; parent: component id or name (0 or \"root\" for the design); parent_path?: the parent's \
         placement to place it by (default: its only one, else the active one; every instance of the parent gets it). The placement \
         keeps its world position; a move that would break a feature is refused",
    ),
    CommandSpec::new("component.capture_position", "Capture Position", crate::checked!("component.capture_position", capture))
        .at("SOLID", "POSITION")
        .icon("capture")
        .contract(&CAPTURE_POSITION_CONTRACT)
        .output(output_schema_for::<CapturePositionResult>)
        .params("keeps pending occurrence moves and saves every moving joint's values → captured, joints; when joints put occurrences back, reverted (their names) and a warning"),
    CommandSpec::new("component.revert_position", "Revert Position", crate::checked!("component.revert_position", revert))
        .at("SOLID", "POSITION")
        .icon("revert")
        .contract(&REVERT_POSITION_CONTRACT)
        .output(output_schema_for::<RevertPositionResult>)
        .params(
            "occurrences?: [ids] (default all); drops selected pending occurrence moves; with no occurrences the joints also go back to \
             the values Capture Position saved (clamped to limits) → reverted, joints",
        ),
];

const ALIGN_CONTRACT: TypedContract<OccurrenceAlignParams> = TypedContract::new();

/// A typed reply as the JSON a handler returns.
pub(super) fn reply<T: serde::Serialize>(value: T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn key(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

pub(super) fn component(s: &Session, p: &Value, k: &str, cmd: &str) -> Result<u64> {
    let kk = key(p.get(k)).ok_or_else(|| bad(cmd, format!("`{k}` must be a component id or name")))?;
    s.doc.resolve_component(&kk).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{kk}`")))
}

pub(super) fn occurrence(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    let kk = key(p.get("occurrence")).ok_or_else(|| bad(cmd, "`occurrence` must be an id or name"))?;
    if let Some(o) = s.doc.active_occurrences().find(|o| o.id.to_string() == kk || o.name == kk) {
        return Ok(o.id);
    }
    // A component name: its occurrence when it has exactly one (a name that is only digits is an id, never a component).
    let component = match kk.parse::<u64>() {
        Ok(_) => None,
        Err(_) => s.doc.resolve_component(&kk).map_err(|error| bad(cmd, error.to_string()))?.filter(|c| *c != 0),
    };
    let Some(component) = component else { return Err(bad(cmd, format!("no occurrence `{kk}`"))) };
    let of: Vec<_> = s.doc.active_occurrences().filter(|o| o.component == component).collect();
    match of.as_slice() {
        [only] => Ok(only.id),
        [] => Err(bad(cmd, format!("no occurrence `{kk}`: component `{kk}` is not placed anywhere"))),
        many => {
            let names = many.iter().map(|o| format!("`{}`", o.name)).collect::<Vec<_>>().join(", ");
            Err(bad(cmd, format!("no occurrence `{kk}`: component `{kk}` has {names}; name one of them")))
        }
    }
}

fn translation(t: Vec3) -> Mat {
    solidcraft_doc::rigid(t, Vec3::ZERO, Vec3::Z, 0.0)
}

pub(crate) fn move_vector(p: &Value, key: &str, default: Vec3, coordinate: bool, cmd: &str) -> Result<Vec3> {
    let v = match p.get(key) {
        None => default,
        Some(value) => vec3(value).ok_or_else(|| bad(cmd, format!("{key} must contain three finite numbers")))?,
    };
    if !v.is_finite() || (coordinate && [v.x, v.y, v.z].iter().any(|x| x.abs() > 1e9)) {
        return Err(bad(cmd, format!("{key} exceeds supported numeric range")));
    }
    Ok(v)
}

fn set_part_property(s: &mut Session, id: u64, key: &str, value: Value) -> Result<()> {
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) {
        c.metadata.set(solidcraft_doc::metadata::Owner::Component, key, value)?;
    }
    Ok(())
}

/// Refuse a change that puts something into a virtual component (`Document::virtual_holding`),
/// naming it; one a damaged file already filled is left as it is.
pub(crate) fn refuse_filled_virtual(before: &Document, after: &Document) -> Result<()> {
    let held = after.virtual_holding();
    if held.is_empty() {
        return Ok(());
    }
    let was = before.virtual_holding();
    let Some(id) = held.into_iter().find(|id| !was.contains(id)) else { return Ok(()) };
    let name = after.components.iter().find(|c| c.id == id).map_or("", |c| c.name.as_str());
    Err(EngineError::Other(format!("`{name}` is a virtual component: it can't hold bodies, sketches or components")))
}

/// A point of `occurrence.move` (`translate`, `origin`), numbers or length expressions
/// (`["0 mm", "dy", 0]`, #8192): what it works out to now, and per axis the expression to keep,
/// for those that name a parameter (text that names none, such as `"5 mm"`, is kept as its number).
fn expressed_point(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<(Vec3, [Option<String>; 3])> {
    let mut kept: [Option<String>; 3] = Default::default();
    let entries = match p.get(key) {
        Some(Value::Array(a)) if a.len() == 3 && a.iter().any(Value::is_string) => a,
        _ => return Ok((move_vector(p, key, Vec3::ZERO, true, cmd)?, kept)),
    };
    let mut v = [0.0; 3];
    for ((entry, slot), keep) in entries.iter().zip(v.iter_mut()).zip(kept.iter_mut()) {
        *slot = match entry {
            Value::Number(n) => n.as_f64().ok_or_else(|| bad(cmd, format!("{key} entries must be numbers or length expressions")))?,
            Value::String(e) => {
                let x = crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Length)
                    .map_err(|err| bad(cmd, format!("{key}: {err}")))?;
                if !solidcraft_doc::expr::references(e).is_empty() {
                    *keep = Some(e.trim().to_string());
                }
                x
            }
            _ => return Err(bad(cmd, format!("{key} entries must be numbers or length expressions"))),
        };
    }
    if v.iter().any(|x| !x.is_finite() || x.abs() > 1e9) {
        return Err(bad(cmd, format!("{key} exceeds supported numeric range")));
    }
    Ok((Vec3::new(v[0], v[1], v[2]), kept))
}

/// An expressed move as typed, before its frame (`space`) is known.
fn kept_move(
    translate: [Option<String>; 3],
    at: [f64; 3],
    origin: [Option<String>; 3],
    origin_at: [f64; 3],
    rotation: Mat,
) -> solidcraft_doc::ExpressedMove {
    solidcraft_doc::ExpressedMove { translate, at, frame: solidcraft_doc::IDENTITY, world: false, origin, origin_at, rotation, grounded_ok: false }
}

/// Move the occurrences whose expressed moves a parameter change moved (#8192), pending moves of
/// them included. True when one moved.
pub(crate) fn follow_expressed_moves(s: &mut Session) -> bool {
    let mut moved_any = false;
    let shifts = s.doc.expressed_move_shifts();
    if !shifts.is_empty() {
        // Each moved placement by its id, from one look through the design (the first with an id,
        // as a search finds it): a parameter can move every placement.
        let mut at: HashMap<u64, usize> = HashMap::with_capacity(s.doc.occurrences.len());
        for (i, o) in s.doc.occurrences.iter().enumerate() {
            at.entry(o.id).or_insert(i);
        }
        let before: Vec<(usize, Mat)> = shifts
            .iter()
            .filter(|x| x.shift != Vec3::ZERO)
            .filter_map(|x| {
                let i = *at.get(&x.occurrence)?;
                s.doc.occurrences.get(i).map(|o| (i, o.transform))
            })
            .collect();
        for shift in shifts.iter().filter(|x| x.shift != Vec3::ZERO) {
            if let Some(m) = s.pending_moves.get_mut(&shift.occurrence) {
                *m = solidcraft_doc::mat_mul(&translation(shift.shift), m);
            }
            // The exploded view's entry is what makes a pending move display only: it moves with it.
            if let Some(m) = s.exploded.get_mut(&shift.occurrence) {
                *m = solidcraft_doc::mat_mul(&translation(shift.shift), m);
            }
        }
        let doc = s.doc_mut();
        doc.apply_expressed_shifts(&shifts);
        for (i, prev) in before {
            let placed = doc.occurrences.get(i).filter(|o| o.base_transform.is_some()).and_then(|o| doc.placed_by_joints(o.id)).copied();
            if let Some(o) = doc.occurrences.get_mut(i) {
                let next = o.transform;
                o.adjust_base_under(placed.as_ref(), &prev, &next);
            }
        }
        moved_any |= shifts.iter().any(|x| x.shift != Vec3::ZERO);
    }
    if replay_pending_move_records(s) {
        moved_any = true;
    }
    moved_any
}

fn replay_pending_move_records(s: &mut Session) -> bool {
    if s.pending_move_records.is_empty() {
        return false;
    }
    let (vals, _) = s.doc.param_values();
    let occs = s.doc.occurrences.clone();
    let mut transforms: HashMap<u64, Mat> = occs.iter().map(|o| (o.id, o.transform)).collect();
    let mut first_of: HashMap<u64, usize> = HashMap::with_capacity(occs.len());
    let mut by_id: HashMap<u64, usize> = HashMap::with_capacity(occs.len());
    for (idx, occ) in occs.iter().enumerate() {
        by_id.entry(occ.id).or_insert(idx);
        first_of.entry(occ.component).or_insert(idx);
    }
    let mut latest: BTreeMap<u64, Mat> = BTreeMap::new();
    let mut changed = false;
    for record in &mut s.pending_move_records {
        let Some(&idx) = by_id.get(&record.occurrence) else { continue };
        let Some(occ) = occs.get(idx) else { continue };
        let Ok(delta) = record.step.eval_delta(&vals) else {
            transforms.insert(record.occurrence, record.after);
            latest.insert(record.occurrence, record.after);
            continue;
        };
        let cur = transforms.get(&record.occurrence).copied().unwrap_or(occ.transform);
        let local_delta = if record.step.space == MoveSpace::Local || occ.parent == 0 {
            delta
        } else {
            let parent_world = record
                .step
                .path
                .as_deref()
                .and_then(|path| {
                    let (&last, prefix) = path.split_last()?;
                    if last != occ.id {
                        return None;
                    }
                    let (mut m, mut c) = (solidcraft_doc::IDENTITY, 0);
                    for id in prefix {
                        let o = occs.iter().find(|o| o.id == *id && o.parent == c)?;
                        let t = transforms.get(&o.id).copied().unwrap_or(o.transform);
                        m = solidcraft_doc::mat_mul(&m, &t);
                        c = o.component;
                    }
                    (c == occ.parent).then_some(m)
                })
                .unwrap_or_else(|| {
                    let mut m = solidcraft_doc::IDENTITY;
                    let mut c = occ.parent;
                    for _ in 0..solidcraft_doc::MAX_PLACEMENT_DEPTH {
                        if c == 0 {
                            break;
                        }
                        let Some(&p_idx) = first_of.get(&c) else { break };
                        let Some(p_occ) = occs.get(p_idx) else { break };
                        let t = transforms.get(&p_occ.id).copied().unwrap_or(p_occ.transform);
                        m = solidcraft_doc::mat_mul(&t, &m);
                        c = p_occ.parent;
                    }
                    m
                });
            let Some(inv) = solidcraft_doc::mat_inverse(&parent_world) else {
                transforms.insert(record.occurrence, record.after);
                latest.insert(record.occurrence, record.after);
                continue;
            };
            solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&inv, &delta), &parent_world)
        };
        let next = solidcraft_doc::mat_mul(&local_delta, &cur);
        if solidcraft_doc::is_placement(&next) {
            if record.after != next {
                record.after = next;
                changed = true;
            }
            transforms.insert(record.occurrence, next);
            latest.insert(record.occurrence, next);
        }
    }
    for (id, next) in latest {
        if s.pending_moves.get(&id) != Some(&next) {
            s.pending_moves.insert(id, next);
            changed = true;
        }
    }
    if changed {
        s.revision += 1;
    }
    changed
}

pub(crate) fn valid_position(m: &Mat) -> bool {
    solidcraft_doc::is_placement(m)
}

/// `component.create`: a new, empty component placed once in `parent` (default: the active
/// component), and made the active one unless `activate` is false. Insert Design makes its
/// component through this too.
pub(super) fn new_component(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.create";
    if let Some(params) = p.as_object()
        && let Some(key) = params
            .keys()
            .find(|key| !matches!(key.as_str(), "name" | "parent" | "parent_path" | "activate" | "grounded" | "bom_quantity" | "virtual"))
    {
        let hint = if params.contains_key("bodies") { "; use component.move_bodies or component.from_bodies to move bodies" } else { "" };
        return Err(bad(
            cmd,
            format!("unknown parameter `{key}`; accepted parameters: name, parent, parent_path, activate, grounded, bom_quantity, virtual{hint}"),
        ));
    }
    let parent = if p.get("parent").is_some() { component(s, p, "parent", cmd)? } else { s.active_component };
    if let Some(why) = super::component_link::kept_component_refusal(s, parent) {
        return Err(bad(cmd, why));
    }
    let parent_path = if let Some(value) = p.get("parent_path") {
        let path = value
            .as_array()
            .filter(|a| a.len() < 64)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .ok_or_else(|| bad(cmd, "parent_path must list up to 63 occurrence ids"))?;
        let component = if path.is_empty() { 0 } else { s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?.component };
        if component != parent {
            return Err(bad(cmd, "parent_path belongs to another component"));
        }
        path
    } else if parent == s.active_component {
        s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(parent))
    } else {
        s.doc.first_path(parent)
    };
    if parent_path.len() >= 64 {
        return Err(bad(cmd, "new component exceeds occurrence depth limit"));
    }
    let made_virtual = p.get("virtual").and_then(Value::as_bool) == Some(true);
    let activate = p.get("activate").and_then(Value::as_bool);
    if made_virtual && activate == Some(true) {
        return Err(bad(cmd, "a virtual component can't be the active component"));
    }
    let grounded = match p.get("grounded") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "grounded must be true or false"))?),
    };
    let id = s.doc_mut().add_component(str_(p, "name"), parent)?;
    if let Some(grounded) = grounded
        && let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.component == id)
    {
        o.grounded = grounded;
    }
    if let Some(text) = p.get(BOM_QUANTITY).filter(|q| !q.is_null()) {
        let text = text.as_str().ok_or_else(|| bad(cmd, format!("`{BOM_QUANTITY}` is an expression, as text")))?;
        crate::cmd::features::typed(text).and_then(|()| bom::amount(&s.doc, text)).map_err(|e| bad(cmd, format!("`{BOM_QUANTITY}`: {e}")))?;
        set_part_property(s, id, BOM_QUANTITY, json!(text))?;
    }
    if made_virtual {
        set_part_property(s, id, VIRTUAL, json!(true))?;
    }
    if activate.unwrap_or(!made_virtual) {
        let mut path = parent_path;
        if let Some(o) = s.doc.occurrence_of(id) {
            path.push(o.id);
        }
        s.active_component = id;
        s.active_occurrence_path = Some(path);
    }
    let name = s.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    let occ = s.doc.occurrence_of(id);
    reply(CreateResult {
        component: id,
        name,
        parent,
        occurrence: occ.map(|o| o.id),
        grounded: occ.is_some_and(|o| o.grounded),
        param_warnings: Vec::new(),
    })
}

fn from_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    transfer::from_bodies(s, p)
}

/// The app window opens the edit in place from what this returns; here the component and its
/// placement are only checked.
fn edit_in_place(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.edit_in_place";
    let id = component(s, p, "component", cmd)?;
    if !s.doc.links.get(&id).is_some_and(|link| link.is_design()) {
        return Err(bad(cmd, "that component is not linked to a design"));
    }
    let path = match p.get("path") {
        Some(_) => serde_json::from_value::<Vec<u64>>(p["path"].clone()).map_err(|_| bad(cmd, "`path` must be occurrence ids"))?,
        None => s.doc.first_path(id),
    };
    if s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?.component != id {
        return Err(bad(cmd, "`path` is a placement of another component"));
    }
    serde_json::to_value(EditInPlaceResult { component: id, path, ..Default::default() }).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The app window finishes an edit in place (it knows the part's tab and its assembly); here
/// there is none, so nothing changes.
fn finish_edit(_s: &mut Session, _p: &Value) -> Result<Value> {
    serde_json::to_value(FinishEditResult::default()).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// `component.activate`: makes a component the active one, which new sketches and features go
/// into, with the exact placement to author in when `occurrence` or `path` names one.
fn activate(s: &mut Session, p: &Value) -> Result<Value> {
    let id = component(s, p, "component", "component.activate")?;
    if s.doc.components.iter().any(|c| c.id == id && c.metadata.is_virtual()) {
        return Err(bad("component.activate", "a virtual component can't be the active component: it holds no geometry"));
    }
    // What is made in the active component is that component's: one a link keeps is its linked
    // design's, and Update Links would take what was made here with it.
    if let Some(why) = super::component_link::kept_component_refusal(s, id) {
        return Err(bad("component.activate", why));
    }
    let path = if p.get("path").is_some() || p.get("occurrence").is_some() {
        let occurrence = occurrence(s, p, "component.activate")?;
        let path = occurrence_path(s, p, occurrence, "component.activate")?;
        if s.occurrence_placement(&path)?.component != id {
            return Err(bad("component.activate", "path belongs to another component"));
        }
        Some(path)
    } else {
        None
    };
    s.active_component = id;
    s.active_occurrence_path = path;
    s.settle_active_placement();
    s.revision += 1;
    reply(ActivateResult { active: id, param_warnings: Vec::new() })
}

/// `component.activate.parent` is offered only below the design.
fn below_the_design(s: &Session) -> std::result::Result<(), String> {
    if s.active_component != 0 { Ok(()) } else { Err("the design is active: it has no parent to return to".into()) }
}

/// The parent is where the active placement's path leads one step short of its end, so a part
/// placed in two assemblies goes back to the one it was activated in.
fn activate_parent(s: &mut Session, _p: &Value) -> Result<Value> {
    let mut path = s.active_path();
    path.pop();
    let parent = s.doc.path_placement(&path).map_or(0, |(component, _)| component);
    s.active_component = parent;
    s.active_occurrence_path = (!path.is_empty()).then_some(path);
    s.revision += 1;
    reply(ActivateResult { active: parent, param_warnings: Vec::new() })
}

/// `component.list`: the design and every component with its bodies, features, sketches,
/// construction planes, occurrences and children, and for a component a link keeps, the linked
/// component that keeps it. `compact` gives counts in place of names, for a large assembly.
fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.model.state();
    let doc = &s.doc;
    // Compact: what a large assembly needs to be found around in, without every name and matrix.
    let compact = bool_(p, "compact").unwrap_or(false);
    let names = |v: Vec<&str>| if compact { NamesOrCount::Count(v.len()) } else { NamesOrCount::Names(v.into_iter().map(str::to_string).collect()) };
    let body_names = !compact || bool_(p, "bodies").unwrap_or(false);
    let placement = |o: &Occurrence| {
        if !compact {
            return PlacementEntry::Full(PlacementInfo::from(o));
        }
        let moved = o.transform.iter().flatten().zip(solidcraft_doc::IDENTITY.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-12);
        PlacementEntry::Compact(CompactPlacement {
            id: o.id,
            name: o.name.clone(),
            parent: o.parent,
            grounded: o.grounded,
            transform: moved.then_some(o.transform),
            bom_type: o.bom_type,
        })
    };
    // Each component's bodies, features, occurrences and children, grouped once rather than
    // searched for every component (thousands of each in a design with many components).
    let mut bodies_of: HashMap<u64, Vec<&str>> = HashMap::new();
    for b in &st.bodies {
        bodies_of.entry(doc.model_body_component(b)).or_default().push(b.name.as_str());
    }
    let mut features_of: HashMap<u64, Vec<&Feature>> = HashMap::new();
    for f in &doc.features {
        features_of.entry(f.component).or_default().push(f);
    }
    let (mut occurrences_of, mut children_of): (HashMap<u64, Vec<&Occurrence>>, HashMap<u64, Vec<&Occurrence>>) = Default::default();
    for o in doc.active_occurrences() {
        occurrences_of.entry(o.component).or_default().push(o);
        children_of.entry(o.parent).or_default().push(o);
    }
    // The components linked assemblies keep for their designs' own, by the linked component.
    let kept_by: HashMap<u64, u64> = doc
        .links
        .iter()
        .filter_map(|(top, link)| Some((*top, link.tree.as_ref()?)))
        .flat_map(|(top, tree)| tree.components.values().map(move |kept| (*kept, top)))
        .collect();
    let node = |id: u64, name: &str, parent: Option<u64>| {
        let bodies = bodies_of.get(&id).cloned().unwrap_or_default();
        let features = features_of.get(&id).map(Vec::as_slice).unwrap_or_default();
        let named = |keep: fn(&FeatureKind) -> bool| -> Vec<&str> { features.iter().filter(|f| keep(&f.kind)).map(|f| f.name.as_str()).collect() };
        let sketches = named(|k| matches!(k, FeatureKind::Sketch { .. }));
        let construction = named(|k| matches!(k, FeatureKind::ConstructionPlane { .. }));
        let features = named(|k| !matches!(k, FeatureKind::Sketch { .. } | FeatureKind::ConstructionPlane { .. }));
        let occurrences: Vec<PlacementEntry> = occurrences_of.get(&id).into_iter().flatten().map(|o| placement(o)).collect();
        let children: Vec<ChildEntry> = children_of
            .get(&id)
            .into_iter()
            .flatten()
            .map(|o| if compact { ChildEntry::Id(o.id) } else { ChildEntry::Full(PlacementInfo::from(*o)) })
            .collect();
        let bodies =
            if body_names { NamesOrCount::Names(bodies.into_iter().map(str::to_string).collect()) } else { NamesOrCount::Count(bodies.len()) };
        ComponentNode {
            id,
            name: name.to_string(),
            parent,
            bodies,
            features: names(features),
            sketches: names(sketches),
            construction: names(construction),
            occurrences,
            children,
            link: kept_by.get(&id).copied(),
        }
    };
    let mut out = vec![node(0, &doc.name, None)];
    for c in &doc.components {
        out.push(node(c.id, &c.name, Some(c.parent)));
    }
    reply(ListResult {
        active: s.active_component,
        active_path: s.active_occurrence_path.clone().unwrap_or_default(),
        components: out,
        pending_moves: s.pending_moves.keys().copied().collect(),
        param_warnings: Vec::new(),
    })
}

/// Placements of component `id` still named after it (`Old:2`) follow its rename to `new` (#1665); others keep their name.
/// A name another placement of the design has already (`Nut:1`, where another part is called `Nut`)
/// is not taken twice: the placement gets the first free number instead, as a new one would, since
/// commands find a placement by its name.
pub(super) fn rename_placements(d: &mut Document, id: u64, old: &str, new: &str) {
    let number = |name: &str| placement_number(old, name).map(str::to_string);
    let mut taken: std::collections::HashSet<String> =
        d.occurrences.iter().filter(|o| o.component != id || number(&o.name).is_none()).map(|o| o.name.clone()).collect();
    // `taken` only grows, so every number below `free` stays taken: the search carries on from it.
    let mut free = 0usize;
    for o in d.occurrences.iter_mut().filter(|o| o.component == id) {
        let Some(k) = number(&o.name) else { continue };
        let mut name = format!("{new}:{k}");
        while taken.contains(&name) {
            free += 1;
            name = format!("{new}:{free}");
        }
        taken.insert(name.clone());
        o.name = name;
    }
}

/// `component.rename`: a new name for a component, or for the design itself when the component
/// is the root.
fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.rename";
    let id = component(s, p, "component", cmd)?;
    // Its name is the linked design's, which Update Links writes again.
    if let Some(why) = super::component_link::kept_component_refusal(s, id) {
        return Err(bad(cmd, why));
    }
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 128)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    let st = s.model.state();
    let placed = s.doc.body_frames_with_source(&st);
    let d = s.doc_mut();
    if id == 0 {
        d.name = name.to_string();
    } else if let Some(c) = d.components.iter_mut().find(|c| c.id == id) {
        let old = std::mem::replace(&mut c.name, name.to_string());
        rename_placements(d, id, &old, name);
        // A sketch projecting a body of one of those placements keeps it.
        super::sketch_project::follow_placed_renames(d, &st, &placed, None);
    }
    reply(RenameResult { component: id, name: name.to_string(), param_warnings: Vec::new() })
}

/// The number of a placement still named after its component (`Block:2` of `Block`), which
/// follows the component's name; `None` for one with a name of its own.
fn placement_number<'a>(component: &str, placement: &'a str) -> Option<&'a str> {
    let number = placement.strip_prefix(component)?.strip_prefix(':')?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(number)
}

impl Session {
    /// Whether placement `occurrence` has a name of its own, as an import or `occurrence.rename`
    /// gives it, which `component.rename` leaves alone.
    pub fn occurrence_has_own_name(&self, occurrence: u64) -> bool {
        self.doc
            .occurrences
            .iter()
            .find(|o| o.id == occurrence)
            .is_some_and(|o| self.doc.components.iter().find(|c| c.id == o.component).is_some_and(|c| placement_number(&c.name, &o.name).is_none()))
    }
}

/// `occurrence.rename`: a new name for one placement.
fn rename_occurrence(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.rename";
    let id = occurrence(s, p, cmd)?;
    // Its name is the linked design's, which Update Links writes again.
    if let Some(why) = super::component_link::kept_occurrence_refusal(s, id) {
        return Err(bad(cmd, why));
    }
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 128)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    let part = s.doc.occurrences.iter().find(|o| o.id == id).filter(|o| o.name != name).map(|o| o.component);
    // Commands read a number as an id, also one a later placement gets, and `root` as the design.
    if part.is_some() && (name.parse::<u64>().is_ok() || name.eq_ignore_ascii_case("root")) {
        return Err(bad(cmd, format!("`{name}` can't name an instance: commands read it as an id. Add a letter or a word to it")));
    }
    // They find a placement by its name, or by its component's when that is placed once, so
    // neither may be another one's.
    let taken = |n: &str| {
        part.is_some_and(|part| {
            s.doc.occurrences.iter().any(|o| o.id != id && o.name == n) || s.doc.components.iter().any(|c| c.id != part && c.name == n)
        })
    };
    let name = if taken(name) { solidcraft_doc::copy_name(name, taken) } else { name.to_string() };
    let st = s.model.state();
    let placed = s.doc.body_frames_with_source(&st);
    let d = s.doc_mut();
    if let Some(o) = d.occurrences.iter_mut().find(|o| o.id == id) {
        o.name.clone_from(&name);
        // A sketch projecting a body of this placement keeps it.
        super::sketch_project::follow_placed_renames(d, &st, &placed, None);
    }
    reply(RenameOccurrenceResult { occurrence: id, name, param_warnings: Vec::new() })
}

/// `component.delete`: removes a component, or each of a list, with its subcomponents, occurrences
/// and features. The design becomes the active component when the active one was among them.
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.delete";
    // A list is resolved whole against the design as it is, before anything goes.
    let ids = match (p.get("component"), p.get("components")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `component` or `components`, not both")),
        (None, Some(Value::Array(list))) if !list.is_empty() && list.len() <= 10_000 => {
            list.iter().map(|c| component(s, &json!({"component": c}), "component", cmd)).collect::<Result<Vec<_>>>()?
        }
        (None, Some(_)) => return Err(bad(cmd, "`components` must be a list of component ids or names")),
        (_, None) => vec![component(s, p, "component", cmd)?],
    };
    // What built before and fails now is named in the reply, as `timeline.delete` names it: a plane
    // made on the component's origin, and what was built on that plane, are left failing.
    let worked = super::working_features(s);
    let rolled_back = s.doc.marker.is_some().then(|| (s.doc.clone(), s.model.clone()));
    // A weld-on part inside it that stays, placed elsewhere too, loses the feet that go.
    let welded = super::weld_on::keep::welded(s);
    let mut deleted = delete_components(s, &ids, cmd)?;
    super::weld_on::keep::refit(s, welded)?;
    s.refresh();
    let failing = match &rolled_back {
        Some((before_doc, before)) => super::newly_failing_in_history(s, before_doc, before),
        None => super::newly_failing_features(s, &worked),
    };
    deleted.failing = (!failing.is_empty()).then_some(failing);
    reply(deleted)
}

/// Removes the components `ids` in turn, each with its subcomponents, occurrences and features,
/// as `component.delete` removes one, in one change of the document: what the removals read of
/// the evaluated model (the bodies' owners and names, the parts each Import builds) is read once,
/// before the first, so the model needs evaluating once after the last rather than once after
/// each. On a large design each evaluation can be a rebuild of minutes. Which parts an Import
/// left skips is settled after the last, from the components that went: one inside the tree of
/// another of `ids` can stay for a placement outside it.
///
/// A component that went with one removed before it (a subcomponent of it) is passed over.
/// Refused, as `component.delete` refuses one, when one of them is the design itself or a
/// component a linked design keeps; the caller's command then changes nothing.
pub(super) fn delete_components(s: &mut Session, ids: &[u64], cmd: &str) -> Result<DeleteResult> {
    if ids.contains(&0) {
        return Err(bad(cmd, "the design itself can't be deleted"));
    }

    // Pin surviving features' evaluated body names before removing these components, so even a
    // design loaded in memory without `Session::opened_at` keeps disambiguated names stable.
    s.pin_body_names();
    let imported = imported_body_owners(s);
    let made = s.made_bodies();
    let (placed_doc, placed_state) = (s.doc.clone(), s.model.state());
    let body_owners: Vec<(String, u64, u64)> =
        s.model.state().bodies.iter().map(|b| (b.name.clone(), b.feature, s.doc.model_body_component(b))).collect();
    let prev_links: Vec<(u64, Vec<String>)> =
        s.doc.links.iter().map(|(&c, l)| (c, l.inherited.iter().map(|p| p.material.clone()).collect())).collect();
    let inputs: Vec<(u64, Vec<String>)> = s.doc.features.iter().map(|f| (f.id, f.param_names.clone())).collect();
    let feature_bodies = super::browser::held_body_names(s);
    // The timeline folders that hold something now: one the removal empties goes with it (#24529).
    let held: std::collections::BTreeSet<ObjectId> =
        s.doc.timeline_groups.iter().filter(|g| !g.features.is_empty() || !g.joints.is_empty()).map(|g| g.id).collect();
    let welds: Vec<u64> = s.doc.weld_parts.values().filter_map(|part| part.weld).collect();
    let mut removed = solidcraft_doc::RemovedTree::default();
    for &id in ids {
        // A parent removed before it took it along.
        if !s.doc.components.iter().any(|c| c.id == id) {
            continue;
        }
        // A linked design's own component is that design's to remove: deleted here, its bodies
        // would stay behind and Update Links would bring it back.
        if let Some(why) = super::component_link::kept_component_refusal(s, id) {
            return Err(bad(cmd, why));
        }
        let tree = s.doc_mut().remove_component_tree(id).map_err(|e| match e {
            solidcraft_doc::DocError::Invalid(msg) => bad(cmd, msg),
            e => e.into(),
        })?;
        removed.components.extend(tree.components);
        removed.features.extend(tree.features);
        removed.deleted.extend(tree.deleted);
    }
    let welds: Vec<u64> = welds.into_iter().filter(|id| !s.doc.welds.iter().any(|w| w.id == *id)).collect();
    super::weld::forget_hidden(s, &welds);
    let d = s.doc_mut();
    let gone_inputs: Vec<String> = inputs.into_iter().filter(|(feature, _)| removed.deleted.contains(feature)).flat_map(|(_, names)| names).collect();
    d.forget_input_marks(&gone_inputs);
    let gone: BTreeSet<u64> = removed.components.iter().copied().collect();
    let imported = imported.into_iter().filter(|(feature, ..)| d.feature(*feature).is_some()).filter_map(|(feature, made, owners)| {
        let skipped: Vec<u64> = owners.iter().filter(|(_, c)| c.is_some_and(|c| gone.contains(&c))).map(|(k, _)| *k).collect();
        (!skipped.is_empty()).then_some((feature, made, skipped))
    });
    let imported: Vec<(u64, Vec<String>, Vec<u64>)> = imported.collect();
    let mut prune_candidates: std::collections::HashSet<String> = prev_links
        .into_iter()
        .filter(|(comp, _)| removed.components.contains(comp))
        .flat_map(|(_, mats)| mats)
        .map(|m| m.to_ascii_lowercase())
        .collect();
    for (body, feat, _) in &body_owners {
        if removed.features.contains(feat) {
            d.materials.remove(body);
            d.appearances.bodies.remove(body);
            d.identification.bodies.remove(body);
            d.appearances.faces.retain(|face| face.body != *body);
        }
    }
    for (feature, made, skipped) in imported {
        // A body an outside Import keeps building only drops its material, appearances and
        // identification colour when it is one of the skipped (deleted) parts; a surviving
        // feature's body keeps what it was assigned.
        if let Some(f) = d.feature(feature) {
            let slots = f.body_name_slots(made.len());
            for (slot, name) in slots.iter().zip(&made) {
                if skipped.contains(&(*slot as u64)) {
                    d.materials.remove(name);
                    d.appearances.bodies.remove(name);
                    d.identification.bodies.remove(name);
                    d.appearances.faces.retain(|face| face.body != *name);
                }
            }
        }
        for link in d.links.values_mut().filter(|l| l.feature == feature) {
            for &slot in &skipped {
                if let Some(snap) = link.inherited.get_mut(slot as usize) {
                    if !snap.material.is_empty() {
                        prune_candidates.insert(snap.material.to_ascii_lowercase());
                        snap.material.clear();
                    }
                    snap.material_fingerprint = None;
                }
            }
        }
        let Some(f) = d.feature_mut(feature) else { continue };
        // The bodies left keep the names they have now, though a skipped one had a name first.
        f.pin_body_names(&made, &[], None);
        if let FeatureKind::Import { skip, .. } = &mut f.kind {
            skip.extend(skipped);
            skip.sort_unstable();
            skip.dedup();
        }
    }
    super::component_link::prune_unused_linked_materials(d, &prune_candidates);
    remove_emptied_folders(d, &held);
    // What the design records for the deleted bodies goes too, their configuration columns
    // included: a new body may take their names.
    let (mut gone_bodies, left): (Vec<_>, Vec<_>) = feature_bodies
        .into_iter()
        .flat_map(|(feature, names)| names.into_iter().map(move |name| (feature, name)))
        .partition(|(feature, _)| removed.deleted.contains(feature));
    let surviving: std::collections::BTreeSet<&str> = left.iter().map(|(_, name)| name).chain(d.body_components.keys()).map(String::as_str).collect();
    gone_bodies.retain(|(_, name)| !surviving.contains(name.as_str()));
    let deleted: std::collections::BTreeSet<String> = gone_bodies.iter().map(|(_, name)| name.clone()).collect();
    d.forget_bodies(&deleted);
    let gone = removed.components;
    // Features elsewhere built on the component's sketches go with it.
    let taken = |feature: &u64| removed.deleted.contains(feature);
    let dead = made.into_iter().chain(body_owners.iter().map(|(name, feature, _)| (*feature, name.clone())));
    let dead = dead.filter(|(feature, _)| taken(feature)).map(|(_, name)| name);
    // With the names each gone feature saved for its bodies, a suppressed one's included.
    let mut dead: std::collections::BTreeSet<String> = dead.chain(deleted).collect();
    dead.extend(s.placed_names_of_deleted((&placed_doc, &placed_state), &gone_bodies));
    // The names no body holds any more are looked for in the model as it is now.
    s.refresh();
    s.forget_deleted_bodies(dead);
    if gone.contains(&s.active_component) {
        s.active_component = 0;
    }
    Ok(DeleteResult { deleted: gone, features: removed.features, failing: None, param_warnings: Vec::new() })
}

/// Removes the timeline folders a deletion emptied (#24529): each of `held` (the folders that held
/// features or joints before it) that now holds none and no folder, then each folder around one
/// removed that is left empty by it. A folder that was empty before stays, as the user made it.
fn remove_emptied_folders(d: &mut solidcraft_doc::Document, held: &std::collections::BTreeSet<ObjectId>) {
    let mut emptied: std::collections::BTreeSet<ObjectId> = held.clone();
    let mut gone: Vec<ObjectId> = Vec::new();
    loop {
        let groups = &d.timeline_groups;
        let empty: Vec<ObjectId> = groups
            .iter()
            .filter(|g| emptied.contains(&g.id) && g.features.is_empty() && g.joints.is_empty())
            .filter(|g| !groups.iter().any(|child| child.parent == Some(g.id)))
            .map(|g| g.id)
            .collect();
        if empty.is_empty() {
            break;
        }
        // The folders these sat in may be left empty in turn.
        emptied.extend(groups.iter().filter(|g| empty.contains(&g.id)).filter_map(|g| g.parent));
        d.timeline_groups.retain(|g| !empty.contains(&g.id));
        gone.extend(empty);
    }
    if !gone.is_empty() {
        d.remove_configuration_folders(&gone);
    }
}

/// The bodies each Import feature builds and the components they belong to (#17578): an inserted
/// STEP assembly's Import sits in the assembly's own component and builds every part's bodies
/// there, so deleting a part's component deletes no feature of its own, and the Import is to skip
/// the part instead. For each Import: its id, the names of the bodies it builds now (in the order
/// it builds them), and for each the file's body index with the component it belongs to, read
/// before a removal clears those.
fn imported_body_owners(s: &Session) -> Vec<(u64, Vec<String>, Vec<(u64, Option<u64>)>)> {
    let doc = &s.doc;
    doc.features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Import { .. }))
        .filter_map(|f| {
            let made: Vec<String> = s.model.result(f.id)?.state.bodies.iter().filter(|b| b.feature == f.id).map(|b| b.name.clone()).collect();
            let slots = f.body_name_slots(made.len());
            let owners: Vec<(u64, Option<u64>)> =
                slots.iter().zip(&made).map(|(k, name)| (*k as u64, doc.body_components.get(name).copied())).collect();
            Some((f.id, made, owners))
        })
        .collect()
}

/// `component.unlock`: removes the rigid joints that hold a component's contents together, so
/// that its parts move and take joints one by one. With none to remove it is an error, which
/// says so when a linked design is what keeps the parts in place.
fn unlock(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.unlock";
    let id = component(s, p, "component", cmd)?;
    if id == 0 {
        return Err(bad(cmd, "pick a component, not the design"));
    }
    let mut gone = s.contents_joints(id);
    // A linked assembly's parts stay where its design has them, joints or no joints: the ones
    // that hold them are the link's to keep, and there is nothing to unlock.
    let kept: std::collections::BTreeSet<u64> =
        s.doc.links.values().filter_map(|link| link.tree.as_ref()).flat_map(|tree| tree.occurrences.values().copied()).collect();
    if !kept.is_empty() {
        let held: std::collections::BTreeSet<u64> = s.doc.assembly.joints.iter().filter(|j| kept.contains(&j.b.occurrence)).map(|j| j.id).collect();
        gone.retain(|id| !held.contains(id));
    }
    let group = s.doc.rigid_group_of(id).map(|g| g.id);
    // Another group (the import this component came in with) holding a part inside it would
    // still hold it after this one went.
    let outer = s
        .doc
        .occurrences
        .iter()
        .filter(|o| o.parent != 0 && s.doc.component_within(o.parent, id))
        .find_map(|o| s.doc.rigid_group_holding(o.id).filter(|g| Some(g.id) != group));
    if let Some(outer) = outer {
        return Err(bad(cmd, format!("the rigid group of `{}` holds this component's contents: unlock that one", outer.name)));
    }
    if gone.is_empty() && group.is_none() {
        // A part of an import: its group holds it with the rest.
        if let Some(holder) = s.doc.occurrences.iter().filter(|o| o.component == id).find_map(|o| s.doc.rigid_group_holding(o.id)) {
            return Err(bad(cmd, format!("the rigid group of `{}` holds this component with the rest of it: unlock that one", holder.name)));
        }
        // The component is a linked assembly, a part of one, or has one inside it.
        let linked = s.doc.link_keeping_component(id).is_some()
            || s.doc
                .links
                .iter()
                .any(|(top, link)| link.tree.as_ref().is_some_and(|tree| !tree.occurrences.is_empty()) && s.doc.component_within(*top, id));
        let why = if linked {
            "its components are where a linked design has them: Break Link (component.break_link) first"
        } else {
            "nothing holds this component's contents together"
        };
        return Err(bad(cmd, why));
    }
    let doc = s.doc_mut();
    doc.assembly.rigid_groups.retain(|g| Some(g.id) != group);
    doc.assembly.joints.retain(|j| !gone.contains(&j.id));
    for group in &mut doc.timeline_groups {
        group.joints.retain(|id| !gone.contains(id));
    }
    doc.assembly.links.retain(|l| !gone.contains(&l.a) && !gone.contains(&l.b));
    doc.remove_configuration_joints(&gone);
    s.visibility.hidden_joints.retain(|h| !gone.contains(h));
    reply(UnlockResult { component: id, joints: gone, rigid_group: group, param_warnings: Vec::new() })
}

fn move_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    transfer::move_bodies(s, p)
}

/// Copies of bodies in a component (Ctrl+C, Ctrl+V on bodies): each body is copied in place in
/// its own component, then the copies move to the target keeping their place in the world, as
/// `component.move_bodies` keeps it. One step to undo.
fn copy_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.copy_bodies";
    let to = if p.get("component").is_some() { component(s, p, "component", cmd)? } else { s.active_component };
    let names = string_list(cmd, p, "bodies")?;
    if names.is_empty() || names.len() > 1000 {
        return Err(bad(cmd, "`bodies` must list 1…1000 bodies"));
    }
    let state = s.model.state();
    // Bodies by their component, and the placement they are copied as: a body is named as its
    // component's first placement shows it, and one seen in another placement (`Cube (B:2)`) is
    // that body, copied from where that placement shows it.
    let mut groups: std::collections::BTreeMap<(u64, Option<Vec<u64>>), Vec<String>> = std::collections::BTreeMap::new();
    let mut placed_bodies = None;
    for name in &names {
        let (group, source) = if let Some(body) = state.body(name) {
            ((s.doc.model_body_component(body), None), name)
        } else {
            let placed = placed_bodies.get_or_insert_with(|| s.doc.body_frames_with_source(&state));
            let (_, source, component, path, _) =
                placed.iter().find(|(shown, ..)| shown == name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
            ((*component, Some(path.clone())), source)
        };
        let copied = groups.entry(group).or_default();
        // Given twice it would be copied twice in the same place (#41338). The same body in another
        // placement is another pick.
        if copied.contains(source) {
            return Err(bad(cmd, format!("body `{name}` was listed more than once")));
        }
        copied.push(source.clone());
    }
    drop(state);
    // A body copied with the history rolled back skips the names bodies get after the marker.
    let later = super::clipboard::later_body_names(s);
    let mut scratch = s.scratch();
    let mut copies = Vec::new();
    for ((from, from_path), bodies) in groups {
        // The copy is made where its body is, so it starts out in the same place.
        scratch.active_component = from;
        scratch.active_occurrence_path = None;
        let mut params = json!({"bodies": bodies, "copy": true});
        // A body with an offset of its own (a STEP import's per-body placement) is shown through
        // that offset: the copy is placed by it too, or it lands displaced by it (#34353). A Move
        // run by a command gets no placements captured for it, so they are given here, as the
        // command boundary gives them to a Move asked for directly.
        let frames: Vec<Mat> = {
            let state = scratch.model.state();
            bodies
                .iter()
                .map(|name| state.body(name).and_then(|body| scratch.doc.model_body_offset(body)).copied().unwrap_or(solidcraft_doc::IDENTITY))
                .collect()
        };
        let mut captured = json!({ "_copy_frames": frames });
        let offset = frames.iter().any(|m| !solidcraft_doc::is_identity(m));
        // With the history rolled back the copies are named as they are made: renamed afterwards,
        // the later body of that name would be renamed too.
        if !later.is_empty() {
            let state = scratch.model.state();
            let mut names: Vec<String> = Vec::new();
            for original in &bodies {
                let name = solidcraft_doc::copy_name(original, |n| state.body(n).is_some() || later.contains(n) || names.iter().any(|x| x == n));
                names.push(name);
            }
            params["body_names"] = json!(names);
        }
        let moved = {
            let _frames = crate::frames::copy_context("solid.move", offset.then_some(&mut captured));
            scratch.execute("solid.move", &params)?
        };
        let mut made = string_list(cmd, &moved, "created_bodies")?;
        // Each copy is its body's name numbered as all copies are (`Cube (2)`, `Cube (2)(2)`): the
        // move names a copy of `Cube (2)` `Cube (2) (2)`.
        if made.len() == bodies.len() {
            for (copy, original) in made.iter_mut().zip(&bodies) {
                let state = scratch.model.state();
                let name = solidcraft_doc::copy_name(original, |n| (n != copy.as_str() && state.body(n).is_some()) || later.contains(n));
                drop(state);
                if name != *copy {
                    scratch.execute("body.rename", &json!({"body": copy, "name": name}))?;
                    *copy = name;
                }
            }
        }
        // The active placement again: a target placed more than once is placed by it.
        scratch.active_component = s.active_component;
        scratch.active_occurrence_path = s.active_occurrence_path.clone();
        if from != to && !made.is_empty() {
            let mut moved = json!({"bodies": made, "component": to});
            if let Some(path) = p.get("component_path") {
                moved["component_path"] = path.clone();
            }
            if let Some(path) = from_path {
                moved["from_path"] = json!(path);
            }
            transfer::move_bodies(&mut scratch, &moved)?;
        }
        copies.extend(made);
    }
    // The steps above are this command's one undo step.
    scratch.undo.clear();
    scratch.selection = copies.iter().map(|name| crate::Sel::Body { name: name.clone() }).collect();
    s.accept_computed(scratch)?;
    Ok(json!({"bodies": copies, "component": to}))
}

pub(crate) fn transfer_constructor_result(s: &mut Session, p: &Value) -> Result<Value> {
    transfer::move_result(s, p)
}

fn move_sketches(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.move_sketches";
    let to = component(s, p, "component", cmd)?;
    // Named or numbered: an exact name wins over an id it looks like, as in the timeline (#9748).
    let keys = name_or_id_values(cmd, p, "sketches")?;
    let mut ids = Vec::new();
    for k in keys {
        let id = crate::cmd::edit::feature_id(s, Some(k), cmd)?;
        match s.doc.feature(id) {
            Some(f) if matches!(f.kind, FeatureKind::Sketch { .. }) => ids.push(f.id),
            _ => return Err(bad(cmd, format!("no sketch `{}`", k.as_str().map_or_else(|| k.to_string(), str::to_owned)))),
        }
    }
    if ids.is_empty() {
        return Err(bad(cmd, "`sketches` must list sketches"));
    }
    for id in &ids {
        sketches_to_parts::reauthor(s, *id, to, cmd)?;
        if let Some(f) = s.doc_mut().feature_mut(*id) {
            f.component = to;
        }
    }
    reply(MoveSketchesResult { sketches: ids, component: to, param_warnings: Vec::new() })
}

/// What a pattern places the copy `id` from, nearest first: its seed, then that one's seed when
/// it is itself a copy, up to an occurrence no pattern placed. Empty for anything else.
fn pattern_chain(seeds: &BTreeMap<u64, u64>, id: u64) -> Vec<u64> {
    std::iter::successors(Some(id), |at| seeds.get(at).copied().filter(|seed| seed != at)).skip(1).take(seeds.len()).collect()
}

/// Whether a joint that is not suppressed names the occurrence `id`: the joint solve places it.
fn jointed(s: &Session, id: u64) -> bool {
    let ids = BTreeSet::from([id]);
    s.doc.assembly.joints.iter().any(|j| !j.suppressed && j.uses_any_occurrence(&ids))
}

/// A copy a component pattern places, as a refusal to move it on its own: the pattern would put it
/// straight back. A copy moved with what it is placed from (`moving`) goes where that takes it, and
/// one a joint holds is the joint solve's to place.
fn placed_by_pattern(s: &Session, id: u64, moving: &BTreeSet<u64>, cmd: &str) -> Result<()> {
    let chain = pattern_chain(&s.doc.pattern_occurrence_seeds(), id);
    let Some(&original) = chain.last() else { return Ok(()) };
    if jointed(s, id) || chain.iter().any(|from| moving.contains(from)) {
        return Ok(());
    }
    let name = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
    Err(bad(cmd, format!("{} is a copy a pattern places: move {} instead, or edit the pattern", name(id), name(original))))
}

impl Session {
    /// `paths` without the pattern copies chosen together with what their pattern places them from:
    /// the pattern takes those along, and moving one as well is refused. For a front end that
    /// moves several placements with one `occurrence.move` each.
    pub fn without_carried_copies(&self, paths: Vec<Vec<u64>>) -> Vec<Vec<u64>> {
        let seeds = self.doc.pattern_occurrence_seeds();
        let chosen: BTreeSet<u64> = paths.iter().filter_map(|path| path.last().copied()).collect();
        let carried = |id: u64| !jointed(self, id) && pattern_chain(&seeds, id).iter().any(|from| chosen.contains(from));
        paths.into_iter().filter(|path| !path.last().is_some_and(|&id| carried(id))).collect()
    }
}

/// `occurrence.copy`: one more occurrence of a component, sharing its contents, placed from the
/// occurrence given or the component's first: at that one's transform, a pending move included,
/// or with `in_place` where it is in the world.
pub(super) fn copy_occurrence(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.copy";
    let selected = if p.get("occurrence").is_some() {
        let o = occurrence(s, p, cmd)?;
        Some(o)
    } else {
        None
    };
    let comp = if let Some(id) = selected {
        s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.component).unwrap_or(0)
    } else {
        component(s, p, "component", cmd)?
    };
    let src = if let Some(id) = selected { s.doc.occurrences.iter().find(|o| o.id == id) } else { s.doc.occurrence_of(comp) }
        .cloned()
        .ok_or_else(|| bad(cmd, "that component has no occurrence"))?;
    // The placement the copy is made from: the path given when it names one, else the first.
    let source_path = if p.get("path").is_some() { Some(occurrence_path(s, p, src.id, cmd)?) } else { None };
    let parent = if p.get("parent").is_some() { component(s, p, "parent", cmd)? } else { src.parent };
    // An occurrence a link keeps is its linked design's, and so is what a kept component holds.
    if let Some(why) = super::component_link::kept_occurrence_refusal(s, src.id).or_else(|| super::component_link::kept_component_refusal(s, parent))
    {
        return Err(bad(cmd, why));
    }
    // A copy of a component holds what the component holds: not a place for it to go.
    if s.doc.inside_component(parent, comp) {
        let name = s.doc.components.iter().find(|c| c.id == comp).map_or("", |c| c.name.as_str());
        return Err(bad(cmd, format!("can't place a copy of {name} inside itself or a component within it")));
    }
    let t = move_vector(p, "translate", Vec3::ZERO, true, cmd)?;
    let m = if bool_(p, "in_place") == Some(true) {
        placing::in_place(s, &occurrence_path(s, p, src.id, cmd)?, parent, placing::parent_path(p, cmd)?.as_deref(), t, cmd)?
    } else {
        let base = s.uncaptured_moves().get(&src.id).copied().unwrap_or(src.transform);
        solidcraft_doc::mat_mul(&translation(t), &base)
    };
    if !valid_position(&m) {
        return Err(bad(cmd, "copy transform exceeds supported numeric range"));
    }
    let id = s.doc_mut().add_occurrence(comp, parent, m)?;
    // A copy of a flexible occurrence of a linked subassembly is flexible too, in the same pose.
    super::component_link::copied_occurrence(s, src.id, id)?;
    let from = source_path.unwrap_or_else(|| [s.doc.first_path(src.parent), vec![src.id]].concat());
    // A part a Combine used up a body of is placed again as a copy of its own, marked as the
    // placement it is copied from is.
    let apart = super::features::place_used_parts_apart(s, cmd, &[id], Some((&src, from.as_slice())))?;
    if let Some(a) = apart.first() {
        let (occurrence, component) = (super::features::PlacedApart::now(&apart, id), a.said.component);
        let independent = apart.into_iter().map(|a| a.said).collect();
        // The welds inside it come along to the copy of its own too.
        let to = [s.doc.first_path(parent), vec![occurrence]].concat();
        let bodies = super::weld_along::copied_bodies(s, &[(from, to)], None);
        let along = super::weld_along::carry(s, &bodies);
        return reply(CopyResult { occurrence, component, welds: along.welds, weld_notes: along.notes, independent, param_warnings: Vec::new() });
    }
    let to = [s.doc.first_path(parent), vec![id]].concat();
    // The parts and folders hidden inside the source placement are hidden in the copy (#37526).
    s.hide_copied_placements((&from, &to), true, Some);
    // What marks the source placement's bodies (hidden, locked, see-through), marks the copy's
    // (#25107). Naming every placed body is only worth it when something is marked; otherwise
    // every copy paid for the whole design.
    let marks = crate::occurrences::BodyMarks::of(&s.visibility);
    if !marks.is_empty() {
        let before = s.placed_body_names();
        s.mark_copied_bodies(&before, &marks, (&from, &to), |b| Some(b.to_string()), Some);
    }
    // The welds inside it come along (#24180 W59).
    let bodies = super::weld_along::copied_bodies(s, &[(from, to)], None);
    let along = super::weld_along::carry(s, &bodies);
    reply(CopyResult {
        occurrence: id,
        component: comp,
        welds: along.welds,
        weld_notes: along.notes,
        independent: Vec::new(),
        param_warnings: Vec::new(),
    })
}

fn paste_new(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.paste_new";
    let comp = component(s, p, "component", cmd)?;
    if comp == 0 {
        return Err(bad(cmd, "pick a component, not the design"));
    }
    let src = s.doc.components.iter().find(|c| c.id == comp).cloned().ok_or_else(|| bad(cmd, "component"))?;
    let occ = if p.get("occurrence").is_some() {
        let id = occurrence(s, p, cmd)?;
        if p.get("path").is_some() {
            occurrence_path(s, p, id, cmd)?;
        }
        let occurrence = s.doc.occurrences.iter().find(|o| o.id == id).cloned().ok_or_else(|| bad(cmd, "no occurrence"))?;
        if occurrence.component != comp {
            return Err(bad(cmd, "occurrence belongs to another component"));
        }
        Some(occurrence)
    } else {
        s.doc.occurrence_of(comp).cloned()
    };
    let t = move_vector(p, "translate", Vec3::ZERO, true, cmd)?;
    let parent = if p.get("parent").is_some() { component(s, p, "parent", cmd)? } else { occ.as_ref().map(|o| o.parent).unwrap_or(src.parent) };
    // A copy of a component holds what the component holds: not a place for it to go.
    if s.doc.inside_component(parent, comp) {
        return Err(bad(cmd, format!("can't paste a copy of {} inside itself", src.name)));
    }
    let transform = match occ.as_ref().filter(|_| bool_(p, "in_place") == Some(true)) {
        Some(o) => placing::in_place(s, &occurrence_path(s, p, o.id, cmd)?, parent, placing::parent_path(p, cmd)?.as_deref(), t, cmd)?,
        None => {
            let base = occ.as_ref().map(|o| s.uncaptured_moves().get(&o.id).copied().unwrap_or(o.transform)).unwrap_or(solidcraft_doc::IDENTITY);
            solidcraft_doc::mat_mul(&translation(t), &base)
        }
    };
    if !valid_position(&transform) {
        return Err(bad(cmd, "copy transform exceeds supported numeric range"));
    }
    // As the copy is placed: beside its original, or by the first placement of `parent`.
    let from = match &occ {
        Some(o) if p.get("path").is_some() => occurrence_path(s, p, o.id, cmd)?,
        Some(o) => [s.doc.first_path(o.parent), vec![o.id]].concat(),
        None => Vec::new(),
    };
    let beside = match from.split_last() {
        Some((_, above)) if occ.as_ref().is_some_and(|o| o.parent == parent) => above.to_vec(),
        _ => s.doc.first_path(parent),
    };
    // A part was built where it stood before any later step or uncaptured move. Where its copy
    // can't be built at its own place (its sketch projects another component), the copy starts
    // where the part did, and a step brings it to its place (#42663).
    let start = occ.as_ref().filter(|o| o.parent == parent).map(|o| o.base_transform.unwrap_or(o.transform)).filter(|start| *start != transform);
    let mut made = match (super::component_clone::paste(s, comp, occ.clone(), transform, parent, p), start) {
        (Err(refused), Some(start)) => {
            let Ok(mut made) = super::component_clone::paste(s, comp, occ, start, parent, p) else { return Err(refused) };
            let copy = made.get("occurrence").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "the copy has no occurrence"))?;
            let step = crate::occurrences::captured_delta_move(copy, &start, &transform).ok_or(refused)?;
            let step = add_move_step(s, parent, vec![(step, transform)])?;
            if let Some(features) = made.get_mut("features").and_then(Value::as_array_mut) {
                features.push(json!(step));
            }
            // The next copy of the same move checks the design against the model.
            s.refresh();
            made
        }
        (done, _) => done?,
    };
    // The welds inside it come along (#24180 W59); not into the trial of an edited feature.
    if !from.is_empty()
        && s.redefining.is_none()
        && let Some(id) = made.get("occurrence").and_then(Value::as_u64)
    {
        let copies = [(from, [beside, vec![id]].concat())];
        let bodies = super::weld_along::copied_bodies(s, &copies, None);
        let along = super::weld_along::carry(s, &bodies);
        if let Some(reply) = made.as_object_mut() {
            for (key, told) in [("welds", along.welds), ("weld_notes", along.notes)] {
                if !told.is_empty() {
                    reply.insert(key.into(), told.into());
                }
            }
        }
    }
    Ok(made)
}

/// An occurrence path as a command takes it: 1 to 64 occurrence ids.
pub(crate) fn path_ids(value: &Value) -> std::result::Result<Vec<u64>, &'static str> {
    value
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= solidcraft_doc::MAX_PLACEMENT_DEPTH)
        .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .ok_or("`path` must list 1..64 occurrence ids")
}

pub(super) fn occurrence_path(s: &Session, p: &Value, id: u64, cmd: &str) -> Result<Vec<u64>> {
    let path = if let Some(value) = p.get("path") {
        path_ids(value).map_err(|e| bad(cmd, e))?
    } else {
        let o = s.doc.occurrences.iter().find(|o| o.id == id).ok_or_else(|| bad(cmd, "no occurrence"))?;
        let mut path = s.doc.first_path(o.parent);
        // A world frame requires an explicit containing placement when any ancestor is instanced.
        for ancestor in &path {
            if let Some(a) = s.doc.occurrences.iter().find(|a| a.id == *ancestor)
                && s.doc.active_occurrences().filter(|x| x.component == a.component).take(2).count() > 1
            {
                return Err(bad(cmd, "occurrence has multiple placements; supply its `path`"));
            }
        }
        path.push(id);
        path
    };
    if path.last() != Some(&id) {
        return Err(path_disagrees(cmd, &path));
    }
    s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(path)
}

/// The refusal of a `path` that does not end at the `occurrence` given with it: it says which
/// occurrence the path ends at, the one `occurrence` must name.
pub(crate) fn path_disagrees(cmd: &str, path: &[u64]) -> EngineError {
    let last = path.last().map(|id| format!(" (here {id})")).unwrap_or_default();
    bad(cmd, format!("path and occurrence disagree: `occurrence` is the last entry of `path`{last}"))
}

fn raw_point_exprs(p: &Value, key: &str, fallback: Vec3) -> [Expr; 3] {
    let from_val = |v: Option<&Value>, f: f64| match v {
        Some(Value::String(s)) => Expr::new(s.trim()),
        _ => crate::occurrences::format_mm_expr(f),
    };
    match p.get(key) {
        Some(Value::Array(a)) if a.len() == 3 => [from_val(a.first(), fallback.x), from_val(a.get(1), fallback.y), from_val(a.get(2), fallback.z)],
        Some(Value::Object(o)) => [from_val(o.get("x"), fallback.x), from_val(o.get("y"), fallback.y), from_val(o.get("z"), fallback.z)],
        _ => [
            crate::occurrences::format_mm_expr(fallback.x),
            crate::occurrences::format_mm_expr(fallback.y),
            crate::occurrences::format_mm_expr(fallback.z),
        ],
    }
}

/// `occurrence.move`: moves one occurrence by a translation, a rotation or a matrix, or to an
/// absolute placement (`to`, `to_matrix`), in its parent's frame or the world's. Refused, with
/// what to do instead, for a grounded occurrence (unless `move_grounded`) and for one that a
/// rigid group or a linked subassembly holds in place.
fn move_occurrence(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.move";
    let id = occurrence(s, p, cmd)?;
    let o = s.doc.occurrences.iter().find(|o| o.id == id).cloned().ok_or_else(|| bad(cmd, "occurrence"))?;
    if o.grounded && bool_(p, "move_grounded") != Some(true) {
        return Err(bad(
            cmd,
            format!("{} is grounded: unground it first (occurrence.ground; a design's first part is grounded when it is made)", o.name),
        ));
    }
    if let Some(mut group) = s.held_by_rigid_group(id) {
        // The outermost component the group holds it in moves it.
        for _ in 0..64 {
            match s.doc.occurrence_of(group).and_then(|o| s.held_by_rigid_group(o.id)) {
                Some(up) => group = up,
                None => break,
            }
        }
        let name = s.doc.components.iter().find(|c| c.id == group).map(|c| c.name.clone()).unwrap_or_default();
        // Inside a linked subassembly there is nothing to unlock: the linked design places it.
        if s.doc.link_keeping_occurrence(id).is_some() {
            return Err(bad(
                cmd,
                format!(
                    "{} is inside the linked subassembly {name}, which places it: move {name}, or drive the joints of a flexible occurrence of it (joint.drive)",
                    o.name
                ),
            ));
        }
        return Err(bad(cmd, format!("{} is held in {name} by a rigid group: move {name}, or Unlock Contents (component.unlock) first", o.name)));
    }
    mirror::placed_by_mirror(s, id, cmd)?;
    placed_by_pattern(s, id, &BTreeSet::new(), cmd)?;
    if p.get("until_contact").is_some_and(|u| !u.is_null()) {
        return move_until_contact(s, p, id, cmd);
    }
    let space = match p.get("space") {
        None => "local",
        Some(Value::String(space)) => space.as_str(),
        _ => return Err(bad(cmd, "space must be local or world")),
    };
    if !matches!(space, "local" | "world") {
        return Err(bad(cmd, "space must be local or world"));
    }
    let move_space = if space == "world" { MoveSpace::World } else { MoveSpace::Local };
    let capture = bool_(p, "capture").unwrap_or(true);
    let target = absolute_target(s, p, cmd)?;
    // Expressions in `translate`, `origin` or the translation column of `matrix` that name
    // parameters: the occurrence keeps them and follows them.
    let mut expressed: Option<solidcraft_doc::ExpressedMove> = None;
    let mut pending_builder: Option<([Expr; 3], Option<[Expr; 3]>, Option<[f64; 3]>, Option<Expr>, Option<Mat>)> = None;
    let delta = if target.is_some() {
        solidcraft_doc::IDENTITY
    } else if let Some(m) = p.get("matrix") {
        if let Some(k) = ["translate", "axis", "angle", "origin"].into_iter().find(|k| p.get(*k).is_some()) {
            return Err(bad(cmd, format!("give either matrix or {k}, not both")));
        }
        let (numbers, kept) = matrix::with_exprs(
            m,
            |e| crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Length).map_err(|err| err.to_string()),
            cmd,
        )?;
        let delta = matrix::rigid(&numbers, matrix::tolerance(p, cmd)?, cmd)?;
        if kept.iter().any(Option::is_some) {
            expressed = Some(kept_move(kept, [delta[3][0], delta[3][1], delta[3][2]], Default::default(), [0.0; 3], solidcraft_doc::IDENTITY));
        }
        if !capture {
            let raw_exprs = matrix::translation_exprs(m);
            let translate =
                std::array::from_fn(|i| raw_exprs[i].as_deref().map(Expr::new).unwrap_or_else(|| crate::occurrences::format_mm_expr(delta[3][i])));
            let mut rot = delta;
            rot[3] = [0.0, 0.0, 0.0, 1.0];
            let rotation = (!solidcraft_doc::is_identity(&rot)).then_some(rot);
            pending_builder = Some((translate, None, None, None, rotation));
        }
        delta
    } else {
        let (t, kept) = expressed_point(s, p, "translate", cmd)?;
        let (origin, origin_kept) = expressed_point(s, p, "origin", cmd)?;
        let axis = move_vector(p, "axis", Vec3::Z, false, cmd)?;
        let angle = match p.get("angle") {
            Some(Value::String(e)) => {
                crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Angle).map_err(|e| bad(cmd, e.to_string()))?
            }
            None => 0.0,
            Some(value) => value.as_f64().ok_or_else(|| bad(cmd, "angle must be a number or angle expression"))?,
        };
        if !(t.is_finite() && axis.is_finite() && angle.is_finite()) {
            return Err(bad(cmd, "non-finite move"));
        }
        if angle != 0.0 && axis.normalized().is_none() {
            return Err(bad(cmd, "rotation axis must have a finite nonzero length"));
        }
        let has_origin_expr = origin_kept.iter().any(Option::is_some);
        if kept.iter().chain(&origin_kept).any(Option::is_some) {
            let mut turn = solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, axis, angle);
            turn[3] = [0.0, 0.0, 0.0, 1.0];
            // Only an origin that follows a parameter needs the turn and where it is kept.
            let (rotation, at) = if has_origin_expr { (turn, [origin.x, origin.y, origin.z]) } else { (solidcraft_doc::IDENTITY, [0.0; 3]) };
            expressed = Some(kept_move(kept, [t.x, t.y, t.z], origin_kept, at, rotation));
        }
        if !capture {
            let translate = raw_point_exprs(p, "translate", t);
            let angle_expr = match p.get("angle") {
                Some(Value::String(e)) => Some(Expr::new(e.trim())),
                Some(Value::Number(_)) if angle != 0.0 => Some(Expr::new(format!("{angle} rad"))),
                _ => None,
            };
            let rotate_axis = angle_expr.as_ref().map(|_| [axis.x, axis.y, axis.z]);
            let origin_exprs = (p.get("origin").is_some() && (angle_expr.is_some() || has_origin_expr)).then(|| raw_point_exprs(p, "origin", origin));
            pending_builder = Some((translate, origin_exprs, rotate_axis, angle_expr, None));
        }
        solidcraft_doc::rigid(t, origin, axis, angle)
    };
    if expressed.is_some() && capture && o.expressed_moves.len() >= solidcraft_doc::MAX_EXPRESSED_MOVES {
        return Err(bad(cmd, format!("{} already follows {} moves by expressions", o.name, solidcraft_doc::MAX_EXPRESSED_MOVES)));
    }
    let path = if p.get("path").is_some() || space == "world" { Some(occurrence_path(s, p, id, cmd)?) } else { None };
    if let Some(target) = target {
        let local = if space == "world" {
            let placement = s.occurrence_placement_with(path.as_deref().unwrap_or(&[]), &s.uncaptured_moves())?;
            let inverse = solidcraft_doc::mat_inverse(&placement.parent_world).ok_or_else(|| bad(cmd, "parent frame is singular"))?;
            solidcraft_doc::mat_mul(&inverse, &target)
        } else {
            target
        };
        let pending_step = if !capture {
            let cur = s.uncaptured_moves().get(&id).copied().unwrap_or(o.transform);
            crate::occurrences::captured_delta_move(id, &cur, &local)
        } else {
            None
        };
        return place_occurrence(s, p, id, local, None, pending_step, cmd);
    }
    // Takes a translation along the axes it was given in into the parent's frame.
    let mut frame = solidcraft_doc::IDENTITY;
    let delta = if space == "world" {
        let placement = s.occurrence_placement_with(path.as_deref().unwrap_or(&[]), &s.uncaptured_moves())?;
        let inverse = solidcraft_doc::mat_inverse(&placement.parent_world).ok_or_else(|| bad(cmd, "parent frame is singular"))?;
        frame = inverse;
        frame[3] = [0.0, 0.0, 0.0, 1.0];
        solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&inverse, &delta), &placement.parent_world)
    } else {
        delta
    };
    let cur = if let Some(value) = p.get("base_transform") {
        base_transform(value).map_err(|message| bad(cmd, message))?
    } else {
        s.uncaptured_moves().get(&id).copied().unwrap_or(o.transform)
    };
    let next = solidcraft_doc::mat_mul(&delta, &cur);
    let kept = expressed.map(|m| solidcraft_doc::ExpressedMove {
        frame,
        world: space == "world",
        grounded_ok: o.grounded && bool_(p, "move_grounded") == Some(true),
        ..m
    });
    let pending_step = pending_builder.map(|(translate, origin, rotate_axis, angle, rotation)| CapturedOccurrenceMove {
        occurrence: id,
        space: move_space,
        translate,
        origin,
        rotate_axis,
        angle,
        rotation,
        path,
    });
    place_occurrence(s, p, id, next, kept, pending_step, cmd)
}

/// `occurrence.move` with `until_contact` (#32341): `translate` gives the direction and the
/// longest travel; the occurrence moves along it as far as it can before one of its bodies comes
/// within `clearance` of a body of `against`, and that move is made as a plain `translate` is.
/// Pairs touching where it starts stop it only where they would pass into each other; pairs
/// overlapping where it starts do not stop it ([`super::sweep_clearance::seat`]).
fn move_until_contact(s: &mut Session, p: &Value, id: u64, cmd: &str) -> Result<Value> {
    if let Some(k) =
        ["axis", "angle", "origin", "matrix", "to", "to_matrix", "base_transform", "keep_joints"].into_iter().find(|k| p.get(*k).is_some())
    {
        return Err(bad(cmd, format!("`until_contact` moves along `translate` only, not with `{k}`")));
    }
    if bool_(p, "capture") == Some(false) {
        return Err(bad(cmd, "`until_contact` captures the move: leave out `capture: false`"));
    }
    if p.get("translate").is_none_or(Value::is_null) {
        return Err(bad(cmd, "`until_contact` needs `translate`: the direction and the longest travel"));
    }
    let (t, _) = expressed_point(s, p, "translate", cmd)?;
    let travel = t.len();
    if !travel.is_finite() || travel <= 0.0 {
        return Err(bad(cmd, "`translate` must not be zero with `until_contact`"));
    }
    let until =
        p.get("until_contact").and_then(Value::as_object).ok_or_else(|| bad(cmd, "`until_contact` must be {against?, clearance?, tolerance?}"))?;
    if let Some(k) = until.keys().find(|k| !matches!(k.as_str(), "against" | "clearance" | "tolerance")) {
        return Err(bad(cmd, format!("until_contact: unknown key `{k}` (against, clearance, tolerance)")));
    }
    let until = Value::Object(until.clone());
    let against = match until.get("against") {
        None | Some(Value::Null) => None,
        Some(_) => Some(string_list(cmd, &until, "against")?),
    };
    let mm = |k: &str, default: f64, above_zero: bool, max: f64| -> Result<f64> {
        match until.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v.as_f64().filter(|x| x.is_finite() && *x <= max && (*x > 0.0 || (!above_zero && *x == 0.0))).ok_or_else(|| {
                bad(cmd, format!("until_contact.{k} must be a number {} 0 and at most {max} (mm)", if above_zero { "above" } else { "from" }))
            }),
        }
    };
    let clearance = mm("clearance", 0.0, false, crate::schema::clearance::MAX_CLEARANCE)?;
    let tolerance = mm("tolerance", UNTIL_CONTACT_TOLERANCE, true, 1.0)?;
    // The exact placement that moves (`path` names one of a part placed more than once), and the
    // direction in world coordinates: a local move is along the parent's axes.
    let path = occurrence_path(s, p, id, cmd)?;
    let world = matches!(p.get("space").and_then(Value::as_str), Some("world"));
    let direction = if world {
        t
    } else {
        let placement = s.occurrence_placement_with(&path, &s.uncaptured_moves())?;
        solidcraft_doc::apply_vector(&placement.parent_world, t)
    };
    let direction = solidcraft_doc::unit_direction(direction).ok_or_else(|| bad(cmd, "the move's direction is zero in world coordinates"))?;
    let seat = super::sweep_clearance::seat(s, &path, direction, travel, against, clearance, tolerance, cmd)?;
    let scale = seat.travel / travel;
    let mut moved = p.clone();
    if let Some(m) = moved.as_object_mut() {
        m.remove("until_contact");
        m.insert("translate".into(), json!([t.x * scale, t.y * scale, t.z * scale]));
    }
    let mut reply = move_occurrence(s, &moved)?;
    // Joints that hold it put it back (the reply's `reverted` and warning): it did not move.
    let travelled = if reply.get("reverted").and_then(Value::as_bool) == Some(true) { 0.0 } else { seat.travel };
    let pair = |(a, b): &(String, String)| json!({"a": a, "b": b});
    if let Some(r) = reply.as_object_mut() {
        r.insert(
            "until_contact".into(),
            json!({
                "travel_mm": travelled,
                "requested_mm": travel,
                "stopped_by": seat.stopped_by.as_ref().map(pair),
                "touching_at_start": seat.touching_at_start.iter().map(pair).collect::<Vec<_>>(),
                "overlapping_at_start": seat.overlapping_at_start.iter().map(pair).collect::<Vec<_>>(),
                "unchecked": seat.unchecked.iter().map(pair).collect::<Vec<_>>(),
            }),
        );
    }
    Ok(reply)
}

/// `occurrence.move`'s target pose in `space` (#12150): `to: {position, axis?, angle?}` or
/// `to_matrix`, or `None` for a relative move. Refused together with the relative keys.
fn absolute_target(s: &Session, p: &Value, cmd: &str) -> Result<Option<Mat>> {
    let (to, to_matrix) = (p.get("to"), p.get("to_matrix"));
    if to.is_none() && to_matrix.is_none() {
        return Ok(None);
    }
    if to.is_some() && to_matrix.is_some() {
        return Err(bad(cmd, "give either to or to_matrix, not both"));
    }
    let key = if to.is_some() { "to" } else { "to_matrix" };
    if let Some(k) = ["translate", "axis", "angle", "origin", "matrix", "base_transform"].into_iter().find(|k| p.get(*k).is_some()) {
        return Err(bad(cmd, format!("give either {key} or {k}, not both")));
    }
    if let Some(m) = to_matrix {
        return matrix::rigid(m, matrix::tolerance(p, cmd)?, cmd).map(Some);
    }
    let to = to.and_then(Value::as_object).ok_or_else(|| bad(cmd, "to must be {position, axis?, angle?}"))?;
    if let Some(k) = to.keys().find(|k| !matches!(k.as_str(), "position" | "axis" | "angle")) {
        return Err(bad(cmd, format!("to: unknown key `{k}` (position, axis, angle)")));
    }
    let to = Value::Object(to.clone());
    if to.get("position").is_none() {
        return Err(bad(cmd, "to needs a position: [x, y, z]"));
    }
    let position = move_vector(&to, "position", Vec3::ZERO, true, cmd)?;
    let axis = move_vector(&to, "axis", Vec3::Z, false, cmd)?;
    let angle = match to.get("angle") {
        Some(Value::String(e)) => {
            crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Angle).map_err(|e| bad(cmd, e.to_string()))?
        }
        None => 0.0,
        Some(value) => value.as_f64().ok_or_else(|| bad(cmd, "to.angle must be a number or angle expression"))?,
    };
    if !angle.is_finite() {
        return Err(bad(cmd, "to.angle must be finite"));
    }
    if angle != 0.0 && axis.normalized().is_none() {
        return Err(bad(cmd, "to.axis must have a finite nonzero length"));
    }
    Ok(Some(solidcraft_doc::rigid(position, Vec3::ZERO, axis, angle)))
}

/// Make `next` the occurrence's placement in its parent: captured (and the joints solved) or
/// pending, as `capture` says. `expressed` is the move's expressions (#8192), kept on the
/// occurrence with a captured move.
fn place_occurrence(
    s: &mut Session,
    p: &Value,
    id: u64,
    next: Mat,
    expressed: Option<solidcraft_doc::ExpressedMove>,
    pending_step: Option<CapturedOccurrenceMove>,
    cmd: &str,
) -> Result<Value> {
    if !valid_position(&next) {
        return Err(bad(cmd, "move transform exceeds supported numeric range"));
    }
    let capture = bool_(p, "capture").unwrap_or(true);
    let mut warning = None;
    // `keep_joints` (#24112): the rigid joints holding the occurrence take the new relative pose
    // before it moves, so the solve agrees with the move instead of putting it back.
    let mut kept_joints = Vec::new();
    if bool_(p, "keep_joints") == Some(true) {
        if !capture {
            return Err(bad(cmd, "keep_joints needs a captured move (capture: true)"));
        }
        if expressed.is_some() {
            return Err(bad(cmd, "keep_joints moves by numbers: a move that follows parameter expressions would leave its joints behind"));
        }
        kept_joints = keep_joints(s, p, id, &next, cmd)?;
    }
    if capture {
        s.clear_pending_move(id);
        let kept = expressed.is_some();
        let placed = s.doc.placed_by_joints(id).copied();
        let mut prev_move = None;
        if let Some(x) = s.doc_mut().occurrences.iter_mut().find(|x| x.id == id) {
            let prev = x.transform;
            let prev_base = x.base_transform;
            x.transform = next;
            x.adjust_base_under(placed.as_ref(), &prev, &next);
            x.expressed_moves.extend(expressed);
            prev_move = Some((prev, prev_base));
        }
        if !s.doc.assembly.joints.is_empty() {
            let mut result = after_joints(s, p, id, next, cmd);
            if result.reverted {
                // The joints put it back: the move doesn't hold, so nothing follows it. The joints
                // we shifted go back first, so the base is adjusted against where the part ends up.
                if !kept_joints.is_empty() {
                    super::joints::restore_joints(s, kept_joints);
                }
                if let Some(x) = s.doc_mut().occurrences.iter_mut().find(|x| x.id == id) {
                    if let Some((prev, prev_base)) = prev_move {
                        let now = x.transform;
                        x.base_transform = prev_base;
                        x.adjust_base_under(placed.as_ref(), &prev, &now);
                    }
                    if kept {
                        x.expressed_moves.pop();
                    }
                }
                // Where the part is once the joints are back.
                if let Some(x) = s.doc.occurrences.iter().find(|x| x.id == id) {
                    result.transform = x.transform;
                }
            }
            repin_after_move(s, id);
            if !result.reverted {
                s.doc_mut().note_placed(id);
            }
            return reply(result);
        }
        repin_after_move(s, id);
        s.doc_mut().note_placed(id);
    } else {
        let (doc_transform, grounded) =
            s.doc.occurrences.iter().find(|o| o.id == id).map_or((solidcraft_doc::IDENTITY, false), |o| (o.transform, o.grounded));
        // Where a drag or a dialog shows the part at each step (`base_transform`) needs no word; a
        // move asked for once does, as nothing else tells that it will not hold. The solve keeps a
        // grounded part where it is placed, and has nothing to put back where the design has the part.
        if p.get("base_transform").is_none() && !grounded && !same_placement(&next, &doc_transform) {
            warning = held_by_joints(s, p, id, cmd);
        }
        let prior_uncaptured = s.uncaptured_moves().get(&id).copied();
        let base_opt = p.get("base_transform").map(base_transform).transpose().map_err(|message| bad(cmd, message))?;
        s.set_pending_move(id, next);
        if let Some(step) = pending_step {
            s.record_pending_move(id, doc_transform, prior_uncaptured, base_opt, next, step);
        }
        s.revision += 1;
    }
    reply(MoveResult {
        occurrence: id,
        transform: next,
        pending: !capture,
        reverted: false,
        warning,
        angle_note: radians_note(p),
        until_contact: None,
        param_warnings: Vec::new(),
    })
}

/// `occurrence.move`'s `keep_joints` (#24112): changes the rigid joints that hold occurrence `id`
/// in place, so they hold it at `next`, and gives back what they were (for a move the joints put
/// back). The move must be a translation: its world vector is the move's translation carried by
/// the parent's frame. Nothing changes when a joint toward the fixed parts is not a plain rigid
/// one; joints to parts the occurrence carries are left as they are.
fn keep_joints(s: &mut Session, p: &Value, id: u64, next: &Mat, cmd: &str) -> Result<Vec<solidcraft_doc::joints::Joint>> {
    // The joints encode where the part is in the document: the move is judged from there, whatever
    // pending move or `base_transform` it was worked out from.
    let cur = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform).ok_or_else(|| bad(cmd, "occurrence"))?;
    let turned = (0..3).any(|r| (0..3).any(|c| (next[r][c] - cur[r][c]).abs() > 1e-9));
    if turned {
        return Err(bad(cmd, "keep_joints moves by translation only: a turn would need the joints' angles changed too"));
    }
    let path = occurrence_path(s, p, id, cmd)?;
    let placement = s.occurrence_placement(&path).map_err(|e| bad(cmd, e.to_string()))?;
    let in_parent = Vec3::new(next[3][0] - cur[3][0], next[3][1] - cur[3][1], next[3][2] - cur[3][2]);
    let world = solidcraft_doc::apply_vector(&placement.parent_world, in_parent);
    super::joints::shift_joints_of(s, id, world, cmd)
}

/// A move's `base_transform`: a 4×4 matrix that is finite, affine and invertible, or what is
/// wrong with it. The parameters contract reads it the same way.
pub(crate) fn base_transform(value: &Value) -> std::result::Result<Mat, &'static str> {
    let base: Mat = serde_json::from_value(value.clone()).map_err(|_| "base_transform must be a 4x4 affine matrix")?;
    if !valid_position(&base)
        || base[0][3].abs() > 1e-12
        || base[1][3].abs() > 1e-12
        || base[2][3].abs() > 1e-12
        || (base[3][3] - 1.0).abs() > 1e-12
        || solidcraft_doc::mat_inverse(&base).is_none()
    {
        return Err("base_transform must be finite, affine and invertible");
    }
    Ok(base)
}

/// The reply to a captured move once the joints are solved (#11723): a part its joints hold to
/// something fixed is put back by that solve, so the reply gives where it is now, says
/// `reverted`, and names the joint and what to change instead.
pub(super) fn after_joints(s: &mut Session, p: &Value, id: u64, moved: Mat, cmd: &str) -> MoveResult {
    s.refresh();
    let now = s.doc.occurrences.iter().find(|o| o.id == id).map_or(moved, |o| o.transform);
    let same = now.iter().flatten().zip(moved.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-6);
    if same {
        return MoveResult {
            occurrence: id,
            transform: now,
            pending: false,
            reverted: false,
            warning: None,
            angle_note: radians_note(p),
            until_contact: None,
            param_warnings: Vec::new(),
        };
    }
    let name = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
    // The placement the caller named, else the first one: a part in a component placed more
    // than once has no path of its own, and its joints hold it alike in every placement.
    let path = if p.get("path").is_some() {
        occurrence_path(s, p, id, cmd).ok()
    } else {
        let parent = s.doc.occurrences.iter().find(|o| o.id == id).map_or(0, |o| o.parent);
        let mut path = s.doc.first_path(parent);
        path.push(id);
        Some(path)
    };
    let why = path.and_then(|path| s.drag_group(&path).err()).map(|e| format!("{e}. ")).unwrap_or_else(|| {
        // No one joint to blame (a hinge's stored value, say): name the joints on the part.
        let on: Vec<&str> = s
            .doc
            .assembly
            .joints
            .iter()
            .filter(|j| !j.suppressed && (j.a.occurrence == id || j.b.occurrence == id))
            .map(|j| j.name.as_str())
            .collect();
        if on.is_empty() { String::new() } else { format!("Joints on {name}: {}. ", on.join(", ")) }
    });
    let warning = format!(
        "{why}The joints put {name} back where they hold it. To move it, change the joint (joint.edit for its offset or angle, \
         joint.drive for a hinge or slider value), move what it is held to, or use joint.reach"
    );
    MoveResult {
        occurrence: id,
        transform: now,
        pending: false,
        reverted: true,
        warning: Some(warning),
        angle_note: radians_note(p),
        until_contact: None,
        param_warnings: Vec::new(),
    }
}

/// `occurrence.move`'s warning for a pending move of a part that joints hold to something fixed: it is
/// shown where it was moved, and the joints put it back once the position is captured.
fn held_by_joints(s: &Session, p: &Value, id: u64, cmd: &str) -> Option<String> {
    if s.doc.assembly.joints.is_empty() {
        return None;
    }
    let path = if p.get("path").is_some() {
        occurrence_path(s, p, id, cmd).ok()?
    } else {
        let parent = s.doc.occurrences.iter().find(|o| o.id == id).map_or(0, |o| o.parent);
        let mut path = s.doc.first_path(parent);
        path.push(id);
        path
    };
    let why = s.carried_group(&path).err()?;
    Some(format!(
        "{why}. The move is only shown: component.capture_position will not keep it, as the joints put the part back. To move it, change the \
         joint (joint.edit for its offset or angle, joint.drive for a hinge or slider value) or use joint.reach"
    ))
}

/// Whether two placements are the same to what the joints' solve keeps.
fn same_placement(a: &Mat, b: &Mat) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-6)
}

/// Solves the joints after Capture Position made the placements of `ids` theirs, and gives the names of
/// the occurrences the joints moved from there, with a warning when there are any.
fn put_back_by_joints(s: &mut Session, ids: &BTreeSet<u64>) -> (Vec<String>, Option<String>) {
    if s.doc.assembly.joints.is_empty() || ids.is_empty() {
        return (Vec::new(), None);
    }
    let captured: BTreeMap<u64, Mat> = s.doc.occurrences.iter().filter(|o| ids.contains(&o.id)).map(|o| (o.id, o.transform)).collect();
    s.refresh();
    let moved = |o: &&solidcraft_doc::Occurrence| captured.get(&o.id).is_some_and(|was| !same_placement(was, &o.transform));
    let reverted: Vec<String> = s.doc.occurrences.iter().filter(moved).map(|o| o.name.clone()).collect();
    let warning = (!reverted.is_empty()).then(|| {
        "The joints put the occurrences in `reverted` back where they hold them: their move was not kept. To move them, change the joint \
         (joint.edit for its offset or angle, joint.drive for a hinge or slider value) or use joint.reach"
            .to_string()
    });
    (reverted, warning)
}

/// `occurrence.move`'s note when `angle` or `to.angle` is a plain nonzero number: other commands
/// (joints, patterns, `joint.drive`) read a plain angle as degrees, this one as radians.
fn radians_note(p: &Value) -> Option<String> {
    let (key, value) = match p.get("angle") {
        Some(Value::Number(n)) => ("angle", n.as_f64()?),
        _ => ("to.angle", p.get("to")?.get("angle")?.as_f64()?),
    };
    if value == 0.0 || !value.is_finite() {
        return None;
    }
    let degrees = (value.to_degrees() * 1e4).round() / 1e4;
    Some(format!("{key} {value} was read as radians ({degrees} deg): write \"{value} deg\" for degrees"))
}

/// `occurrence.ground`: grounds or ungrounds an occurrence as `grounded` says, or the other way
/// from how it is when that is left out.
fn ground(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.ground";
    let id = occurrence(s, p, cmd)?;
    if p.get("path").is_some() {
        occurrence_path(s, p, id, cmd)?;
    }
    let want = bool_(p, "grounded");
    // Grounded, it would hold its whole subassembly to the world: ground that instead.
    if let Some(why) = super::component_link::kept_occurrence_refusal(s, id) {
        return Err(bad(cmd, why));
    }
    let o = s.doc_mut().occurrences.iter_mut().find(|o| o.id == id).ok_or_else(|| bad(cmd, "occurrence"))?;
    o.grounded = want.unwrap_or(!o.grounded);
    let g = o.grounded;
    let before = super::motion::positions(s);
    // Even a repeated grounded:false request must report existing joint issues. Use the normal
    // refresh loop so features that read a changed placement are evaluated before the reply.
    s.joints_settled = None;
    let solved = s.refresh_with_joint_report(true).unwrap_or_default();
    let moved = super::motion::moved(&before, &super::motion::positions(s)).map(|(name, _)| name.to_string()).collect();
    let transform = s.doc.occurrences.iter().find(|o| o.id == id).ok_or_else(|| bad(cmd, "occurrence"))?.transform;
    reply(GroundResult {
        occurrence: id,
        grounded: g,
        transform,
        moved,
        solved: super::joints::solve_report(&solved, &json!({"quiet": true})),
        param_warnings: Vec::new(),
    })
}

fn capture(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.capture_position";
    let explicit = p.get("moves").is_some_and(|v| !v.is_null()) || p.get("joints").is_some_and(|v| !v.is_null());
    let has_name = p.get("name").is_some_and(|v| !v.is_null());
    let params = if explicit || has_name {
        serde_json::from_value::<CapturePositionParams>(p.clone()).map_err(|e| bad(cmd, e.to_string()))?
    } else {
        CapturePositionParams::default()
    };
    if let Some(ref name) = params.name
        && name.len() > 256
    {
        return Err(bad(cmd, "feature name is too long"));
    }
    let feature_name = params.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let entry = bool_(p, "timeline").unwrap_or(true);
    if !entry && (explicit || feature_name.is_some()) {
        return Err(bad(cmd, "`moves`, `joints` and `name` are for a timeline entry, and `timeline: false` makes none"));
    }

    if explicit {
        let raw_moves = params.moves.unwrap_or_default();
        let raw_joints = params.joints.unwrap_or_default();
        if raw_moves.is_empty() && raw_joints.is_empty() {
            return Err(bad(cmd, "explicit capture requires at least one move or joint"));
        }
        if raw_moves.len() > solidcraft_doc::MAX_PLACEMENTS {
            return Err(bad(cmd, format!("too many moves (at most {})", solidcraft_doc::MAX_PLACEMENTS)));
        }
        if raw_joints.len() > 10_000 {
            return Err(bad(cmd, "too many joints (at most 10000)"));
        }
        let mut captured_moves = Vec::with_capacity(raw_moves.len());
        for m in raw_moves {
            if !s.doc.occurrences.iter().any(|o| o.id == m.occurrence) {
                return Err(bad(cmd, format!("no occurrence `{}`", m.occurrence)));
            }
            if let Some(ref path) = m.path {
                if path.0.last() != Some(&m.occurrence) {
                    return Err(path_disagrees(cmd, &path.0));
                }
                s.occurrence_placement(&path.0).map_err(|e| bad(cmd, e.to_string()))?;
            }
            if let Some(rot) = m.rotation
                && (!solidcraft_doc::is_placement(&rot) || rot[3][..3].iter().any(|v| v.abs() >= 1e-9))
            {
                return Err(bad(cmd, "invalid rotation matrix"));
            }
            let space = match m.space {
                Some(crate::schema::component::MoveSpace::World) => MoveSpace::World,
                _ => MoveSpace::Local,
            };
            let translate = m.translate.map(|[x, y, z]| [x.0, y.0, z.0]).unwrap_or_else(|| [Expr::new("0"), Expr::new("0"), Expr::new("0")]);
            let origin = m.origin.map(|[x, y, z]| [x.0, y.0, z.0]);
            let rotate_axis = m.rotate_axis.map(|v| [v.0.x, v.0.y, v.0.z]);
            let angle = m.angle.map(|a| a.0);
            captured_moves.push(CapturedOccurrenceMove {
                occurrence: m.occurrence,
                space,
                translate,
                origin,
                rotate_axis,
                angle,
                rotation: m.rotation,
                path: m.path.map(|p| p.0),
            });
        }
        let mut captured_joints = Vec::with_capacity(raw_joints.len());
        for j in raw_joints {
            let Some(doc_joint) = s.doc.assembly.joints.iter().find(|dj| dj.id == j.joint) else {
                return Err(bad(cmd, format!("no joint `{}`", j.joint)));
            };
            if doc_joint.kind == solidcraft_doc::joints::JointKind::Rigid {
                return Err(bad(cmd, format!("joint `{}` is rigid", doc_joint.name)));
            }
            if j.values.len() > 64 || j.exprs.len() > 64 {
                return Err(bad(cmd, "joint values exceed supported DOF count"));
            }
            if j.values.iter().any(|v| !v.is_finite() || v.abs() >= 1e9) {
                return Err(bad(cmd, "joint values must be finite and within range"));
            }
            if j.exprs.iter().flatten().any(|e| e.trim().is_empty() || e.len() > 4096) {
                return Err(bad(cmd, "joint expressions must be non-empty and at most 4096 characters"));
            }
            captured_joints.push(CapturedJoint { joint: j.joint, values: j.values, exprs: j.exprs });
        }
        let vals = s.doc.evaluation_values();
        let updates = s.doc.compute_capture_position_step(&vals, &captured_moves).map_err(|e| bad(cmd, e.to_string()))?;
        let resolved_joints: Vec<CapturedJoint> = captured_joints
            .iter()
            .map(|cj| solidcraft_doc::eval_captured_joint(&s.doc, &vals, cj))
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| bad(cmd, e.to_string()))?;

        let occ_ids: BTreeSet<u64> = captured_moves.iter().map(|m| m.occurrence).collect();
        for id in &occ_ids {
            s.clear_pending_move(*id);
        }
        let active_component = s.active_component;
        let was = (!resolved_joints.is_empty()).then(|| s.timeline_places());
        let placed = crate::joint_places::placed_of(&s.doc, occ_ids.iter().copied());
        let mut pending_bases = std::mem::take(&mut s.pending_joint_bases.joints);
        let mut started = BTreeSet::new();
        let feature_id = {
            let doc = s.doc_mut();
            for o in &mut doc.occurrences {
                if occ_ids.contains(&o.id) && o.base_transform.is_none() {
                    o.base_transform = Some(o.transform);
                    started.insert(o.id);
                }
            }
            for (idx, next) in updates {
                if let Some(o) = doc.occurrences.get_mut(idx) {
                    o.transform = next;
                }
            }
            for cj in &resolved_joints {
                if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == cj.joint) {
                    let dofs = j.kind.dofs().len();
                    if j.base_values.is_none() {
                        let (base_vals, base_exprs) =
                            pending_bases.remove(&j.id).unwrap_or_else(|| (j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, dofs)));
                        j.base_values = Some(base_vals);
                        j.base_exprs = base_exprs;
                    } else {
                        pending_bases.remove(&j.id);
                    }
                    let mut q = cj.values.clone();
                    q.resize(dofs, 0.0);
                    solidcraft_doc::joints::clamp(j, &mut q);
                    j.captured = Some(cj.values.clone());
                    if j.values.len() < dofs {
                        j.values.resize(dofs, 0.0);
                    }
                    for (i, val) in q.into_iter().enumerate() {
                        if let Some(slot) = j.values.get_mut(i) {
                            *slot = val;
                        }
                        j.exprs.set_value(i, cj.exprs.get(i).and_then(|e| e.clone()));
                    }
                }
            }
            let kind = FeatureKind::CapturePosition { moves: captured_moves, joints: captured_joints, placed: Vec::new() };
            let feature_id = doc.add_feature(kind, feature_name)?;
            if active_component != 0
                && let Some(f) = doc.feature_mut(feature_id)
            {
                f.component = active_component;
            }
            crate::joint_places::place_parts(doc, feature_id, &placed);
            feature_id
        };
        s.pending_joint_bases.joints = pending_bases;
        s.revision += 1;
        let (reverted, warning) = put_back_by_joints(s, &occ_ids);
        if let Some(was) = was {
            s.keep_parts_of_given_joints(feature_id, &resolved_joints.iter().map(|cj| cj.joint).collect(), &was, &started);
        }
        return reply(CapturePositionResult {
            captured: occ_ids.len(),
            joints: resolved_joints.len(),
            feature: Some(feature_id),
            pending: 0,
            reverted,
            warning,
            param_warnings: Vec::new(),
        });
    }

    // Interactive Capture Pos. `{}`:
    // The exploded view is shown, never captured: it stays shown, the design keeps its placements.
    let uncaptured = s.uncaptured_moves().into_owned();
    if !entry {
        return capture_in_place::capture(s, &uncaptured);
    }
    // As the timeline reads the steps: a move it would still read differently is kept as numbers, so
    // the part stays where it stands but no longer follows a parameter (#42919).
    let vals = s.doc.evaluation_values();
    let mut captured_moves: Vec<CapturedOccurrenceMove> =
        s.pending_move_records.iter().filter(|r| uncaptured.contains_key(&r.occurrence)).map(|r| r.step.clone()).collect();
    for step in &mut captured_moves {
        write_added_numbers_in_mm(&s.doc, &vals, step);
    }
    let close = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-6);
    let fast_ok = s.doc.compute_capture_position_step(&vals, &captured_moves).ok().is_some_and(|updates| {
        let step_ok: BTreeMap<u64, Mat> = updates.into_iter().filter_map(|(idx, mat)| s.doc.occurrences.get(idx).map(|o| (o.id, mat))).collect();
        uncaptured.iter().all(|(&id, target_mat)| step_ok.get(&id).is_some_and(|m| close(m, target_mat)))
    });
    if !fast_ok {
        let mut working = (*s.doc).clone();
        let mut failed_occs: BTreeSet<u64> = BTreeSet::new();
        for m in &captured_moves {
            if failed_occs.contains(&m.occurrence) {
                continue;
            }
            if working.apply_capture_position_step(&vals, std::slice::from_ref(m)).is_err() {
                failed_occs.insert(m.occurrence);
                if let (Some(o), Some(&target_mat)) = (working.occurrences.iter_mut().find(|o| o.id == m.occurrence), uncaptured.get(&m.occurrence)) {
                    o.transform = target_mat;
                }
            }
        }
        let replace_with_delta = |doc: &Document, moves: &mut Vec<CapturedOccurrenceMove>, id: u64, target_mat: &Mat| {
            let first_pos = moves.iter().position(|m| m.occurrence == id);
            moves.retain(|m| m.occurrence != id);
            if let Some(o) = doc.occurrences.iter().find(|o| o.id == id)
                && let Some(delta_step) = crate::occurrences::captured_delta_move(id, &o.transform, target_mat)
            {
                let pos = first_pos.map_or(moves.len(), |p| p.min(moves.len()));
                moves.insert(pos, delta_step);
            }
        };
        for (&id, &target_mat) in &uncaptured {
            let matched =
                !failed_occs.contains(&id) && working.occurrences.iter().find(|o| o.id == id).is_some_and(|o| close(&o.transform, &target_mat));
            if !matched {
                replace_with_delta(&s.doc, &mut captured_moves, id, &target_mat);
            }
        }
        if let Ok(updates) = s.doc.compute_capture_position_step(&vals, &captured_moves) {
            let final_ok: BTreeMap<u64, Mat> = updates.into_iter().filter_map(|(idx, mat)| s.doc.occurrences.get(idx).map(|o| (o.id, mat))).collect();
            for (&id, &target_mat) in &uncaptured {
                if !final_ok.get(&id).is_some_and(|m| close(m, &target_mat)) {
                    replace_with_delta(&s.doc, &mut captured_moves, id, &target_mat);
                }
            }
        } else {
            let mut verify = (*s.doc).clone();
            let mut extra_failed: BTreeSet<u64> = BTreeSet::new();
            for m in &captured_moves {
                if extra_failed.contains(&m.occurrence) {
                    continue;
                }
                if verify.apply_capture_position_step(&vals, std::slice::from_ref(m)).is_err() {
                    extra_failed.insert(m.occurrence);
                    if let (Some(o), Some(&target_mat)) =
                        (verify.occurrences.iter_mut().find(|o| o.id == m.occurrence), uncaptured.get(&m.occurrence))
                    {
                        o.transform = target_mat;
                    }
                }
            }
            for (&id, &target_mat) in &uncaptured {
                let matched =
                    !extra_failed.contains(&id) && verify.occurrences.iter().find(|o| o.id == id).is_some_and(|o| close(&o.transform, &target_mat));
                if !matched {
                    replace_with_delta(&s.doc, &mut captured_moves, id, &target_mat);
                }
            }
        }
    }

    let current_joints = solidcraft_doc::joints::joint_values(&s.doc.assembly);
    let resolved_joints = s.doc.has_capture_position_timeline().then(|| s.model.resolved_joints());
    let mut captured_joints = Vec::new();
    let mut any_joint_changed = false;
    for j in s.doc.assembly.joints.iter().filter(|j| j.kind != solidcraft_doc::joints::JointKind::Rigid) {
        let dofs = j.kind.dofs().len();
        let stands = crate::joint_places::captured_joint(&s.doc, &current_joints, j);
        let exprs = &stands.exprs;
        let prev_exprs: Vec<Option<String>> = if let Some(cj) = resolved_joints.and_then(|m| m.get(&j.id)) {
            crate::normalize_joint_exprs(&cj.exprs, dofs)
        } else if let Some((_, base_exprs)) = s.pending_joint_bases.joints.get(&j.id) {
            crate::normalize_joint_exprs(base_exprs, dofs)
        } else if j.base_values.is_none() && j.captured.is_some() {
            exprs.clone()
        } else {
            Vec::new()
        };
        if j.captured.as_ref() != Some(&stands.values) || *exprs != prev_exprs {
            any_joint_changed = true;
        }
        captured_joints.push(stands);
    }

    if uncaptured.is_empty() && !any_joint_changed {
        return reply(CapturePositionResult {
            captured: 0,
            joints: 0,
            feature: None,
            pending: 0,
            reverted: Vec::new(),
            warning: None,
            param_warnings: Vec::new(),
        });
    }

    let n = uncaptured.len();
    // Where the joints moved a part to goes on the step, and where it stood stays its start: what
    // was made before the joint could hold it is built with it there (#43507).
    let mut jointed = s.parts_moved_by_joints();
    s.start_jointed_parts(&mut jointed);
    let mut placed = crate::joint_places::placed_of(&s.doc, uncaptured.keys().copied());
    placed.extend(jointed.into_keys());
    s.clear_pending_moves_of(|id| uncaptured.contains_key(&id));
    for (&id, &m) in &uncaptured {
        if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == id) {
            o.base_transform.get_or_insert(o.transform);
            o.transform = m;
        }
    }
    if !captured_joints.is_empty() {
        let mut pending_bases = std::mem::take(&mut s.pending_joint_bases.joints);
        let doc = s.doc_mut();
        for cj in &captured_joints {
            if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == cj.joint) {
                let dofs = j.kind.dofs().len();
                if j.base_values.is_none() {
                    let (base_vals, base_exprs) =
                        pending_bases.remove(&j.id).unwrap_or_else(|| (j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, dofs)));
                    j.base_values = Some(base_vals);
                    j.base_exprs = base_exprs;
                } else {
                    pending_bases.remove(&j.id);
                }
            }
        }
        s.pending_joint_bases.joints = pending_bases;
    }
    let joints = super::joints::capture_values(s);
    let active_component = s.active_component;
    s.pending_joint_bases.parts.clear();
    let feature_id = {
        let doc = s.doc_mut();
        let id =
            doc.add_feature(FeatureKind::CapturePosition { moves: captured_moves, joints: captured_joints, placed: Vec::new() }, feature_name)?;
        if active_component != 0
            && let Some(f) = doc.feature_mut(id)
        {
            f.component = active_component;
        }
        crate::joint_places::place_parts(doc, id, &placed);
        id
    };
    s.keep_parts_that_follow(feature_id);
    s.revision += 1;
    let (reverted, warning) = put_back_by_joints(s, &uncaptured.keys().copied().collect());
    reply(CapturePositionResult { captured: n, joints, feature: Some(feature_id), pending: 0, reverted, warning, param_warnings: Vec::new() })
}

/// A move reads a bare number in a formula as a millimetre, the timeline in the design's unit
/// (`vals`: [`Document::evaluation_values`]). `Gap + 1` is written as `Gap + 1 mm`, so the step
/// means what the move did and still follows `Gap`. What can't be written that way stays as it is.
fn write_added_numbers_in_mm(doc: &Document, vals: &BTreeMap<String, solidcraft_doc::expr::Value>, step: &mut CapturedOccurrenceMove) {
    if solidcraft_doc::expr::unit_info(doc.units.trim()).is_none_or(|(_, scale)| scale == 1.0) {
        return;
    }
    let look = |n: &str| vals.get(n).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{n}`")));
    for e in step.translate.iter_mut().chain(step.origin.iter_mut().flatten()) {
        if let Some(written) = solidcraft_doc::expr::with_unit_on_added_numbers(e.as_str(), "mm", 1.0, &look) {
            *e = written.into();
        }
    }
}

/// Capture Position for the uncaptured moves of `ids` alone, at the timeline's insertion point.
/// Every other uncaptured move stays as it is. A step belongs to the component that holds the
/// occurrence, so it is copied and deleted with it, and moves in that component's frame, so what
/// it moved keeps its place there however the component is placed. It keeps the move as it was
/// typed where that frame reads it alike, else as numbers. An occurrence that has not moved gets
/// no step, unless its move follows a parameter.
pub(super) fn capture_moves_of(s: &mut Session, ids: &[u64]) -> Result<()> {
    let cmd = "component.capture_position";
    let close = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1e-9);
    // As the timeline reads the step.
    let vals = s.doc.evaluation_values();
    let mut steps: Vec<(u64, Vec<(CapturedOccurrenceMove, Mat)>)> = Vec::new();
    for &id in ids {
        let Some(next) = s.uncaptured_moves().get(&id).copied() else { continue };
        let Some((from, parent)) = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| (o.transform, o.parent)) else { continue };
        let typed = s.pending_move_records.iter().rev().find(|r| r.occurrence == id).and_then(|r| {
            let mut step = r.step.clone();
            if step.space == MoveSpace::World {
                // A world move reads alike in a frame that isn't turned, a turn also only about
                // the same origin. Judged by the frame: numbers can agree by chance (a gap of 0).
                let mut frame = s.occurrence_placement_with(step.path.as_deref()?, &s.uncaptured_moves()).ok()?.parent_world;
                if step.angle.is_none() && step.rotation.is_none() {
                    frame[3] = [0.0, 0.0, 0.0, 1.0];
                }
                if !solidcraft_doc::is_identity(&frame) {
                    return None;
                }
                step.space = MoveSpace::Local;
            }
            step.path = None;
            // A move that can't be written so is read differently below, and is kept as numbers.
            write_added_numbers_in_mm(&s.doc, &vals, &mut step);
            let to = s.doc.compute_capture_position_step(&vals, std::slice::from_ref(&step)).ok()?;
            to.iter().any(|(_, m)| close(m, &next)).then_some(step)
        });
        let step = typed
            .or_else(|| crate::occurrences::captured_delta_move(id, &from, &next))
            .ok_or_else(|| bad(cmd, "the move can't be recorded as a step"))?;
        let follows = step
            .translate
            .iter()
            .chain(step.origin.iter().flatten())
            .chain(&step.angle)
            .any(|e| !solidcraft_doc::expr::references(e.as_str()).is_empty());
        if !follows && close(&from, &next) {
            continue;
        }
        match steps.iter_mut().find(|(holder, _)| *holder == parent) {
            Some((_, moves)) => moves.push((step, next)),
            None => steps.push((parent, vec![(step, next)])),
        }
    }
    s.clear_pending_moves_of(|id| ids.contains(&id));
    for (holder, moves) in steps {
        add_move_step(s, holder, moves)?;
    }
    Ok(())
}

/// A Capture Position step of `holder` that moves occurrences it holds, each to the placement
/// given with its move. The features before the step build with them where they are now.
fn add_move_step(s: &mut Session, holder: u64, moves: Vec<(CapturedOccurrenceMove, Mat)>) -> Result<u64> {
    let doc = s.doc_mut();
    let placed = crate::joint_places::placed_of(doc, moves.iter().map(|(step, _)| step.occurrence));
    for (step, next) in &moves {
        if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == step.occurrence) {
            o.base_transform.get_or_insert(o.transform);
            o.transform = *next;
        }
    }
    let moves = moves.into_iter().map(|(step, _)| step).collect();
    let step = doc.add_feature_in(FeatureKind::CapturePosition { moves, joints: Vec::new(), placed: Vec::new() }, None, holder)?;
    crate::joint_places::place_parts(doc, step, &placed);
    s.revision += 1;
    Ok(step)
}

/// Capture Position for a move just made, without asking (#26617). `moved` lists the occurrences
/// that moved, each with its local placement before the move. Each keeps that placement as its
/// timeline start (`base_transform`) when it has none yet, the `joints` keep their values as
/// captured, and a Capture Position marker at the timeline's insertion point records the move;
/// the joints in `starts` hold from that marker on (`Joint::starts_at`), so the timeline before it
/// builds with their parts where they stood. A marker right before the insertion point takes the
/// move instead of a new one, so a run of joints makes one marker. Returns the marker, or None
/// when nothing moved and nothing starts.
pub(crate) fn capture_now(s: &mut Session, moved: &[(u64, Mat)], joints: &[u64], starts: &[u64]) -> Result<Option<u64>> {
    capture_with_jointed(s, moved, &BTreeMap::new(), joints, starts)
}

/// [`capture_now`], with the parts that the joints moved (`jointed`, each with its local placement
/// before): the marker has where the joints had them, for when they no longer hold them (#43507).
pub(crate) fn capture_with_jointed(
    s: &mut Session,
    moved: &[(u64, Mat)],
    jointed: &BTreeMap<u64, Mat>,
    joints: &[u64],
    starts: &[u64],
) -> Result<Option<u64>> {
    // One step per part moved (None where its placement can't be recorded as a move).
    let steps: Vec<Option<CapturedOccurrenceMove>> = moved
        .iter()
        .map(|(id, before)| {
            let now = s.doc.occurrences.iter().find(|o| o.id == *id)?.transform;
            crate::occurrences::captured_delta_move(*id, before, &now)
        })
        .collect();
    let values = solidcraft_doc::joints::joint_values(&s.doc.assembly);
    let captured: Vec<CapturedJoint> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| joints.contains(&j.id) && j.kind != solidcraft_doc::joints::JointKind::Rigid)
        .map(|j| crate::joint_places::captured_joint(&s.doc, &values, j))
        .collect();
    if steps.iter().all(Option::is_none) && captured.is_empty() && starts.is_empty() && jointed.is_empty() {
        return Ok(None);
    }
    let mut placed = crate::joint_places::placed_of(&s.doc, moved.iter().map(|(id, _)| *id));
    placed.extend(jointed.keys());
    s.start_jointed_parts(&mut jointed.clone());
    let going = s.captures_going.clone();
    let active_component = s.active_component;
    let vals = s.doc.evaluation_values();
    // What the joints had before they were driven, where no capture has it yet.
    let mut pending_bases = std::mem::take(&mut s.pending_joint_bases.joints);
    s.pending_joint_bases.parts.retain(|id, _| !jointed.contains_key(id));
    let doc = s.doc_mut();
    keep_starts(doc, &moved.iter().copied().collect());
    for cj in &captured {
        let pending = pending_bases.remove(&cj.joint);
        if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == cj.joint) {
            if j.base_values.is_none() {
                let (values, exprs) = pending.unwrap_or_else(|| (cj.values.clone(), cj.exprs.clone()));
                j.base_values = Some(values);
                j.base_exprs = exprs;
            }
            j.captured = Some(cj.values.clone());
        }
    }
    let at = doc.marker.map_or(doc.features.len(), |m| m.min(doc.features.len()));
    let previous = at.checked_sub(1).and_then(|i| doc.features.get_mut(i)).filter(|f| !f.suppressed && !going.contains(&f.id));
    let marker = match previous {
        Some(Feature { id, kind: FeatureKind::CapturePosition { moves: had, joints: had_joints, .. }, param_names, .. }) => {
            // Each move's input names go with it, so a move the marker takes is named below and
            // the moves it had keep theirs.
            let mut names = names_by_move(had, param_names);
            for (step, (occurrence, before)) in steps.into_iter().zip(moved) {
                if let Some(step) = step {
                    merge_move(had, &mut names, step, *occurrence, before, &vals);
                }
            }
            for cj in captured {
                match had_joints.iter_mut().find(|h| h.joint == cj.joint) {
                    Some(h) => *h = cj,
                    None => had_joints.push(cj),
                }
            }
            *param_names = had
                .iter()
                .zip(names)
                .flat_map(|(m, mut n)| {
                    n.resize(move_inputs(m), String::new());
                    n
                })
                .collect();
            let id = *id;
            doc.name_feature_inputs(id);
            id
        }
        _ => {
            let moves = steps.into_iter().flatten().collect();
            let id = doc.add_feature(FeatureKind::CapturePosition { moves, joints: captured, placed: Vec::new() }, None)?;
            if active_component != 0
                && let Some(f) = doc.feature_mut(id)
            {
                f.component = active_component;
            }
            id
        }
    };
    for j in doc.assembly.joints.iter_mut().filter(|j| starts.contains(&j.id)) {
        j.starts_at = Some(marker);
    }
    crate::joint_places::place_parts(doc, marker, &placed);
    s.pending_joint_bases.joints = pending_bases;
    s.keep_parts_that_follow(marker);
    s.revision += 1;
    Ok(Some(marker))
}

/// Each occurrence in `stood` that has no timeline start yet gets where it stood as its start.
pub(crate) fn keep_starts(doc: &mut Document, stood: &BTreeMap<u64, Mat>) {
    for o in doc.occurrences.iter_mut() {
        if let Some(before) = stood.get(&o.id) {
            o.base_transform.get_or_insert(*before);
        }
    }
}

/// Add `step`, which moves `occurrence` on from `before`, to a marker's `moves`. When the marker
/// already moves it, by plain moves in its own frame, the two become one move from where it stood
/// before the marker: a drag of many small steps records one move.
fn merge_move(
    moves: &mut Vec<CapturedOccurrenceMove>,
    names: &mut Vec<Vec<String>>,
    step: CapturedOccurrenceMove,
    occurrence: u64,
    before: &Mat,
    vals: &BTreeMap<String, solidcraft_doc::expr::Value>,
) {
    let mine: Vec<&CapturedOccurrenceMove> = moves.iter().filter(|m| m.occurrence == occurrence).collect();
    let plain = !mine.is_empty() && mine.iter().all(|m| m.space == MoveSpace::Local && m.path.is_none());
    // The marker's moves of it, as one delta (each applies on top of the one before).
    let earlier = plain
        .then(|| mine.iter().try_fold(solidcraft_doc::IDENTITY, |acc, m| m.eval_delta(vals).ok().map(|d| solidcraft_doc::mat_mul(&d, &acc))))
        .flatten();
    let joined = earlier.and_then(|d| {
        let start = solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(&d)?, before);
        let now = solidcraft_doc::mat_mul(&step.eval_delta(vals).ok()?, before);
        crate::occurrences::captured_delta_move(occurrence, &start, &now)
    });
    match joined {
        Some(one) => {
            let at = moves.iter().position(|m| m.occurrence == occurrence).unwrap_or(moves.len());
            // The joined move keeps the names of the first of the moves it replaces.
            let kept = names.get(at).cloned().unwrap_or_default();
            *names = std::mem::take(names).into_iter().zip(moves.iter()).filter(|(_, m)| m.occurrence != occurrence).map(|(n, _)| n).collect();
            moves.retain(|m| m.occurrence != occurrence);
            moves.insert(at.min(moves.len()), one);
            names.insert(at.min(names.len()), kept);
        }
        None => {
            moves.push(step);
            names.push(Vec::new());
        }
    }
}

/// How many inputs (named values) one captured move has.
fn move_inputs(m: &CapturedOccurrenceMove) -> usize {
    FeatureKind::CapturePosition { moves: vec![m.clone()], joints: Vec::new(), placed: Vec::new() }.inputs().len()
}

/// A Capture Position's input names split by the move they belong to (its joints have none),
/// each move's padded with empty names where it has none yet.
fn names_by_move(moves: &[CapturedOccurrenceMove], names: &[String]) -> Vec<Vec<String>> {
    let mut rest = names.iter();
    moves.iter().map(|m| (0..move_inputs(m)).map(|_| rest.next().cloned().unwrap_or_default()).collect()).collect()
}

fn revert(s: &mut Session, p: &Value) -> Result<Value> {
    let before = s.pending_moves.len();
    if let Some(value) = p.get("occurrences") {
        let ids = value
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 10_000)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .ok_or_else(|| bad("component.revert_position", "occurrences must list 1..10000 ids"))?;
        if ids.iter().any(|id| !s.doc.occurrences.iter().any(|o| o.id == *id)) {
            return Err(bad("component.revert_position", "no occurrence"));
        }
        for id in ids {
            s.clear_pending_move(id);
        }
    } else {
        s.clear_pending_moves();
    }
    let n = before - s.pending_moves.len();
    // Every occurrence going back takes the joints back too; a revert of some occurrences
    // leaves the joints alone.
    let joints = if p.get("occurrences").is_none() { super::joints::revert_values(s) } else { 0 };
    s.revision += 1;
    reply(RevertPositionResult { reverted: n, joints, param_warnings: Vec::new() })
}

/// The active component's frame from world coordinates (for new features' geometry).
pub fn to_active_frame(s: &Session, kind: &mut FeatureKind) {
    // Commands whose picks `frames` maps are already in their frames.
    if s.active_component == 0 || crate::frames::mapped() {
        return;
    }
    to_active_frame_geometry(s, kind);
}

/// Whether [`to_active_frame`] moves a new feature: the active component is placed somewhere
/// other than where it is modelled, and the command's picks are still in the world.
pub fn moves_into_active_frame(s: &Session) -> bool {
    s.active_component != 0 && !crate::frames::mapped() && !solidcraft_doc::is_identity(&s.active_component_frame())
}

/// The active component's frame from world coordinates, for a command whose picks `frames` maps
/// but whose other geometry is still in the world: a sweep's path on a body's edges and the
/// direction its profile follows.
pub fn to_active_frame_geometry(s: &Session, kind: &mut FeatureKind) {
    if s.active_component == 0 {
        return;
    }
    let m = s.active_component_frame();
    if solidcraft_doc::is_identity(&m) {
        return;
    }
    if let Some(inv) = solidcraft_doc::mat_inverse(&m) {
        // A new box is square to its component: only its corner goes into the frame. The turn a
        // box gets is for one that moves or is pasted into a turned component, which keeps its
        // place in the world (`transform_geometry` on that path).
        // So is a new scale: its factors are along its bodies' own axes.
        let box_turn = match kind {
            FeatureKind::Box { turn, .. } | FeatureKind::Wedge { turn, .. } | FeatureKind::Scale { turn, .. } => Some(*turn),
            _ => None,
        };
        kind.transform_geometry(&inv);
        if let (Some(kept), FeatureKind::Box { turn, .. } | FeatureKind::Wedge { turn, .. } | FeatureKind::Scale { turn, .. }) = (box_turn, kind) {
            *turn = kept;
        }
    }
}

/// Pins where each component with bodies stands, relative to the active one, on an extrude that
/// ends To Object or starts From Object (#16732). The pick was made against the model as shown,
/// so the extrude keeps measuring against that: a joint that slides the drawer must not
/// stretch a body that was built to the frame's face.
pub fn pin_picked_placements(s: &Session, kind: &mut FeatureKind) {
    let state = s.model.state();
    pin_picked_placements_in(s, kind, s.active_component, &state);
}

/// [`pin_picked_placements`] for a feature of `own`, with the bodies of `state` (the model
/// before the feature when an edit picks again). Placements are the design's as shown: the
/// uncaptured moves count, the exploded view does not.
pub fn pin_picked_placements_in(s: &Session, kind: &mut FeatureKind, own: u64, state: &solidcraft_doc::ModelState) {
    // A surface extrude keeps the placements its From Object was picked at, as a solid one does.
    let extent = match kind {
        FeatureKind::Extrude { extent, .. } => extent,
        FeatureKind::SurfaceExtrude { extent, .. } if extent.from.is_some() => extent,
        _ => return,
    };
    extent.picked_placements.clear();
    if (extent.to.is_none() && extent.from.is_none() && extent.to2.is_none()) || s.doc.occurrences.is_empty() {
        return;
    }
    let doc = s.design_document();
    let Some(inverse) = solidcraft_doc::mat_inverse(&doc.component_transform(own)) else { return };
    let mut owners = s.doc.model_body_components(state);
    owners.sort_unstable();
    owners.dedup();
    for component in owners.into_iter().filter(|c| *c != own) {
        let placement = solidcraft_doc::mat_mul(&inverse, &doc.component_transform(component));
        extent.picked_placements.push(solidcraft_doc::PickedPlacement { component, placement });
    }
}

/// A move the user makes (not a joint's) changes where a component stands for good, so each
/// To / From Object extrude that keeps placements ([`pin_picked_placements`]) with that component
/// as its own or as a pinned one picks again against the placements shown now (#16732): a face in
/// a component that was moved is followed, as it always was.
fn repin_after_move(s: &mut Session, occurrence: u64) {
    let Some(component) = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component) else { return };
    let affected: Vec<u64> = s
        .doc
        .features
        .iter()
        .filter(|f| matches!(&f.kind, FeatureKind::Extrude { extent, .. } | FeatureKind::SurfaceExtrude { extent, .. }
            if !extent.picked_placements.is_empty() && (f.component == component || extent.picked_placements.iter().any(|p| p.component == component))))
        .map(|f| f.id)
        .collect();
    for id in affected {
        let Some(feature) = s.doc.feature(id) else { continue };
        let (own, mut kind) = (feature.component, feature.kind.clone());
        let before = s.model.state_before(id);
        pin_picked_placements_in(s, &mut kind, own, &before);
        if let Some(f) = s.doc_mut().feature_mut(id) {
            f.kind = kind;
        }
    }
}

/// [`to_active_frame`] for one plane, of a feature whose other planes are already in the frame.
pub fn plane_to_active_frame(s: &Session, plane: &mut solidcraft_doc::PlaneRef) {
    if s.active_component == 0 || crate::frames::mapped() {
        return;
    }
    let m = s.active_component_frame();
    if solidcraft_doc::is_identity(&m) {
        return;
    }
    if let Some(inv) = solidcraft_doc::mat_inverse(&m) {
        solidcraft_doc::map_plane_ref(&inv, plane);
    }
}

fn cycle_color(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.cycle_color";
    let id = component(s, p, "component", cmd)?;
    let next = solidcraft_doc::component_color::next_color(s.doc.component_identification_color(id));
    let c = s.doc_mut().components.iter_mut().find(|c| c.id == id).ok_or_else(|| bad(cmd, "choose a component below the design root"))?;
    c.identification_color = Some(next);
    s.colored_components = Some(());
    reply(CycleColorResult { component: id, color: next, param_warnings: Vec::new() })
}

/// Give a component a colour of its own, or put it back to the automatic one (#16677). Unlike
/// Cycle Component Color this leaves the Component Colors switch as the user set it: the Browser
/// marks a component that has a colour of its own whether or not the 3D view tints its bodies.
fn set_color(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.set_color";
    let id = component(s, p, "component", cmd)?;
    let color = match p.get("color") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(crate::cmd::inspect::color_param(v).ok_or_else(|| bad(cmd, "color must be \"#rrggbb\" or [r, g, b] with values from 0 to 255"))?)
        }
    };
    let c = s.doc_mut().components.iter_mut().find(|c| c.id == id).ok_or_else(|| bad(cmd, "choose a component below the design root"))?;
    c.identification_color = color;
    if color.is_none() {
        s.doc_mut().identification.assemblies.remove(&id);
    }
    reply(SetColorResult { component: id, color: s.doc.component_identification_color(id), own: color.is_some(), param_warnings: Vec::new() })
}

/// Mark a component's features out of the History bar, or back in (#10393). The features still
/// rebuild; only the History bar leaves them out.
fn set_history_hidden(s: &mut Session, p: &Value, hidden: bool) -> Result<Value> {
    let cmd = if hidden { "component.hide_history" } else { "component.show_history" };
    let id = component(s, p, "component", cmd)?;
    let c = s.doc_mut().components.iter_mut().find(|c| c.id == id).ok_or_else(|| bad(cmd, "choose a component below the design root"))?;
    c.history_hidden = hidden;
    reply(HistoryVisibilityResult { component: id, history_hidden: hidden, param_warnings: Vec::new() })
}

fn hide_history(s: &mut Session, p: &Value) -> Result<Value> {
    set_history_hidden(s, p, true)
}

fn show_history(s: &mut Session, p: &Value) -> Result<Value> {
    set_history_hidden(s, p, false)
}
