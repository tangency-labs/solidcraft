//! Undo/redo, the timeline, deletion and selection.

use solidcraft_geom::prelude::*;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_doc::bom;
use solidcraft_doc::drawing::{self, Drawing};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::{Document, EdgeRef, Feature, FeatureKind, Operation};
use solidcraft_kernel::api::topology::TopoLoop;

use super::CommandSpec;
use crate::params::{bad, bool_, name_or_id_values, num, str_, string_list_or_default};
use crate::schema::edit::{
    BlendTarget, BrokenFeature, ConvertBlendParams, ConvertBlendResult, FeatureInfo, FeatureInput, INSPECT_FEATURES_ALONE, InspectFeatures,
    Inspected, ListedFeature, OmittedField, PickNames, SelectModeParams, SelectModeResult, SuppressChanged, TimelineComputeAllParams,
    TimelineComputeAllResult, TimelineDeleteParams, TimelineDeleteResult, TimelineDependentsParams, TimelineDependentsResult, TimelineEditParams,
    TimelineEditResult, TimelineGroupMade, TimelineGroupParams, TimelineGroupRenamed, TimelineInspectParams, TimelineInspectResult,
    TimelineMarkerResult, TimelineMoveManyParams, TimelineMoveToGroupParams, TimelineMoved, TimelineMovedToGroup, TimelineRedefineParams,
    TimelineRedefined, TimelineRenameGroupParams, TimelineRenameParams, TimelineRenameResult, TimelineReorderManyParams, TimelineReorderParams,
    TimelineReordered, TimelineReorderedMany, TimelineRollToParams, TimelineRollbackParams, TimelineStepParams, TimelineSuppressParams,
    TimelineSuppressResult, TimelineUngroupParams, TimelineUngrouped,
};
use crate::schema::edit::{DimensionsOnClick, DimensionsOnClickParams};
use crate::schema::parameters::WarnedFeature;
use crate::schema::select::{
    EdgeConvexity, EdgeLoopParams, EdgeLoopResult, ParallelEdgesParams, PartialPick, SameLookParams, SameSurfaceParams, SelectAllParams,
    SelectClearParams, SelectClearResult, SelectFilterParams, SelectFilterResult, SelectInvertParams, SelectItem, SelectMode, SelectSetParams,
    SelectSetResult, SharpEdgesParams, SharpEdgesResult, SurfaceType, UnclassifiedEdge, read_item,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, PickMode, Result, Sel, Session, Snapshot};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("ui.assistant", "Toggle Assistant", crate::checked!("ui.assistant", assistant))
        .any_part()
        .icon("assistant")
        .key("Ctrl+Shift+A")
        .noundo()
        .doc_only()
        .contract(&ASSISTANT_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::AssistantResult>)
        .params("Show or hide Assistant in the app. Headless calls are refused without changing the design"),
    CommandSpec::new("ui.appBarCustomize", "Customize App Bar...", crate::checked!("ui.appBarCustomize", app_bar_customize))
        .any_part()
        .icon("settings")
        .noundo()
        .doc_only()
        .contract(&APP_BAR_CUSTOMIZE_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::AppBarCustomizeResult>)
        .params("Validate access to the application bar editor; returns {available: true}. Only an interactive start toggles tray edit mode; programmatic calls never open dialogs"),
    CommandSpec::new("ui.appBarReset", "Reset App Bar", crate::checked!("ui.appBarReset", app_bar_reset))
        .any_part()
        .icon("restore")
        .noundo()
        .doc_only()
        .contract(&APP_BAR_RESET_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::AppBarResetResult>)
        .params("Reset the saved application bar layout in the connected app; returns {reset: true}. Headless sessions validate the request only; no dialog or design change"),
    CommandSpec::new("ui.palette", "Search Commands", crate::checked!("ui.palette", palette))
        .icon("zoom")
        .key("S")
        .noundo()
        .doc_only()
        .contract(&PALETTE_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::PaletteResult>)
        .params("Open command search in the app. Headless calls are refused without changing the design"),
    CommandSpec::new("ui.toggle_visibility", "Show/Hide Selection", crate::checked!("ui.toggle_visibility", toggle_visibility))
        .for_viewing()
        .icon("eye")
        .key("V")
        .noundo()
        .doc_only()
        .contract(&TOGGLE_VISIBILITY_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::ToggleVisibilityResult>)
        .params("Show or hide what is selected in the app. Headless calls are refused without changing the design; browser.visibility takes explicit items"),
    CommandSpec::new("ui.dialog_ok", "Dialog OK", crate::checked!("ui.dialog_ok", dialog_ok))
        .icon("finish")
        .noundo()
        .doc_only()
        .contract(&DIALOG_OK_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::DialogOkResult>)
        .params("Runs OK in the feature dialog open in the app, as Enter does; bind it to a key in Preferences. Only the app has a dialog: called here it is refused, and changes nothing"),
    CommandSpec::new("ui.dialog_apply", "Dialog Apply", crate::checked!("ui.dialog_apply", dialog_apply))
        .icon("finish")
        .noundo()
        .doc_only()
        .contract(&DIALOG_APPLY_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::DialogApplyResult>)
        .params("Runs Apply in the feature dialog open in the app, which stays open for the next feature; bind it to a key in Preferences. Only the app has a dialog: called here it is refused, and changes nothing"),
    CommandSpec::new("edit.undo", "Undo", crate::checked!("edit.undo", undo))
        .any_part()
        .icon("undo")
        .key("Ctrl+Z")
        .noundo()
        .doc_only()
        .contract(&UNDO_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::UndoResult>)
        .params(
            "no parameters → undone: the undo history's label of the step taken back; undone_steps?: how many commands that one step took back, \
             when it grouped more than one; failing?: [{feature, error}] (the features that fail now and did not before). Takes back the latest step of the drawing open when it has focus, otherwise of the model; with a sketch \
             of the model open and nothing done in it, closes the sketch instead (undone: Edit Sketch). Refused with nothing to undo",
        ),
    CommandSpec::new("edit.redo", "Redo", crate::checked!("edit.redo", redo))
        .any_part()
        .icon("redo")
        .key("Ctrl+Y")
        .noundo()
        .doc_only()
        .contract(&REDO_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::RedoResult>)
        .params(
            "no parameters → redone: the undo history's label of the step done again; redone_steps?: how many commands that one step did again, \
             when it grouped more than one; failing?: [{feature, error}] (the features that fail now and did not before). Does again the latest step undone in the drawing open when it has focus, otherwise in the model. Refused with nothing to redo",
        ),
    CommandSpec::new("edit.repeat", "Repeat Last Command", crate::checked!("edit.repeat", repeat))
        .icon("redo")
        .key("Shift+R")
        .noundo()
        .doc_only()
        .contract(&REPEAT_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::RepeatResult>)
        .params("Starts the last tool or dialog started in the app again, with its defaults (a toolbar click, not a replay of its values). Only the app has a tool to start: called here it is refused, and changes nothing"),
    CommandSpec::new("edit.checkpoint", "Checkpoint", crate::checked!("edit.checkpoint", checkpoint)).any_part().icon("checkpoint")
        .noundo()
        .doc_only()
        .contract(&CHECKPOINT_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::CheckpointResult>)
        .params("internal?: bool (true = temporary internal checkpoint that does not count toward or evict the 16 user slots); held?: bool (true = the one a tool goes back to itself: internal, pushed out by no other and pushing out none; forget it at the end) → {checkpoint: id, held?}: remember the design, active editors and undo history (restore with edit.restore_checkpoint; the last 16 user checkpoints are kept, the oldest dropped first)"),
    CommandSpec::new("edit.restore_checkpoint", "Restore Checkpoint", crate::checked!("edit.restore_checkpoint", restore_checkpoint)).any_part().icon("restore")
        .noundo()
        .doc_only()
        .contract(&RESTORE_CHECKPOINT_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::CheckpointResult>)
        .params("checkpoint: id; forget?: bool (true = drop it without going back); keep?: bool (true = it and the later checkpoints stay, to go back to again); expected_revision?: integer (refuse the restore if document.revision moved). Goes back to it, undo history included. Without keep, restoring uses it and every later checkpoint up: take a new one to go back again. Forgetting drops only it"),
    CommandSpec::new("timeline.compute_all", "Compute All", crate::checked!("timeline.compute_all", compute_all))
        .at("SOLID", "MODIFY")
        .icon("compute")
        .noundo()
        .contract(&COMPUTE_ALL_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineComputeAllResult>)
        .params(
            "no parameters → features: how many features the timeline holds, errors: how many of them failed. Throws away every cached result and computes \
             again the features before the history marker; features past it and suppressed ones are skipped, and count in features but never in errors",
        ),
    CommandSpec::new("timeline.play", "Play History", crate::checked!("timeline.play", play))
        .at("INSPECT", "HISTORY")
        .icon("timeline_play")
        .noundo()
        .doc_only()
        .enabled(super::not_in_sketch)
        .contract(&PLAY_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::edit::TimelinePlayResult>)
        .params("action?: toggle|play|stop (default toggle) → action: validated display request; the connected UI plays from the marker to the end with a half-second pause per rebuilt step. Headless callers only validate the request; no dialog, document edit or animation clock is created"),
    CommandSpec::new("timeline.delete", "Delete", crate::checked!("timeline.delete", delete))
        .at("SOLID", "MODIFY")
        .icon("delete")
        .key("Delete")
        .contract(&DELETE_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineDeleteResult>)
        .params("feature: id|name | features: [id|name] | groups: [timeline folder ids] (a folder goes with all its features, joints and nested folders; one undo step; a sketch takes its dependent features with it) ; to_marker?: bool (default false; with the history rolled back, check only the features before the marker) → deleted: [feature ids]; joints?: [joint ids]; groups?: [folder ids deleted]; unchecked?: [names of the features after the marker, not checked]; failing?: [{feature, error}] (later features that worked and now fail); warnings?: [{feature, warning}] (the features whose warning the delete gave, changed or ended: the warning now, null when it ended); failing_joints?: [{joint, name, why}] (joints and mates that solved and now cannot, a lost face or origin)"),
    CommandSpec::new("timeline.rename", "Rename", crate::checked!("timeline.rename", rename))
        .icon("rename")
        .contract(&RENAME_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineRenameResult>)
        .params("feature: id|name, name (references to it follow)"),
    CommandSpec::new("timeline.group", "New Folder", crate::checked!("timeline.group", group))
        .icon("folder")
        .doc_only()
        .contract(&GROUP_CONTRACT)
        .output(output_schema_for::<TimelineGroupMade>)
        .params("name?; features?: [id|name]; joints?: [id|name]; groups?: [folder ids]; parent?: folder id (left out: the innermost folder that already holds all the features and groups given, else the top level; null: the top level) (features and joints leave any other timeline folder)"),
    CommandSpec::new("timeline.ungroup", "Remove Feature Folders", crate::checked!("timeline.ungroup", ungroup))
        .icon("folder")
        .doc_only()
        .contract(&UNGROUP_CONTRACT)
        .output(output_schema_for::<TimelineUngrouped>)
        .params("group: id | groups: [ids] (features and joints remain in the timeline)"),
    CommandSpec::new("timeline.rename_group", "Rename Feature Folder", crate::checked!("timeline.rename_group", rename_group))
        .icon("rename")
        .doc_only()
        .contract(&RENAME_GROUP_CONTRACT)
        .output(output_schema_for::<TimelineGroupRenamed>)
        .params("group: id, name (renames the folder holding features and joints)"),
    CommandSpec::new("timeline.move_to_group", "Move to Folder", crate::checked!("timeline.move_to_group", move_to_group))
        .icon("folder")
        .contract(&MOVE_TO_GROUP_CONTRACT)
        .output(output_schema_for::<TimelineMovedToGroup>)
        .params("features?: [id|name], joints?: [id|name], groups?: [ids], group?: id (features that are not next to that folder move to its end, or to its start when they stand before it, when nothing breaks there, and are active or rolled back as the features there; omit or null to move to the timeline root; features from the middle of a folder then go right after that folder, refused when a feature that worked would fail, or when an active feature would end up behind the history marker)"),
    CommandSpec::new("timeline.move_many", "Move Timeline Items", crate::checked!("timeline.move_many", move_many))
        .icon("reorder")
        .contract(&MOVE_MANY_CONTRACT)
        .output(output_schema_for::<TimelineMoved>)
        .params(
        "features?: [id|name], groups?: [folder ids], group?: folder id, position: insertion slot | after: id|name | before: id|name (exactly one; a feature that does not move, found in the timeline as it is when the command runs), active?: bool (true = the moved contents end up before the history marker, false = behind it; other features keep their state); atomically changes folder membership and moves all selected contents as one block; refused when a feature that worked would fail, unless allow_errors?: bool (default false): then made, and broken: [{feature, error}] lists the features it broke → warnings?: [{feature, warning}] (the features whose warning the move gave, changed or ended: the warning now, null when it ended), failing_joints?: [{joint, name, why}] lists the joints and mates that solved before and cannot now, as joint.solve lists them in errors",
    ),
    CommandSpec::new("timeline.rollback", "Move Timeline Marker", crate::checked!("timeline.rollback", rollback))
        .icon("rollback")
        .contract(&ROLLBACK_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineMarkerResult>)
        .params("position: number of features to keep active, or \"end\" (omit = end) | feature: id|name (the marker goes right after it); give one of them, not both (a null position is not given) → marker, features; failing?: [{feature, error}] (the features that fail now and did not before; one that was after the marker counts as one that did not)"),
    CommandSpec::new("timeline.roll_to", "Roll History Marker", crate::checked!("timeline.roll_to", roll_to))
        .icon("rollback")
        .contract(&ROLL_TO_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineMarkerResult>)
        .params("position: number of features to keep active, or \"end\" (omit = end) | feature: id|name (the marker goes right after it); give one of them, not both (a null position is not given) → marker, features; failing?: [{feature, error}] (the features that fail now and did not before; one that was after the marker counts as one that did not)"),
    CommandSpec::new("timeline.step_back", "Step History Back", crate::checked!("timeline.step_back", step_back))
        .icon("rollback")
        .contract(&STEP_BACK_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineMarkerResult>)
        .params("→ marker: one step back, the marker rolling one feature back (the features after it are rebuilt); at the start of the history the marker stays"),
    CommandSpec::new("timeline.step_forward", "Step History Forward", crate::checked!("timeline.step_forward", step_forward))
        .icon("rollback")
        .contract(&STEP_FORWARD_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineMarkerResult>)
        .params("→ marker: one step forward, the marker rolling one feature forward; at the end of the history the marker stays; failing?: [{feature, error}] (the features that fail now and did not before)"),
    CommandSpec::new("timeline.roll_to_start", "Roll History to Start", crate::checked!("timeline.roll_to_start", roll_to_start))
        .icon("rollback")
        .contract(&ROLL_TO_START_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineMarkerResult>)
        .params("→ marker: the marker to the start of the history, every feature rolled back; at the start of the history the marker stays"),
    CommandSpec::new("timeline.roll_to_end", "Roll History to End", crate::checked!("timeline.roll_to_end", roll_to_end))
        .icon("rollback")
        .contract(&ROLL_TO_END_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineMarkerResult>)
        .params("→ marker: the marker to the end of the history, every feature built; at the end of the history the marker stays; failing?: [{feature, error}] (the features that fail now and did not before)"),
    CommandSpec::new("timeline.reorder", "Reorder Feature", crate::checked!("timeline.reorder", reorder))
        .icon("reorder")
        .contract(&REORDER_CONTRACT)
        .output(output_schema_for::<TimelineReordered>)
        .params("feature: id|name, position: its new index | after: id|name | before: id|name (exactly one; another feature, found in the timeline as it is when the command runs), active?: bool (true = it ends up before the history marker, false = behind it; other features keep their state); refused when a feature that worked would fail, unless allow_errors?: bool (default false): then made, and broken: [{feature, error}] lists the features it broke → feature, position: its index now, from: its index before, moved: bool, note?: why nothing moved, or that a position past the end meant the last slot, warnings?: [{feature, warning}] (the features whose warning the move gave, changed or ended: the warning now, null when it ended), failing_joints?: [{joint, name, why}] lists the joints and mates that solved before and cannot now, as joint.solve lists them in errors"),
    CommandSpec::new("timeline.reorder_many", "Reorder Features", crate::checked!("timeline.reorder_many", reorder_many))
        .icon("reorder")
        .contract(&REORDER_MANY_CONTRACT)
        .output(output_schema_for::<TimelineReorderedMany>)
        .params(
        "features: [id|name], position: insertion slot in the current history | after: id|name | before: id|name (exactly one; a feature not in `features`, found in the timeline as it is when the command runs); selected features keep their relative order; active?: bool (as timeline.reorder's); refused when a feature that worked would fail, unless allow_errors?: bool (default false): then made, and broken: [{feature, error}] lists the features it broke → warnings?: [{feature, warning}] (the features whose warning the move gave, changed or ended: the warning now, null when it ended), failing_joints?: [{joint, name, why}] lists the joints and mates that solved before and cannot now, as joint.solve lists them in errors",
    ),
    CommandSpec::new("timeline.redefine", "Edit Feature", crate::checked!("timeline.redefine", redefine_keeping_bodies))
        .icon("edit")
        .contract(&REDEFINE_CONTRACT)
        .output(output_schema_for::<TimelineRedefined>)
        .params("feature: id|name, command: the feature's command id, params: its parameters (the feature is rebuilt in place; an axis, direction, origin or translation equal to the saved one, in the component's coordinates as timeline.inspect prints it, is kept as saved, any other is read as the command reads it), world?: bool (default false: true reads every one in the world, also where it matches the saved numbers) → feature, recomputed, restored, rolled_back: bool (the feature is after the history marker, so the edit is not built yet; `note` then says so), failing?: [{feature, error}] lists later features that worked before the edit and now fail, failing_joints?: [{joint, name, why}] lists the joints and mates that solved before and cannot now, as joint.solve lists them in errors, warning? (also says which values were kept as saved, or read in the world within 1e-9 of the saved ones, where the two readings differ), notice?: {message, contact, action} (a join kept pieces that only touch as separate bodies: why, and the command that makes them one body)"),
    CommandSpec::new("timeline.dependents", "Feature Dependents", crate::checked!("timeline.dependents", dependents))
        .icon("graph")
        .noundo()
        .contract(&DEPENDENTS_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineDependentsResult>)
        .params("feature: id|name | features: [id|name] (checked as one delete); to_marker?: bool (default false; with the history rolled back, check only the features before the marker) → deleted_with_it, would_fail (features), unchecked (if any: the features after the marker, not checked), lost_canvases (if any: canvases that take their size and place from a sketch that would go)"),
    CommandSpec::new("timeline.suppress", "Suppress Feature", crate::checked!("timeline.suppress", suppress))
        .icon("suppress")
        .contract(&SUPPRESS_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineSuppressResult>)
        .params(
        "feature: id|name | features: [id|name] | groups: [timeline folder ids] (every feature and joint in those folders and their nested \
         folders; one undo step), suppressed?: bool (default toggles: features and joints are all \
         suppressed unless all of them already are, then all are unsuppressed) → feature: id (or features: [ids]; groups: [ids] and joints: [ids] when groups are given), suppressed, \
         failing?: [{feature, error}] lists features that worked before the change and now fail, failing_joints?: [{joint, name, why}] lists the joints and mates that solved before and cannot now, as joint.solve lists them in errors, warnings?: [{feature, warning}] (the features whose warning the change gave, changed or ended: the warning now, null when it ended)",
    ),
    CommandSpec::new("timeline.edit", "Edit Feature", crate::checked!("timeline.edit", edit_feature))
        .icon("edit")
        .contract(&EDIT_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineEditResult>)
        .params(
        "feature: id|name, set: {fields to change, merged into the feature's definition as timeline.inspect returns it, \
         e.g. {\"extent\": {\"distance\": \"30\"}} (extrude), {\"angle\": \"90 deg\"} (revolve); \
         a dotted key names a nested field ({\"plane.distance\": \"8 mm\"} = {\"plane\": {\"distance\": \"8 mm\"}}); \
         expressions are text, or a number in mm or degrees; a hole's `direction: null` clears its direction: it drills along the normal of the face its position lies on again, as a hole made without `direction`; a hole's `clearance: null` (or a `thread` given) drops its bolt record: a hole that followed a bolt parameter keeps the size it has now, and a recess its screw head sized is cut at its field's size, without the allowance, as taking the head off in Edit Hole does; a size given (`diameter`, `hole.cb_diameter`, `far.cb_diameter`) is the hole's own, even at the text it had; a change to `name`, `suppressed` or `component` is refused: timeline.rename, timeline.suppress and component.move_features make it} → recomputed: features rebuilt, restored: features whose earlier result for the same inputs was reused, \
         failing?: [{feature, error}] lists features that worked before the change and now fail, failing_joints?: [{joint, name, why}] lists the joints and mates that solved before and cannot now, as joint.solve lists them in errors, warnings?: [{feature, warning}] (the \
         features whose warning the edit gave, changed or ended: the warning now, null when it ended), note?: says which cuts now split a body, or split it into more pieces, and the pieces with their volumes, \
         notice?: {message, contact, action} (a join kept pieces that only touch as separate bodies: why, and the command that makes them one body)",
    ),
    CommandSpec::new("solid.convert_blend", "Convert Fillet / Chamfer", crate::checked!("solid.convert_blend", convert_blend))
        .icon("fillet")
        .contract(&CONVERT_BLEND_CONTRACT)
        .output(crate::schema::output_schema_for::<ConvertBlendResult>)
        .params(
            "feature: id|name, target?: fillet|chamfer (default: the opposite blend type) → feature, name, from, to, recomputed, restored, \
             failing?, failing_joints?: converts a Fillet to a Chamfer or a Chamfer to a Fillet in place on the timeline, keeping its position, id, name, edges, \
             body, tangent_chain and size expression(s); refuses features that do not map one-to-one",
        ),
    CommandSpec::new("timeline.inspect", "Inspect Feature", crate::checked!("timeline.inspect", inspect_feature))
        .icon("inspect")
        .noundo().read_only()
        .contract(&INSPECT_CONTRACT)
        .output(crate::schema::output_schema_for::<TimelineInspectResult>)
        .params(
        "group: folder id → group, name, parent, features, joints; or feature: id|name → type, design_units (the design's units: arithmetic without a unit, 1/4, is read in them), definition (the fields timeline.edit's set changes, with their current values; \
         a fillet's and a chamfer's always give tangent_chain), position_now?: [x,y,z] (a hole placed by expressions or at one sketch point: where they place it now; definition's position keeps the point it was made at), \
         pick_names?: {edge_names?, edge_refs?, face_names?} (the names the feature follows its picked edges and faces by, \
         as the design file stores them and timeline.export_script writes them; left out when it stores none), \
         inputs: [{label, param, expression, unit}] (named inputs parameters.change can also set), error, warning, \
         notice?: {message, contact, action} (a join kept pieces that only touch as separate bodies: why, and the command that makes them one body), \
         report? (what the last build counted, for features that keep it: Living Hinge's slots to band_width_mm), \
         created_bodies?, changed_bodies?, removed_bodies? (the bodies the feature made, changed and removed, from the model just before and \
         just after it; left out when the feature is rolled back, suppressed or fails); \
         or features: \"all\" (every feature, in timeline order) or [ids] (up to 10000; ids only, not names), without feature and group \
         → document_id, revision (both as document.revision gives them, read in the same call), features: [what feature gives for each, plus component: \
         its component's id, 0 for the root], missing: [the ids that name no feature]",
    ),
    CommandSpec::new("timeline.inspect_pick", "Inspect Pick at Checkpoint", crate::checked!("timeline.inspect_pick", super::pick_history::run))
        .icon("inspect")
        .noundo().read_only()
        .contract(&PICK_CONTRACT)
        .output(output_schema_for::<crate::schema::edit::PickEvidence>)
        .params(
            "feature: id|name, index: zero-based pick, checkpoint: user checkpoint id, path?: occurrence ids from the root, \
             outline?: include both input outlines → saved reference, source body and checkpoint point in world mm",
        ),
    CommandSpec::new("select.set", "Select", crate::checked!("select.set", select_set)).any_part().icon("select")
        .noundo()
        .contract(&SELECT_SET_CONTRACT)
        .output(output_schema_for::<SelectSetResult>)
        .params("items: [{type: body|edge|face|feature|sketch_curve|sketch_point|profile, …} or {type: joint_origin, name} or {type: cut_face|cut_edge|cut_vertex, body, plane: id of a plane of the section on show, point} or {type: drawing, drawing, object: ids of the drawing open and of a selectable object (including a placed image or a revision tag) of it}], add?: bool; face/edge: body plus point [x,y,z] in world mm or index (both also accepted); a point uses Measure's pick tolerance, an index supplies a point on the item; invalid partial picks leave the selection unchanged"),
    CommandSpec::new("select.filter", "Selection filter", crate::checked!("select.filter", select_filter)).icon("select").noundo().doc_only()
        .contract(&SELECT_FILTER_CONTRACT).output(output_schema_for::<SelectFilterResult>)
        .params("mode: body|face|component → validated UI pick granularity; headless echo only, no document edits or undo"),
    CommandSpec::new("select.boundary", "Select Boundary", crate::checked!("select.boundary", select_boundary))
        .for_viewing()
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&BOUNDARY_CONTRACT)
        .output(output_schema_for::<crate::schema::select::BoundaryResult>)
        .params("body?: world body name, faces?: face indices of it (default: the selected faces, else the last selected body), holes?: bool, add?: bool → selects the edges that bound exactly one face of the set (exact topology), outer loops only unless holes (a hole: a walk of the faces' inner loops only); a body alone gives its free edges → selected, body, edges, loops, holes_left"),
    CommandSpec::new("select.tangent_faces", "Select Tangent Faces", crate::checked!("select.tangent_faces", select_tangent_faces))
        .icon("select")
        .noundo()
        .contract(&TANGENT_FACES_CONTRACT)
        .output(output_schema_for::<crate::schema::select::TangentFacesResult>)
        .params("body?: world body name and faces?: face indices of it, together (default: the selected faces), add?: bool → selects those faces and every face that runs on from them smoothly, across edges whose two faces meet tangentially all along (exact surfaces), stopping at sharp edges → selected, body, faces, undecided_edges? (edges it stopped at because the kernel could not tell whether they are smooth: the run may go on past them)"),
    CommandSpec::new("select.region", "Select Region", crate::checked!("select.region", select_region))
        .icon("select")
        .noundo()
        .contract(&REGION_CONTRACT)
        .output(output_schema_for::<crate::schema::select::TangentFacesResult>)
        .params("body?: world body name and faces?: face indices of it, together (default: the selected faces), add?: bool → selects those faces and every face reached from them across edges where the surface turns by less than 40° all along (exact surfaces), stopping at harsher edges: the whole inside or outside of a shell with a square rim → selected, body, faces, undecided_edges? (edges it stopped at because the kernel could not tell how far the surface turns there: the region may go on past them)"),
    CommandSpec::new("select.clear", "Clear Selection", crate::checked!("select.clear", select_clear))
        .for_viewing()
        .any_part()
        .icon("select")
        .noundo()
        .contract(&SELECT_CLEAR_CONTRACT)
        .output(output_schema_for::<SelectClearResult>)
        .params("no parameters → selected: 0. Deselects everything; not an undo step"),
    CommandSpec::new("select.invert", "Invert Selection", crate::checked!("select.invert", select_invert))
        .for_viewing()
        .icon("select")
        .noundo()
        .contract(&SELECT_INVERT_CONTRACT)
        .output(output_schema_for::<SelectSetResult>)
        .params("no parameters → in place of the selected faces, edges or bodies, the other faces or edges of their bodies, or the other shown bodies; a body selected with some of its faces or edges inverts inside it; other items stay selected"),
    CommandSpec::new("select.same_look", "Select Same Look", crate::checked!("select.same_look", select_same_look))
        .for_viewing()
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&SAME_LOOK_CONTRACT)
        .output(output_schema_for::<SelectSetResult>)
        .params("body?: world body name, face?: face index; defaults to the current body/face selection → selects objects using the resolved appearance"),
    CommandSpec::new("select.same_surface", "Select Same Surface Type", crate::checked!("select.same_surface", select_same_surface))
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&SAME_SURFACE_CONTRACT)
        .output(output_schema_for::<SelectSetResult>)
        .params("body?: solid or surface body name, face?: face index, kind?: plane | cylinder | cone | sphere | torus | freeform (instead of face); defaults to the selected faces → selects every face of the body on the same kind of surface, as the kernel holds it, never the mesh; freeform is any surface that is none of the other five"),
    CommandSpec::new("select.sharp_edges", "Select Sharp Edges", crate::checked!("select.sharp_edges", select_sharp_edges))
        .for_viewing()
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&SHARP_EDGES_CONTRACT)
        .output(output_schema_for::<SharpEdgesResult>)
        .params("angle_deg?: 1…179 (default 30), body?: solid body name (default: every shown solid body), add?: bool, convexity?: convex | concave | any (default any: convex takes the outward corners only, the edges to break or round, concave the inward ones; sharp edges that cannot be classified are in neither and come back as unclassified: [{body, edge}]) → selects the edges whose faces' normals turn by more than angle_deg, measured on the exact surfaces; tangent edges never"),
    CommandSpec::new("select.edge_loop", "Select Edge Loop", crate::checked!("select.edge_loop", select_edge_loop))
        .for_viewing()
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&EDGE_LOOP_CONTRACT)
        .output(output_schema_for::<EdgeLoopResult>)
        .params("body?: world body name and edge?: edge index, together (default: the last selected edge), face?: which of the edge's faces, add?: bool → selects the closed loop of edges of that face that holds the edge (exact topology); without face: a flat face, then one with more than one loop, then the lowest index → selected, face, edges"),
    CommandSpec::new("select.all", "Select All", crate::checked!("select.all", select_all))
        .for_viewing()
        .icon("select")
        .key("Ctrl+A")
        .noundo()
        .contract(&SELECT_ALL_CONTRACT)
        .output(output_schema_for::<SelectSetResult>)
        .params(
            "sheet?: with a drawing open, no sketch open and the model not focused, the sheet by its id or its one name (default: the drawing's first sheet; refused otherwise) \
             → selected: how many items are selected now. Replaces the selection: in an open sketch, its curves (construction ones too) and its points on no curve, \
             not projected geometry or the origin; else, with a drawing open and the model not focused, the views, dimensions, balloons, notes, revision tags and tables on that sheet (not placed images); \
             else every shown body. Refused past 10,000 sketch or drawing items; not an undo step",
        ),
    CommandSpec::new("select.mode", "Selection Mode", crate::checked!("select.mode", select_mode))
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&SELECT_MODE_CONTRACT)
        .output(output_schema_for::<SelectModeResult>)
        .params(
        "mode: faces|bodies|features|parts|components|sketch → mode; what a click on the model picks: faces, edges and vertices, \
         the face's whole body, the feature that made it, the innermost placement or the top-level component holding it, or \
         sketch geometry only. A window setting: the design is untouched",
    ),
    CommandSpec::new("select.dimensions_on_click", "Show Dimensions on Click", crate::checked!("select.dimensions_on_click", dimensions_on_click))
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&DIMENSIONS_ON_CLICK_CONTRACT)
        .output(output_schema_for::<DimensionsOnClick>)
        .params(
            "on?: bool (omitted: switch) → on?; a plain click on a face also shows the dimensions that made it, to drag or type \
             (window setting, off by default)",
        ),
    CommandSpec::new("select.parallel_edges", "Select Parallel Edges", crate::checked!("select.parallel_edges", select_parallel_edges))
        .for_viewing()
        .icon("select")
        .noundo()
        .doc_only()
        .contract(&PARALLEL_EDGES_CONTRACT)
        .output(output_schema_for::<SelectSetResult>)
        .params("body?: solid body name, edge?: edge index; both default to the selected edge → selects the body's straight edges parallel to that straight edge (exact lines)"),
];

const SELECT_SET_CONTRACT: TypedContract<SelectSetParams> = TypedContract::new();
const SELECT_FILTER_CONTRACT: TypedContract<SelectFilterParams> = TypedContract::new();
const BOUNDARY_CONTRACT: TypedContract<crate::schema::select::BoundaryParams> = TypedContract::new();
const TANGENT_FACES_CONTRACT: TypedContract<crate::schema::select::TangentFacesParams> = TypedContract::new();
const REGION_CONTRACT: TypedContract<crate::schema::select::RegionParams> = TypedContract::new();
const SELECT_CLEAR_CONTRACT: TypedContract<SelectClearParams> = TypedContract::new();
const SELECT_ALL_CONTRACT: TypedContract<SelectAllParams> = TypedContract::new();
const SELECT_INVERT_CONTRACT: TypedContract<SelectInvertParams> = TypedContract::new();
const SAME_LOOK_CONTRACT: TypedContract<SameLookParams> = TypedContract::new();
const SAME_SURFACE_CONTRACT: TypedContract<SameSurfaceParams> = TypedContract::new();
const SHARP_EDGES_CONTRACT: TypedContract<SharpEdgesParams> = TypedContract::new();
const EDGE_LOOP_CONTRACT: TypedContract<EdgeLoopParams> = TypedContract::new();
const PARALLEL_EDGES_CONTRACT: TypedContract<ParallelEdgesParams> = TypedContract::new();
const COMPUTE_ALL_CONTRACT: TypedContract<TimelineComputeAllParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<TimelineDeleteParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<TimelineRenameParams> = TypedContract::new();
const ROLLBACK_CONTRACT: TypedContract<TimelineRollbackParams> = TypedContract::new();
const ROLL_TO_CONTRACT: TypedContract<TimelineRollToParams> = TypedContract::new();
const STEP_BACK_CONTRACT: TypedContract<TimelineStepParams> = TypedContract::new();
const STEP_FORWARD_CONTRACT: TypedContract<TimelineStepParams> = TypedContract::new();
const ROLL_TO_START_CONTRACT: TypedContract<TimelineStepParams> = TypedContract::new();
const ROLL_TO_END_CONTRACT: TypedContract<TimelineStepParams> = TypedContract::new();
const DEPENDENTS_CONTRACT: TypedContract<TimelineDependentsParams> = TypedContract::new();
const SUPPRESS_CONTRACT: TypedContract<TimelineSuppressParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<TimelineEditParams> = TypedContract::new();
const CONVERT_BLEND_CONTRACT: TypedContract<ConvertBlendParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<TimelineInspectParams> = TypedContract::new();
const PICK_CONTRACT: TypedContract<crate::schema::edit::InspectPickParams> = TypedContract::new();
const GROUP_CONTRACT: TypedContract<TimelineGroupParams> = TypedContract::new();
const UNGROUP_CONTRACT: TypedContract<TimelineUngroupParams> = TypedContract::new();
const RENAME_GROUP_CONTRACT: TypedContract<TimelineRenameGroupParams> = TypedContract::new();
const MOVE_TO_GROUP_CONTRACT: TypedContract<TimelineMoveToGroupParams> = TypedContract::new();
const MOVE_MANY_CONTRACT: TypedContract<TimelineMoveManyParams> = TypedContract::new();
const REORDER_CONTRACT: TypedContract<TimelineReorderParams> = TypedContract::new();
const REORDER_MANY_CONTRACT: TypedContract<TimelineReorderManyParams> = TypedContract::new();
const REDEFINE_CONTRACT: TypedContract<TimelineRedefineParams> = TypedContract::new();
const SELECT_MODE_CONTRACT: TypedContract<SelectModeParams> = TypedContract::new();
const DIMENSIONS_ON_CLICK_CONTRACT: TypedContract<DimensionsOnClickParams> = TypedContract::new();
const PLAY_CONTRACT: crate::schema::TypedContract<crate::schema::edit::TimelinePlayParams> = crate::schema::TypedContract::new();

fn play(_s: &mut Session, p: &Value) -> Result<Value> {
    let request: crate::schema::edit::TimelinePlayParams = serde_json::from_value(p.clone()).map_err(|e| bad("timeline.play", e.to_string()))?;
    serde_json::to_value(crate::schema::edit::TimelinePlayResult { action: request.action }).map_err(|e| EngineError::Other(e.to_string()))
}

const UNDO_CONTRACT: crate::schema::TypedContract<crate::schema::edit::UndoParams> = crate::schema::TypedContract::new();
const REDO_CONTRACT: crate::schema::TypedContract<crate::schema::edit::RedoParams> = crate::schema::TypedContract::new();
const CHECKPOINT_CONTRACT: crate::schema::TypedContract<crate::schema::edit::CheckpointParams> = crate::schema::TypedContract::new();
const RESTORE_CHECKPOINT_CONTRACT: crate::schema::TypedContract<crate::schema::edit::RestoreCheckpointParams> = crate::schema::TypedContract::new();

/// A reply built from its schema's type, so the two can't drift apart.
fn reply(cmd: &str, r: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))
}

/// Whether the sketch being edited is as it was when it was opened: nothing was done in it, so
/// the newest undo step is the one before it was opened, not one of its own.
fn sketch_edit_untouched(s: &Session) -> bool {
    let Some(entry) = s.sketch_entry.as_ref().filter(|entry| s.active_sketch == Some(entry.sketch) && !s.sheet_sketching()) else {
        return false;
    };
    entry.edit_redo_len == Some(s.redo.len())
        && s.undo.len() == entry.undo_len
        && match (&entry.undo_top, s.undo.last()) {
            (Some(top), Some(last)) => std::sync::Arc::ptr_eq(top, &last.doc),
            (None, None) => true,
            _ => false,
        }
}

fn undo(s: &mut Session, _p: &Value) -> Result<Value> {
    // Edit Sketch adds no undo step, so with nothing done in the sketch, Undo would go on to the
    // step before it and take the last feature back (#29572): it closes the editing instead.
    if sketch_edit_untouched(s) {
        let spec = super::find_command("sketch.cancel").ok_or_else(|| EngineError::UnknownCommand("sketch.cancel".into()))?;
        spec.run_nested(s, &json!({}))?;
        s.refresh();
        return reply(
            "edit.undo",
            crate::schema::edit::UndoResult { undone: "Edit Sketch".into(), undone_steps: None, failing: Vec::new(), param_warnings: Vec::new() },
        );
    }
    let at = latest(&s.undo, s.history_part()).ok_or_else(|| nothing(s, "undo"))?;
    let prev = s.undo.get(at).cloned().ok_or_else(|| nothing(s, "undo"))?;
    let steps = prev.steps;
    let now = go_to(s, prev, "edit.undo")?;
    s.undo.remove(at);
    let label = now.label.clone();
    s.redo.push(now);
    s.trim_step_evaluations();
    reply(
        "edit.undo",
        crate::schema::edit::UndoResult {
            undone: label,
            undone_steps: (steps > 1).then_some(steps),
            failing: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

fn redo(s: &mut Session, _p: &Value) -> Result<Value> {
    let at = latest(&s.redo, s.history_part()).ok_or_else(|| nothing(s, "redo"))?;
    let next = s.redo.get(at).cloned().ok_or_else(|| nothing(s, "redo"))?;
    let steps = next.steps;
    let now = go_to(s, next, "edit.redo")?;
    s.redo.remove(at);
    let label = now.label.clone();
    s.undo.push(now);
    s.trim_undo_history();
    s.trim_step_evaluations();
    reply(
        "edit.redo",
        crate::schema::edit::RedoResult {
            redone: label,
            redone_steps: (steps > 1).then_some(steps),
            failing: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

const ASSISTANT_CONTRACT: crate::schema::TypedContract<crate::schema::edit::AssistantParams> = crate::schema::TypedContract::new();

fn assistant(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other("ui.assistant shows or hides Assistant in the app; no assistant panel exists in a headless session".into()))
}

const APP_BAR_RESET_CONTRACT: crate::schema::TypedContract<crate::schema::edit::AppBarResetParams> = crate::schema::TypedContract::new();

const APP_BAR_CUSTOMIZE_CONTRACT: crate::schema::TypedContract<crate::schema::edit::AppBarCustomizeParams> = crate::schema::TypedContract::new();

fn app_bar_customize(_s: &mut Session, _p: &Value) -> Result<Value> {
    reply("ui.appBarCustomize", crate::schema::edit::AppBarCustomizeResult { available: true })
}

fn app_bar_reset(_s: &mut Session, _p: &Value) -> Result<Value> {
    reply("ui.appBarReset", crate::schema::edit::AppBarResetResult { reset: true })
}

const PALETTE_CONTRACT: crate::schema::TypedContract<crate::schema::edit::PaletteParams> = crate::schema::TypedContract::new();

/// Command search (#12190) is the app's: it opens in `SolveApp::start`, and its key can be moved
/// in Preferences › Shortcuts like any other command's.
fn palette(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other("ui.palette opens command search in the app; there is no search box in a headless session".into()))
}

const TOGGLE_VISIBILITY_CONTRACT: crate::schema::TypedContract<crate::schema::edit::ToggleVisibilityParams> = crate::schema::TypedContract::new();

/// Show/Hide of the selection (#13241) is the app's, which knows what is picked in the Browser:
/// it runs in `SolveApp::start`, and its key can be moved in Preferences › Shortcuts.
fn toggle_visibility(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other("ui.toggle_visibility acts on the app's selection; use browser.visibility in a headless session".into()))
}

const DIALOG_APPLY_CONTRACT: crate::schema::TypedContract<crate::schema::edit::DialogApplyParams> = crate::schema::TypedContract::new();

/// Dialog Apply (#24180) runs Apply in the app's open dialog, as [`dialog_ok`] runs OK: the app does so in
/// `SolveApp::start` and it never reaches this.
fn dialog_apply(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other(
        "ui.dialog_apply runs Apply in the dialog open in the app; a headless session has no dialog: run the dialog's command itself".into(),
    ))
}

const DIALOG_OK_CONTRACT: crate::schema::TypedContract<crate::schema::edit::DialogOkParams> = crate::schema::TypedContract::new();

/// Dialog OK (#17416) confirms the app's open dialog, which only the app has: it does so in
/// `SolveApp::start` and never reaches this.
fn dialog_ok(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other(
        "ui.dialog_ok runs OK in the dialog open in the app; a headless session has no dialog: run the dialog's command itself".into(),
    ))
}

const REPEAT_CONTRACT: crate::schema::TypedContract<crate::schema::edit::RepeatParams> = crate::schema::TypedContract::new();

/// Repeat Last Command (#7077) starts a tool, which only the app has: it starts the last one in
/// `SolveApp::start` and never reaches this. A script runs the command it wants itself.
fn repeat(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other(
        "edit.repeat starts the last tool or dialog again in the app (its key, the canvas menu or command search); there is no tool to start here: run that command itself".into(),
    ))
}

/// Takes the latest of `steps` on `part` ([`Session::history_part`]: the open drawing, else the
/// model): undo and redo go through one part's steps, and leave the others' where they are.
fn latest(steps: &[Snapshot], part: Option<u64>) -> Option<usize> {
    steps.iter().rposition(|step| step.part == part)
}

fn nothing(s: &Session, what: &str) -> EngineError {
    match s.history_part() {
        Some(_) => EngineError::Other(format!("nothing to {what} in this drawing (close it to {what} in the model)")),
        None => EngineError::Other(format!("nothing to {what}")),
    }
}

/// Put the session at `snap`; returns where it was, under the same label. A drawing's step puts
/// back only that drawing. The model's step puts back the design as it was, but keeps each
/// drawing the design had as it is now: each part's steps are undone in that part only. Neither
/// opens or closes a drawing: a drawing's steps are taken while it is open, and the model's with a
/// drawing open or not.
fn go_to(s: &mut Session, mut snap: Snapshot, cmd: &str) -> Result<Snapshot> {
    // An open Edit Face is no part of the step, so its moves would name a parameter that is gone.
    if snap.part.is_none()
        && let Some(form) = &s.forms_prototype
        && let Some(name) = form.driven_name_lost(&s.doc, &snap.doc)
    {
        return Err(bad(cmd, format!("the open Edit Face uses the parameter `{name}`, which this step adds or renames: finish or cancel it first")));
    }
    if snap.part.is_none()
        && let Some(form) = &s.forms_prototype
        && let Some(by) = form.driven_unit_lost(&s.doc, &snap.doc)
    {
        return Err(bad(
            cmd,
            format!("the open Edit Face moves points by `{by}`, and this step changes the unit it is read in: finish or cancel it first"),
        ));
    }
    // The model's evaluation as it is now goes with the step back: redoing what this undoes (or
    // undoing it again) takes the results it has.
    let was = Snapshot {
        plugin_owner: snap.plugin_owner.clone(),
        id: snap.id,
        part: snap.part,
        numbers: snap.numbers.clone(),
        steps: snap.steps,
        active_switch: snap.active_switch.clone(),
        section: snap.section.as_ref().map(|_| s.section_state()),
        evaluated: if snap.part.is_none() && s.keep_step_evaluations() && solidcraft_doc::step_evaluation_bytes() > 0 {
            s.model.kept_evaluation()
        } else {
            None
        },
        ..Snapshot::of(s, &snap.label)
    };
    // And the step's own, offered to the evaluation that takes the session there (`execute`
    // takes the offer back once it has run).
    let offered = if snap.part.is_none() { snap.evaluated.take() } else { None };
    let is_model_step = snap.part.is_none();
    let old_s_doc = s.doc.clone();
    let explicit_renames = match snap.part {
        Some(_) => snap.doc.body_renames_to(&s.doc),
        None => s.doc.body_renames_to(&snap.doc),
    };
    // The names of the parameters too, for the sketches on the drawings' sheets (#39397).
    let param_renames = match snap.part {
        Some(_) => snap.doc.param_renames_to(&s.doc),
        None => s.doc.param_renames_to(&snap.doc),
    };
    let explicit_refs: Vec<(&str, &str)> = explicit_renames.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut snap = match snap.part {
        Some(id) => Snapshot {
            doc: drawing_from(&s.doc, &snap.doc, id, &explicit_refs, &param_renames, &snap.numbers),
            active_sheet_sketch: snap.active_sheet_sketch.clone(),
            section: snap.section.clone(),
            ..was.clone()
        },
        // A sheet sketch being edited stays as it is: the model's steps never end or start one.
        None => Snapshot {
            doc: drawings_from(snap.doc, &s.doc, &explicit_refs, &param_renames),
            active_sheet_sketch: s.active_sheet_sketch.clone(),
            ..snap
        },
    };
    if let Some(entry) = &mut snap.active_sheet_sketch {
        entry_params_renamed(entry, &|name| param_renames.get(name).map(String::as_str))?;
    }
    snap.sketching_view = s.historical_sketch_owner(snap.active_sketch, snap.sketching_view);
    if s.checked_sheet_sketch_owner(&s.view_context, snap.active_sheet_sketch.as_deref(), &snap.doc).is_err() {
        snap.active_sheet_sketch = None;
    }
    // History restores geometry in its own part, never a second editor beside the current one.
    if snap.active_sketch.is_some() && snap.active_sheet_sketch.is_some() {
        if snap.part.is_some() {
            snap.active_sheet_sketch = None;
        } else {
            snap.sketching_view = None;
        }
    }
    if snap.active_sketch.is_some() && snap.sketching_view.is_none() {
        snap.active_sketch = None;
        if let Some(marker) = snap.sketch_restore_marker {
            let doc = Arc::make_mut(&mut snap.doc);
            doc.marker = marker.filter(|position| *position < doc.features.len());
        }
    }
    snap.doc = Session::refreshed_sheet_fill_history_document(&s.doc, &snap.doc, snap.part, cmd)?;
    let same = Arc::ptr_eq(&s.doc, &snap.doc);
    let entering_sketch = s.active_sketch != snap.active_sketch;
    let moved = s.active_sketch != snap.active_sketch
        || s.pending_moves != snap.pending_moves
        || s.pending_move_records != snap.pending_move_records
        || s.pending_joint_bases != snap.pending_joint_bases;
    // Undoing a hide (or a show) leaves the document alone: the model needs no evaluating, and
    // a section step needs nothing evaluated or drawn again.
    let display_only = same && !moved && s.visibility != snap.visibility;
    if let Some(section) = snap.section.take() {
        s.set_section_state(section);
    }
    s.doc = snap.doc;
    // A step that switched components (making one activates it) takes the session back to the
    // component it was made in, and Redo on to the new one, unless it has moved on since.
    if let Some(switch) = snap.active_switch.as_ref().filter(|_| snap.part.is_none()) {
        let (now, then) = if cmd == "edit.undo" { (&switch.to, &switch.from) } else { (&switch.from, &switch.to) };
        if (s.active_component, &s.active_occurrence_path) == (now.0, &now.1) && (then.0 == 0 || s.doc.components.iter().any(|c| c.id == then.0)) {
            (s.active_component, s.active_occurrence_path) = then.clone();
        }
    }
    if is_model_step {
        let before_model = s.model.state();
        s.remap_inspection_bodies(&old_s_doc, &before_model, &explicit_renames);
    }
    s.active_sketch = snap.active_sketch;
    s.sketching_view = snap.sketching_view;
    // Keep the current edit's boundary while Undo stays in that sketch. An
    // older entry must not make Cancel cross a later edit's starting point.
    match s.active_sketch {
        Some(sketch) if entering_sketch || s.sketch_entry.as_ref().is_none_or(|entry| entry.sketch != sketch) => {
            s.sketch_entry = snap.sketch_entry.filter(|entry| entry.sketch == sketch);
        }
        None => s.sketch_entry = None,
        Some(_) => {}
    }
    s.active_sheet_sketch = snap.active_sheet_sketch;
    s.prune_sheet_sketch_edit();
    s.pending_moves = snap.pending_moves;
    s.exploded = snap.exploded;
    // A view deleted since has no id to name: the placements decide, as they did before this was kept.
    s.exploded_view = snap.exploded_view.filter(|id| s.doc.assembly.exploded.iter().any(|v| v.id == *id));
    s.pending_move_records = snap.pending_move_records;
    s.pending_joint_bases = snap.pending_joint_bases;
    s.last_capture_state = snap.last_capture_state;
    // The Browser's display order is not an undo step. An unrelated undo or
    // redo must not roll it back to the choice in an older snapshot either.
    let mut orders = std::mem::take(&mut s.visibility.placement_orders);
    if !same {
        orders.restore_returning(&snap.visibility.placement_orders, |path| old_s_doc.stored_path_placement(path).is_some());
    }
    s.visibility = snap.visibility;
    s.visibility.placement_orders = orders;
    s.bodies_hidden_together = snap.bodies_hidden_together;
    s.history_traversals = s.history_traversals.wrapping_add(1);
    s.clear_selection();
    if let Some(kept) = &offered {
        s.model.offer(kept);
    }
    // A new document is evaluated by `execute`, and a drawing's change evaluates nothing.
    if display_only {
        s.refresh_display();
    } else if same && moved {
        s.refresh();
    }
    Ok(was)
}

/// The sheet sketch being edited, with the parameters its sketch to cancel back to uses renamed by
/// `lookup`, as the ones in the drawing are. How many expressions changed.
pub(super) fn entry_params_renamed<'a>(entry: &mut Arc<crate::SheetSketchEdit>, lookup: &dyn Fn(&str) -> Option<&'a str>) -> Result<usize> {
    let Some(original) = &entry.original else { return Ok(0) };
    let Some((renamed, n)) = original.with_params_renamed("", "", &|e| solidcraft_doc::expr::rename_references(e, lookup))? else { return Ok(0) };
    Arc::make_mut(entry).original = Some(Arc::new(renamed));
    Ok(n)
}

/// `drawing`, saved with `from`, with its references to bodies renamed or built by another feature
/// (Break Link) on the way to `to` as `to` names them. `None` when none changes. Break Link noted a
/// body by the name it had when it ran, so its log is followed before the renames and again after
/// them: a body renamed before Break Link, or after it, keeps its references.
fn bodies_as_in(from: &Document, drawing: &Drawing, to: &Document, explicit: &[(&str, &str)]) -> Option<Drawing> {
    let early = from.drawing_as_remade_in(drawing, to);
    let named = from.drawing_as_named_in_with(early.as_ref().unwrap_or(drawing), to, explicit).or(early);
    from.drawing_as_remade_in(named.as_ref().unwrap_or(drawing), to).or(named)
}

/// `doc` with its drawing `id`, and the item numbers of the bill of materials views `numbers`, as
/// `step` has them: those views are the ones the drawing's step renumbered.
fn drawing_from(
    doc: &Arc<Document>,
    step: &Document,
    id: u64,
    explicit: &[(&str, &str)],
    params: &std::collections::BTreeMap<String, String>,
    numbers: &[(u64, bom::View)],
) -> Arc<Document> {
    let mut doc = doc.clone();
    if let Some(then) = step.drawing(id) {
        // Bodies and parameters renamed since the step, and bodies another feature builds since
        // (Break Link), keep their references.
        let then = bodies_as_in(step, then, &doc, explicit).map_or_else(|| then.clone(), Arc::new);
        let then = drawing::with_params_as_named(&then, params).map_or(then, Arc::new);
        // And its views' positions follow the joints that changed their type since.
        let then = step.drawing_as_jointed_in(&then, &doc, doc.drawing(id).map(|now| &**now)).map_or(then, Arc::new);
        if !doc.drawing(id).is_some_and(|now| Arc::ptr_eq(&then, now)) {
            Arc::make_mut(&mut doc).put_drawing(then);
        }
    }
    if !numbers.is_empty() {
        bom::put_back(Arc::make_mut(&mut doc), step, numbers);
    }
    doc
}

/// The model's step `step` with each of its drawings as `now` has it, naming the bodies and the
/// parameters as the step does.
fn drawings_from(
    mut step: Arc<Document>,
    now: &Document,
    explicit: &[(&str, &str)],
    params: &std::collections::BTreeMap<String, String>,
) -> Arc<Document> {
    let current = |d: &Arc<Drawing>| {
        let n = now.drawing(d.id).filter(|n| !Arc::ptr_eq(d, n))?;
        let bodies = bodies_as_in(now, n, &step, explicit);
        let renamed = drawing::with_params_as_named(bodies.as_ref().unwrap_or(n), params).or(bodies);
        let renamed = now.drawing_as_jointed_in(renamed.as_ref().unwrap_or(n), &step, Some(&**d)).or(renamed);
        match renamed {
            // The step's own `Arc` when only the rename differs, so the step's design is reused.
            Some(renamed) => (renamed != **d).then(|| Arc::new(renamed)),
            None => Some(n.clone()),
        }
    };
    let changed: Vec<_> = step.drawings.iter().map(current).collect();
    if changed.iter().any(Option::is_some) {
        let mut drawings = step.drawings.clone();
        for (d, n) in drawings.iter_mut().zip(changed) {
            if let Some(n) = n {
                *d = n;
            }
        }
        drawing::sort(&mut drawings);
        let step = Arc::make_mut(&mut step);
        step.drawings = drawings;
    }
    step
}

fn checkpoint(s: &mut Session, p: &Value) -> Result<Value> {
    let held = bool_(p, "held") == Some(true);
    let checkpoint = if held {
        s.held_checkpoint()
    } else if bool_(p, "internal") == Some(true) {
        s.internal_checkpoint()
    } else {
        s.checkpoint()
    };
    reply(
        "edit.checkpoint",
        crate::schema::edit::CheckpointResult {
            checkpoint,
            held: held.then_some(true),
            restored: None,
            form_restored: None,
            document_id: None,
            recovery_kept: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

fn restore_checkpoint(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.restore_checkpoint";
    let id = p.get("checkpoint").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`checkpoint` must be an id from edit.checkpoint"))?;
    let done = |restored: bool, form_restored: bool, document_id: Option<String>, recovery_kept: Vec<String>| {
        reply(
            cmd,
            crate::schema::edit::CheckpointResult {
                checkpoint: id,
                held: None,
                restored: Some(restored),
                form_restored: form_restored.then_some(true),
                document_id,
                recovery_kept,
                param_warnings: Vec::new(),
            },
        )
    };
    let keep = bool_(p, "keep") == Some(true);
    let expected_revision = p.get("expected_revision").and_then(Value::as_u64);
    if bool_(p, "forget") == Some(true) {
        if keep {
            return Err(bad(cmd, "`forget` drops the checkpoint and `keep` keeps it: give one of them"));
        }
        if expected_revision.is_some() {
            return Err(bad(cmd, "`expected_revision` applies to restoring a checkpoint, not `forget`"));
        }
        let kept = s.drop_checkpoint(id);
        return done(false, false, None, kept);
    }
    if let Some(expected) = expected_revision {
        let current = s.design_revision();
        if current != expected {
            return Err(bad(
                cmd,
                format!("refused to restore checkpoint {id}: design revision moved from {expected} to {current} (external edit detected)"),
            ));
        }
    }
    let shown = s.document_id.clone();
    let form_restored = s.restore_checkpoint_keeping(id, keep)?;
    done(true, form_restored, (s.document_id != shown).then(|| s.document_id.clone()), Vec::new())
}

fn compute_all(s: &mut Session, _p: &Value) -> Result<Value> {
    // Kept apart from what was kept before: built from nothing, it takes none of it.
    let kept = s.model.kept().map(|k| k.rebuilt());
    s.rebuild_from_nothing(kept);
    let errors = s.model.results.iter().filter(|r| r.error.is_some()).count();
    reply("timeline.compute_all", TimelineComputeAllResult { features: s.model.results.len(), errors, param_warnings: Vec::new() })
}

pub(super) fn feature_id(s: &Session, v: Option<&Value>, cmd: &str) -> Result<u64> {
    match v {
        Some(Value::Number(n)) => n.as_u64().and_then(|id| s.doc.feature(id)).map(|f| f.id).ok_or_else(|| bad(cmd, format!("no feature `{n}`"))),
        Some(Value::String(name)) => s.doc.resolve_feature_name_in(name, s.active_component).map(|f| f.id).map_err(|e| bad(cmd, e.to_string())),
        _ => Err(bad(cmd, "`feature` must be an id or name")),
    }
}

fn cleanup_capture_position_bases(doc: &mut solidcraft_doc::Document, removed_joints: &std::collections::BTreeSet<u64>) -> Vec<u64> {
    let mut used_occs = std::collections::BTreeSet::new();
    let mut used_joints = std::collections::BTreeSet::new();
    for f in &doc.features {
        if let FeatureKind::CapturePosition { moves, joints } = &f.kind {
            for m in moves {
                used_occs.insert(m.occurrence);
            }
            for cj in joints {
                used_joints.insert(cj.joint);
            }
        }
    }
    for o in &mut doc.occurrences {
        if !used_occs.contains(&o.id)
            && let Some(base) = o.base_transform.take()
        {
            o.transform = base;
        }
    }
    let mut reset_joints = Vec::new();
    for j in &mut doc.assembly.joints {
        if !used_joints.contains(&j.id) && (removed_joints.contains(&j.id) || j.base_values.is_some()) {
            reset_joints.push(j.id);
            j.captured = None;
            if let Some(base) = j.base_values.take() {
                let dofs = j.kind.dofs().len();
                let mut q = base;
                q.resize(dofs, 0.0);
                solidcraft_doc::joints::clamp(j, &mut q);
                j.values = q;
                let base_exprs = std::mem::take(&mut j.base_exprs);
                for i in 0..dofs {
                    j.exprs.set_value(i, base_exprs.get(i).and_then(|e| e.clone()));
                }
            } else {
                j.base_exprs.clear();
            }
        }
    }
    reset_joints
}

/// `timeline.delete`: deletes features, and timeline folders with the features, joints and
/// folders in them, and reports the features that worked before and fail after it.
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.delete";
    // Resolve every key against the same timeline. A cascade or a repeated key must never
    // redirect a later delete to another feature that happens to match after the first one.
    let keys = name_or_id_values(cmd, p, "features")?;
    let mut ids = keys.iter().chain(p.get("feature")).map(|v| feature_id(s, Some(v), cmd)).collect::<Result<Vec<_>>>()?;
    let groups = group_ids(s, p, false, cmd)?;
    if ids.is_empty() && groups.is_empty() {
        return Err(bad(cmd, "`features` must list features, or `groups` timeline folders"));
    }
    // A folder goes with its features and nested folders, its features in timeline order.
    let (folders, contents) = group_tree(&s.doc, &groups);
    let joints = group_joint_ids(&s.doc, &groups);
    if let Some(why) =
        joints.iter().find_map(|joint| super::component_link::linked_joint_refusal(s, *joint, super::component_link::LinkedJointAsk::Delete))
    {
        return Err(bad(cmd, why));
    }
    ids.extend(s.doc.features.iter().filter(|f| contents.contains(&f.id)).map(|f| f.id));
    // With the history rolled back, the features after the marker are not built, so they are
    // checked on the whole history (#3471, as `selection.delete` checks them). Also flush any
    // pending deferred edits before pinning surviving body names.
    if s.doc.marker.is_some() || s.deferred_dirty() {
        s.flush_deferred_edits_checked()?;
    }
    let defer = s.defers_change_refresh() && s.doc.marker.is_none();
    // Features that work now; any of them failing after the delete is reported (a later
    // feature that names a deleted body, #267).
    let worked = super::working_features(s);
    let joints_failing = super::failing_joint_ids(s);
    let rolled_back = s.doc.marker.is_some().then(|| (s.doc.clone(), s.model.clone()));
    // Pin surviving features' evaluated body names before deleting, so disambiguated names
    // (e.g. `VIS (3)`) do not slide down into freed suffixes.
    s.pin_body_names();
    let made = s.made_bodies();
    let (placed_doc, placed_state) = (s.doc.clone(), s.model.state());
    let feature_bodies = super::browser::held_body_names(s);
    let inputs: Vec<(u64, Vec<String>)> = s.doc.features.iter().map(|f| (f.id, f.param_names.clone())).collect();
    let mut removed_capture_joints = std::collections::BTreeSet::new();
    for &id in &ids {
        if let Some(f) = s.doc.feature(id)
            && let FeatureKind::CapturePosition { joints, .. } = &f.kind
        {
            for cj in joints {
                removed_capture_joints.insert(cj.joint);
            }
        }
    }
    super::joints::delete_joints(s.doc_mut(), &joints);
    s.visibility.hidden_joints.retain(|hidden| !joints.contains(hidden));
    let mut gone = Vec::new();
    for id in ids {
        if s.doc.feature(id).is_some() {
            gone.extend(s.doc_mut().delete_feature(id)?);
        }
    }
    let gone_ids: std::collections::BTreeSet<u64> = gone.iter().copied().collect();
    let gone_inputs: Vec<String> = inputs.into_iter().filter(|(id, _)| gone_ids.contains(id)).flat_map(|(_, names)| names).collect();
    s.doc_mut().forget_input_marks(&gone_inputs);
    let (gone_bodies, left): (Vec<_>, Vec<_>) =
        feature_bodies.into_iter().flat_map(|(id, names)| names.into_iter().map(move |name| (id, name))).partition(|(id, _)| gone_ids.contains(id));
    let deleted_bodies: std::collections::BTreeSet<String> = gone_bodies.iter().map(|(_, name)| name.clone()).collect();
    if !deleted_bodies.is_empty() {
        let surviving: std::collections::BTreeSet<String> =
            left.into_iter().map(|(_, name)| name).chain(s.doc.body_components.keys().cloned()).collect();
        s.doc_mut().forget_bodies(&deleted_bodies.difference(&surviving).cloned().collect());
    }
    for jid in cleanup_capture_position_bases(s.doc_mut(), &removed_capture_joints) {
        s.pending_joint_bases.remove(&jid);
    }
    s.doc_mut().keep_placed(&placed_doc, &gone_ids);
    if !folders.is_empty() {
        s.doc_mut().timeline_groups.retain(|group| !folders.contains(&group.id));
        let gone_folders: Vec<ObjectId> = folders.iter().copied().collect();
        s.doc_mut().remove_configuration_folders(&gone_folders);
    }
    if s.active_sketch.is_some_and(|a| gone.contains(&a)) {
        s.active_sketch = None;
        s.sketching_view = None;
    }
    // An inserted file's feature takes its components with it.
    if s.active_component != 0 && !s.doc.components.iter().any(|c| c.id == s.active_component) {
        s.active_component = 0;
    }
    s.clear_selection();
    let mut forgotten: std::collections::BTreeSet<String> =
        deleted_bodies.into_iter().chain(made.into_iter().filter(|(f, _)| gone_ids.contains(f)).map(|(_, name)| name)).collect();
    // A deleted body that is hidden, locked or see-through is forgotten in this step, on the
    // design evaluated without it: a later step of the run may give a new body its name.
    let shown_apart = defer && {
        let placed = s.placed_names_of_deleted((&placed_doc, &placed_state), &gone_bodies);
        s.has_display_of(&forgotten.iter().cloned().chain(placed).collect())
    };
    if defer && !shown_apart {
        s.defer_delete();
        let out = TimelineDeleteResult {
            deleted: gone,
            joints: (!joints.is_empty()).then_some(joints),
            groups: (!folders.is_empty()).then(|| folders.into_iter().collect()),
            failing: None,
            warnings: Vec::new(),
            failing_joints: None,
            unchecked: Vec::new(),
            param_warnings: Vec::new(),
        };
        return reply(cmd, out);
    }
    s.finish_deferred_edits(None)?;
    forgotten.extend(s.placed_names_of_deleted((&placed_doc, &placed_state), &gone_bodies));
    s.forget_deleted_bodies(forgotten);
    let (failing, unchecked) = match &rolled_back {
        Some((before_doc, before)) => {
            let (broken, unchecked) = newly_broken_as_asked(p, before_doc, before, &s.doc, &s.model);
            (broken.into_iter().map(|(feature, error)| super::FailingFeature { feature, error }).collect(), unchecked)
        }
        None => (super::newly_failing_features(s, &worked), Vec::new()),
    };
    let failing_joints = super::newly_failing_joints(s, &joints_failing);
    let out = TimelineDeleteResult {
        deleted: gone,
        joints: (!joints.is_empty()).then_some(joints),
        groups: (!folders.is_empty()).then(|| folders.into_iter().collect()),
        failing: (!failing.is_empty()).then_some(failing),
        warnings: Vec::new(),
        failing_joints: Some(failing_joints).filter(|f| !f.is_empty()),
        unchecked,
        param_warnings: Vec::new(),
    };
    reply(cmd, out)
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.rename";
    let id = feature_id(s, p.get("feature"), cmd)?;
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= 128)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    let old = s.doc.feature(id).map(|f| f.name.clone()).ok_or_else(|| bad(cmd, "feature"))?;
    // A name belongs to the component that holds the feature (#11258): the name another
    // component holds is free here, and the name this component holds is refused.
    let component = s.doc.feature(id).map(|f| f.component).unwrap_or(0);
    // Two sketches clash in any letter case, as when one is made (`Document::name_clash`).
    let is_sketch = s.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. }));
    let clash = s.doc.features.iter().find(|f| {
        f.id != id
            && f.component == component
            && (f.name == name || (is_sketch && matches!(f.kind, FeatureKind::Sketch { .. }) && solidcraft_doc::same_feature_name(&f.name, name)))
    });
    if let Some(other) = clash {
        return Err(bad(cmd, format!("another feature is called `{}`", other.name)));
    }
    if s.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::ConstructionPlane { .. })) {
        super::features::check_plane_name(name, cmd)?;
    }
    if name == old {
        return reply(cmd, TimelineRenameResult { feature: id, name: name.to_string(), param_warnings: Vec::new() });
    }
    let names = BTreeMap::from([(old.clone(), name.to_string())]);
    let sketches = BTreeMap::new();
    let doc = s.doc_mut();
    if let Some(f) = doc.feature_mut(id) {
        f.name = name.to_string();
    }
    for f in doc.features.iter_mut() {
        f.kind.remap_refs(&sketches, &names);
    }
    // The hidden list follows in `Session::refresh_from` (undo and redo too).
    for sel in &mut s.selection {
        if let Sel::Plane { name: n, .. } = sel
            && *n == old
        {
            *n = name.to_string();
        }
    }
    reply(cmd, TimelineRenameResult { feature: id, name: name.to_string(), param_warnings: Vec::new() })
}

fn timeline_group_id(s: &Session, p: &Value, cmd: &str) -> Result<ObjectId> {
    timeline_group_id_field(s, p, "group", cmd)
}

fn timeline_group_id_field(s: &Session, p: &Value, field: &str, cmd: &str) -> Result<ObjectId> {
    let id =
        p.get(field).and_then(Value::as_u64).map(ObjectId::numbered).ok_or_else(|| bad(cmd, format!("`{field}` must be a timeline folder id")))?;
    if s.doc.timeline_groups.iter().any(|group| group.id == id) { Ok(id) } else { Err(bad(cmd, format!("no timeline folder {id}"))) }
}

fn group_features(s: &Session, p: &Value, required: bool, cmd: &str) -> Result<Vec<u64>> {
    let values = match p.get("features") {
        Some(Value::Array(values)) => values,
        None if !required => return Ok(Vec::new()),
        _ => return Err(bad(cmd, "`features` must be a list of feature ids or names")),
    };
    if values.is_empty() && required {
        return Err(bad(cmd, "`features` must list at least one feature"));
    }
    if values.len() > 10_000 {
        return Err(bad(cmd, "too many features"));
    }
    let mut ids = Vec::new();
    for value in values {
        let id = feature_id(s, Some(value), cmd)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn group_joints(s: &Session, p: &Value, cmd: &str) -> Result<Vec<u64>> {
    let values = match p.get("joints") {
        None => return Ok(Vec::new()),
        Some(Value::Array(values)) if values.len() <= 10_000 => values,
        _ => return Err(bad(cmd, "`joints` must list at most 10000 joint ids or names")),
    };
    let mut ids = std::collections::BTreeSet::new();
    for value in values {
        ids.insert(super::joints::joint_id(s, Some(value), cmd)?);
    }
    Ok(ids.into_iter().collect())
}

fn group_joint_ids(doc: &solidcraft_doc::Document, roots: &[ObjectId]) -> Vec<u64> {
    let folders = group_tree(doc, roots).0;
    let ids: std::collections::BTreeSet<u64> =
        doc.timeline_groups.iter().filter(|group| folders.contains(&group.id)).flat_map(|group| group.joints.iter().copied()).collect();
    doc.assembly.joints.iter().filter(|joint| ids.contains(&joint.id)).map(|joint| joint.id).collect()
}

fn group_ids(s: &Session, p: &Value, required: bool, cmd: &str) -> Result<Vec<ObjectId>> {
    let values = match p.get("groups") {
        Some(Value::Array(values)) => values,
        None if !required => return Ok(Vec::new()),
        None => return Err(bad(cmd, "`groups` must be a list of timeline folder ids")),
        _ => return Err(bad(cmd, "`groups` must be a list of timeline folder ids")),
    };
    if values.is_empty() && required {
        return Err(bad(cmd, "`groups` must list at least one folder"));
    }
    if values.len() > 10_000 {
        return Err(bad(cmd, "too many folders"));
    }
    let mut ids = Vec::new();
    for value in values {
        let id = value.as_u64().map(ObjectId::numbered).ok_or_else(|| bad(cmd, "`groups` must contain folder ids"))?;
        if !s.doc.timeline_groups.iter().any(|group| group.id == id) {
            return Err(bad(cmd, format!("no timeline folder {id}")));
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn group_move_would_cycle(s: &Session, target: ObjectId, sources: &[ObjectId]) -> bool {
    let sources: std::collections::BTreeSet<ObjectId> = sources.iter().copied().collect();
    let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> =
        s.doc.timeline_groups.iter().map(|group| (group.id, group.parent)).collect();
    let mut current = Some(target);
    let mut steps = 0usize;
    while let Some(id) = current {
        if sources.contains(&id) {
            return true;
        }
        steps += 1;
        if steps > s.doc.timeline_groups.len() {
            return true;
        }
        current = parents.get(&id).copied().flatten();
    }
    false
}

fn group_feature_ids(doc: &solidcraft_doc::Document, roots: &[ObjectId]) -> std::collections::BTreeSet<u64> {
    group_tree(doc, roots).1
}

/// The timeline folders `roots` and every folder nested in them, and the features they hold.
fn group_tree(doc: &solidcraft_doc::Document, roots: &[ObjectId]) -> (std::collections::BTreeSet<ObjectId>, std::collections::BTreeSet<u64>) {
    let by_id: std::collections::BTreeMap<ObjectId, &solidcraft_doc::TimelineGroup> =
        doc.timeline_groups.iter().map(|group| (group.id, group)).collect();
    let mut children = std::collections::BTreeMap::<ObjectId, Vec<ObjectId>>::new();
    for group in &doc.timeline_groups {
        if let Some(parent) = group.parent {
            children.entry(parent).or_default().push(group.id);
        }
    }
    let mut pending = roots.to_vec();
    let mut visited = std::collections::BTreeSet::new();
    let mut features = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        if let Some(group) = by_id.get(&id) {
            features.extend(group.features.iter().copied());
            pending.extend(children.get(&id).into_iter().flatten().copied());
        }
    }
    (visited, features)
}

pub(super) fn sort_group_features(doc: &mut solidcraft_doc::Document) {
    sort_folder_features(&doc.features, &mut doc.timeline_groups);
}

fn sort_folder_features(features: &[Feature], folders: &mut [solidcraft_doc::TimelineGroup]) {
    let positions: std::collections::BTreeMap<u64, usize> = features.iter().enumerate().map(|(index, feature)| (feature.id, index)).collect();
    for group in folders {
        group.features.sort_by_key(|feature| positions.get(feature).copied().unwrap_or(usize::MAX));
    }
}

fn require_contiguous_groups(doc: &solidcraft_doc::Document, cmd: &str) -> Result<()> {
    let Some(id) = solidcraft_doc::non_contiguous_timeline_group(&doc.features, &doc.timeline_groups) else { return Ok(()) };
    Err(not_contiguous(&doc.timeline_groups, id, cmd))
}

fn not_contiguous(folders: &[solidcraft_doc::TimelineGroup], id: ObjectId, cmd: &str) -> EngineError {
    let name = folders.iter().find(|group| group.id == id).map(|group| group.name.as_str()).unwrap_or("unknown");
    bad(cmd, format!("timeline folder `{name}` must contain one contiguous run of features"))
}

/// Why the new folder `made` cannot be made: the folder `broken` of `folders` would not hold one
/// run of features. A folder around the new one, or the new one itself, was given features that
/// are not next to each other; any other folder would lose features from between those it keeps.
fn cannot_group(folders: &[solidcraft_doc::TimelineGroup], made: ObjectId, broken: ObjectId, cmd: &str) -> EngineError {
    match split_folder(folders, made, broken) {
        Some(name) => bad(
            cmd,
            format!(
                "grouping these features would split timeline folder `{name}`: it would keep features on both sides of them. Make the new folder inside `{name}` instead (`parent`: {broken})"
            ),
        ),
        None => not_contiguous(folders, broken, cmd),
    }
}

/// The name of the folder `broken` when making the folder `made` would split it: `broken` is
/// neither `made` nor a folder around it, so it only lost features.
fn split_folder(folders: &[solidcraft_doc::TimelineGroup], made: ObjectId, broken: ObjectId) -> Option<&str> {
    let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> = folders.iter().map(|folder| (folder.id, folder.parent)).collect();
    let mut at = Some(made);
    for _ in 0..=folders.len() {
        let Some(id) = at else { break };
        if id == broken {
            return None;
        }
        at = parents.get(&id).copied().flatten();
    }
    folders.iter().find(|folder| folder.id == broken).map(|folder| folder.name.as_str())
}

/// The design's folders once `folder` is added, taking its features and joints out of any other
/// folder and becoming the parent of the folders `groups` (whose features and joints it then holds
/// through them), and the first folder that would no longer be one run of features, if any.
fn folders_with(
    doc: &solidcraft_doc::Document,
    mut folder: solidcraft_doc::TimelineGroup,
    groups: &[ObjectId],
) -> (Vec<solidcraft_doc::TimelineGroup>, Option<ObjectId>) {
    let nested = group_feature_ids(doc, groups);
    folder.features.retain(|feature| !nested.contains(feature));
    let nested_joints = group_joint_ids(doc, groups);
    folder.joints.retain(|joint| !nested_joints.contains(joint));
    let mut next = doc.timeline_groups.clone();
    for group in &mut next {
        group.joints.retain(|joint| !folder.joints.contains(joint));
        group.features.retain(|feature| !folder.features.contains(feature));
        if groups.contains(&group.id) {
            group.parent = Some(folder.id);
        }
    }
    next.push(folder);
    sort_folder_features(&doc.features, &mut next);
    let broken = solidcraft_doc::non_contiguous_timeline_group(&doc.features, &next);
    (next, broken)
}

/// A new folder named `name` holding `features` and `joints`, inside the folder `parent` (`None`:
/// at the history's root), as `timeline.group` makes it. Returns its id.
pub(crate) fn new_folder(s: &mut Session, name: &str, features: Vec<u64>, joints: Vec<u64>, parent: Option<ObjectId>, cmd: &str) -> Result<ObjectId> {
    // Folder names are 1…128 characters, as `timeline.rename_group` takes them.
    let name: String = name.trim().chars().take(128).collect();
    let name = if name.is_empty() { free_folder_name(&s.doc) } else { name };
    let id = s.doc_mut().new_object_id()?;
    let (folders, broken) = folders_with(&s.doc, solidcraft_doc::TimelineGroup { id, name, parent, features, joints }, &[]);
    if let Some(broken) = broken {
        return Err(not_contiguous(&folders, broken, cmd));
    }
    s.doc_mut().timeline_groups = folders;
    Ok(id)
}

/// A new folder's name: `Folder` and the number one past the folders, or the first number after
/// it no folder's name has.
fn free_folder_name(doc: &solidcraft_doc::Document) -> String {
    let folders = &doc.timeline_groups;
    (folders.len().saturating_add(1)..)
        .map(|n| format!("Folder{n}"))
        .find(|name| folders.iter().all(|folder| folder.name != *name))
        .unwrap_or_else(|| "Folder".into())
}

/// The id a folder that is only being tried out goes by.
const TRIAL_FOLDER: ObjectId = ObjectId::numbered(u64::MAX);

impl Session {
    /// Why `timeline.group` would refuse a new folder holding `features` inside the folder
    /// `parent` (`None` at the history's root), in words for a menu's tooltip; `None` when it
    /// would make it.
    pub fn group_refusal(&self, features: &[u64], parent: Option<ObjectId>) -> Option<String> {
        self.folder_refusal(features, &[], parent)
    }

    /// [`Session::group_refusal`] for a new folder that also holds the folders `groups`.
    pub fn folder_refusal(&self, features: &[u64], groups: &[ObjectId], parent: Option<ObjectId>) -> Option<String> {
        if features.is_empty() && groups.is_empty() {
            return Some("No features are selected".into());
        }
        let trial = solidcraft_doc::TimelineGroup { id: TRIAL_FOLDER, name: String::new(), parent, features: features.to_vec(), joints: Vec::new() };
        let (folders, broken) = folders_with(&self.doc, trial, groups);
        let broken = broken?;
        Some(match split_folder(&folders, TRIAL_FOLDER, broken) {
            Some(name) => format!("Grouping these features would split folder {name}"),
            None => "The features aren't next to each other in the history".into(),
        })
    }
}

fn group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.group";
    // A design file holds at most this many folders: one more would save and not open again.
    if s.doc.timeline_groups.len() >= solidcraft_doc::MAX_FEATURES {
        return Err(bad(cmd, format!("a design holds at most {} timeline folders", solidcraft_doc::MAX_FEATURES)));
    }
    let features = group_features(s, p, false, cmd)?;
    let joints = group_joints(s, p, cmd)?;
    let groups = group_ids(s, p, false, cmd)?;
    let name = match str_(p, "name").map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if name.chars().count() <= 128 => name.to_string(),
        Some(_) => return Err(bad(cmd, "`name` must be 1…128 characters")),
        None => free_folder_name(&s.doc),
    };
    let id = s.doc_mut().new_object_id()?;
    let parent = match p.get("parent") {
        // Features of one folder are grouped inside it: a folder outside it would split it (#35975).
        None => solidcraft_doc::common_timeline_group(&s.doc.timeline_groups, &features, &groups),
        Some(Value::Null) => None,
        Some(_) => Some(timeline_group_id_field(s, p, "parent", cmd)?),
    };
    if let Some(parent) = parent
        && group_move_would_cycle(s, parent, &groups)
    {
        return Err(bad(cmd, "a new folder cannot contain an ancestor of its parent"));
    }
    let folder = solidcraft_doc::TimelineGroup { id, name: name.clone(), parent, features, joints };
    let (folders, broken) = folders_with(&s.doc, folder, &groups);
    if let Some(broken) = broken {
        return Err(cannot_group(&folders, id, broken, cmd));
    }
    s.doc_mut().timeline_groups = folders;
    reply(cmd, TimelineGroupMade { group: id, name, parent, groups, param_warnings: Vec::new() })
}

fn ungroup(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.ungroup";
    let ids = match p.get("groups") {
        Some(Value::Array(values)) if !values.is_empty() && values.len() <= 10_000 => {
            let mut ids = Vec::new();
            for value in values {
                let id = value.as_u64().map(ObjectId::numbered).ok_or_else(|| bad(cmd, "`groups` must contain timeline folder ids"))?;
                if !s.doc.timeline_groups.iter().any(|group| group.id == id) {
                    return Err(bad(cmd, format!("no timeline folder {id}")));
                }
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            ids
        }
        Some(Value::Array(_)) => return Err(bad(cmd, "`groups` must list 1…10000 timeline folder ids")),
        Some(_) => return Err(bad(cmd, "`groups` must be a list of timeline folder ids")),
        None => vec![timeline_group_id(s, p, cmd)?],
    };
    let parents: std::collections::BTreeMap<ObjectId, Option<ObjectId>> =
        s.doc.timeline_groups.iter().filter(|group| ids.contains(&group.id)).map(|group| (group.id, group.parent)).collect();
    let surviving_parent = |mut parent: Option<ObjectId>| {
        let mut steps = 0usize;
        while let Some(id) = parent.filter(|id| ids.contains(id)) {
            parent = parents.get(&id).copied().flatten();
            steps += 1;
            if steps > parents.len() {
                return None;
            }
        }
        parent
    };
    let mut next = (*s.doc).clone();
    let moved_features: Vec<(Option<ObjectId>, Vec<u64>, Vec<u64>)> = next
        .timeline_groups
        .iter()
        .filter(|group| ids.contains(&group.id))
        .map(|group| (surviving_parent(group.parent), group.features.clone(), group.joints.clone()))
        .collect();
    for group in &mut next.timeline_groups {
        if ids.contains(&group.id) {
            continue;
        }
        group.parent = surviving_parent(group.parent);
        for (_, features, joints) in moved_features.iter().filter(|(parent, _, _)| *parent == Some(group.id)) {
            group.joints.extend(joints.iter().copied());
            group.features.extend(features.iter().copied());
        }
    }
    next.timeline_groups.retain(|group| !ids.contains(&group.id));
    next.remove_configuration_folders(&ids);
    sort_group_features(&mut next);
    require_contiguous_groups(&next, cmd)?;
    *s.doc_mut() = next;
    reply(cmd, TimelineUngrouped { groups: ids, param_warnings: Vec::new() })
}

fn rename_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.rename_group";
    let id = timeline_group_id(s, p, cmd)?;
    let name = str_(p, "name")
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= 128)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?;
    if let Some(group) = s.doc_mut().timeline_groups.iter_mut().find(|group| group.id == id) {
        group.name = name.to_string();
    }
    reply(cmd, TimelineGroupRenamed { group: id, name: name.to_string(), param_warnings: Vec::new() })
}

fn move_to_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.move_to_group";
    let features = group_features(s, p, false, cmd)?;
    let joints = group_joints(s, p, cmd)?;
    let groups = group_ids(s, p, false, cmd)?;
    if features.is_empty() && joints.is_empty() && groups.is_empty() {
        return Err(bad(cmd, "list at least one feature, joint or folder"));
    }
    let target = match p.get("group") {
        Some(Value::Null) | None => None,
        Some(_) => Some(timeline_group_id(s, p, cmd)?),
    };
    if let Some(target) = target
        && group_move_would_cycle(s, target, &groups)
    {
        return Err(bad(cmd, "a folder cannot be moved into itself or one of its descendants"));
    }
    let regrouped = |doc: &Document| {
        let mut next = doc.clone();
        for group in &mut next.timeline_groups {
            group.joints.retain(|joint| !joints.contains(joint));
            group.features.retain(|feature| !features.contains(feature));
            if Some(group.id) == target {
                group.joints.extend(joints.iter().copied());
                group.features.extend(features.iter().copied());
            }
        }
        for group in &mut next.timeline_groups {
            if groups.contains(&group.id) {
                group.parent = target;
            }
        }
        sort_group_features(&mut next);
        next
    };
    let mut next = regrouped(&s.doc);
    let split = solidcraft_doc::non_contiguous_timeline_group(&next.features, &next.timeline_groups).is_some();
    if let Some(target) = target.filter(|_| split) {
        // Not next to the folder, the features go there (#33865).
        s.pin_timeline_body_names();
        next = regrouped(&s.doc);
        let mut moving = group_feature_ids(&s.doc, &groups);
        moving.extend(features.iter().copied());
        let (moved, model) = move_beside_folder(s, &next, target, &moving, cmd)?;
        next = moved;
        if let Some(model) = model {
            s.model = model;
        }
    } else if split {
        // Left where they are, the features would split the folder: they go right after it (#36205).
        s.pin_timeline_body_names();
        next = regrouped(&s.doc);
        let mut leaving = group_feature_ids(&s.doc, &groups);
        leaving.extend(features.iter().copied());
        let split = move_after_split_folders(&mut next, &leaving, cmd)?;
        let what = format!("moving the features to after timeline folder {}", and_list(&split));
        let (checked, _, model) = check_reorder(s, next, &[], None, false, &what, cmd)?;
        next = checked;
        if let Some(model) = model {
            s.model = model;
        }
    }
    require_contiguous_groups(&next, cmd)?;
    *s.doc_mut() = next;
    reply(cmd, TimelineMovedToGroup { features, joints, groups, group: target, param_warnings: Vec::new() })
}

/// `next`, the design with the features `moving` already listed in the folder `target`, with them
/// moved next to what the folder holds besides them, or, when it holds nothing, next to what the
/// nearest folder around it holds, or to each other. They go after it when one of them stands
/// after its first feature, else before it, and to its other side when that would break a feature.
/// They are active or rolled back as the feature they land next to. Returns the design and the
/// model the move was checked on.
fn move_beside_folder(
    s: &Session,
    next: &Document,
    target: ObjectId,
    moving: &std::collections::BTreeSet<u64>,
    cmd: &str,
) -> Result<(Document, Option<solidcraft_doc::Model>)> {
    let mut beside = std::collections::BTreeSet::new();
    let mut folder = Some(target);
    for _ in 0..=s.doc.timeline_groups.len() {
        let Some(id) = folder.filter(|_| beside.is_empty()) else { break };
        beside = group_feature_ids(&s.doc, &[id]);
        beside.retain(|feature| !moving.contains(feature));
        folder = s.doc.timeline_groups.iter().find(|group| group.id == id).and_then(|group| group.parent);
    }
    if beside.is_empty() {
        beside.clone_from(moving);
    }
    let features = &s.doc.features;
    let place = |ids: &std::collections::BTreeSet<u64>| {
        let first = features.iter().position(|feature| ids.contains(&feature.id));
        first.zip(features.iter().rposition(|feature| ids.contains(&feature.id)))
    };
    let (Some((first, last)), Some((_, moving_last))) = (place(&beside), place(moving)) else {
        return Err(bad(cmd, "the features to move are not in the timeline"));
    };
    let marker = s.doc.marker.unwrap_or(features.len());
    let ids: Vec<u64> = moving.iter().copied().collect();
    let go = |slot: usize, neighbour: usize| {
        reorder_features(s, next.clone(), &ids, slot, Some(neighbour < marker), false, cmd).map(|(doc, _, _, model)| (doc, model))
    };
    let (after, before) = ((last.saturating_add(1), last), (first, first));
    let (one, other) = if moving_last < first { (before, after) } else { (after, before) };
    go(one.0, one.1).or_else(|refusal| go(other.0, other.1).map_err(|_| refusal))
}

/// Moves each feature of `leaving` (those that just left their folder for the top level) that still
/// stands between features a folder keeps to right after that folder, in the order they had. A
/// feature already outside the folder's run stays where it is. Every feature keeps its side of the
/// history marker: refused when a moved one would go from before the marker to after it. Returns
/// the names of the folders, quoted.
fn move_after_split_folders(doc: &mut Document, leaving: &std::collections::BTreeSet<u64>, cmd: &str) -> Result<Vec<String>> {
    let mut split = Vec::new();
    // Each turn mends one outermost folder.
    for _ in 0..doc.timeline_groups.len() {
        let Some(mut id) = solidcraft_doc::non_contiguous_timeline_group(&doc.features, &doc.timeline_groups) else { break };
        let parents: BTreeMap<ObjectId, Option<ObjectId>> = doc.timeline_groups.iter().map(|group| (group.id, group.parent)).collect();
        for _ in 0..parents.len() {
            let Some(parent) = parents.get(&id).copied().flatten() else { break };
            id = parent;
        }
        let kept = group_feature_ids(doc, &[id]);
        let is_kept = |feature: &Feature| kept.contains(&feature.id);
        let (Some(first), Some(last)) = (doc.features.iter().position(is_kept), doc.features.iter().rposition(is_kept)) else { break };
        let marker = doc.marker;
        let Some(run) = doc.features.get_mut(first..=last) else { break };
        // Only the features that leave may move: a folder split by any other stays refused.
        if run.iter().any(|feature| !kept.contains(&feature.id) && !leaving.contains(&feature.id)) {
            break;
        }
        let name = doc.timeline_groups.iter().find(|group| group.id == id).map_or("", |group| group.name.as_str());
        if let Some(marker) = marker.filter(|marker| *marker <= last) {
            let active = run.iter().take(marker.saturating_sub(first));
            let rolled_back: Vec<String> =
                active.filter(|feature| !kept.contains(&feature.id)).map(|feature| format!("`{}`", feature.name)).collect();
            if !rolled_back.is_empty() {
                let them = if rolled_back.len() == 1 { "it" } else { "them" };
                return Err(bad(
                    cmd,
                    format!(
                        "moving {} out of timeline folder `{name}` would put {them} after the history marker, which rolls {them} back: move the history marker past the folder first",
                        and_list(&rolled_back)
                    ),
                ));
            }
        }
        // A stable sort: the features the folder keeps, then those that leave it.
        run.sort_by_key(|feature| !kept.contains(&feature.id));
        split.push(format!("`{name}`"));
    }
    Ok(split)
}

fn move_many(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.move_many";
    let mut features = group_features(s, p, false, cmd)?;
    let groups = group_ids(s, p, false, cmd)?;
    if features.is_empty() && groups.is_empty() {
        return Err(bad(cmd, "list at least one feature or folder"));
    }
    let target = match p.get("group") {
        Some(Value::Null) | None => None,
        Some(_) => Some(timeline_group_id(s, p, cmd)?),
    };
    if let Some(target) = target
        && group_move_would_cycle(s, target, &groups)
    {
        return Err(bad(cmd, "a folder cannot be moved into itself or one of its descendants"));
    }
    let nested = group_feature_ids(&s.doc, &groups);
    features.retain(|feature| !nested.contains(feature));
    let moving: Vec<u64> =
        s.doc.features.iter().filter(|feature| nested.contains(&feature.id) || features.contains(&feature.id)).map(|feature| feature.id).collect();
    let (slot, _) = move_slot(s, p, &moving, cmd)?;
    let active = active_param(p, cmd)?;
    let allow = allow_errors(p, cmd)?;
    s.pin_timeline_body_names();
    let mut next = (*s.doc).clone();
    for group in &mut next.timeline_groups {
        group.features.retain(|feature| !features.contains(feature));
        if Some(group.id) == target {
            group.features.extend(features.iter().copied());
        }
        if groups.contains(&group.id) {
            group.parent = target;
        }
    }
    sort_group_features(&mut next);
    let (next, ordered, broken, checked) = reorder_features(s, next, &moving, slot, active, allow, cmd)?;
    if next != *s.doc {
        if let Some(model) = checked {
            s.model = model;
        }
        *s.doc_mut() = next;
    }
    reply(
        cmd,
        TimelineMoved {
            features: ordered,
            groups,
            group: target,
            position: slot,
            broken: allow.then(|| broken_features(&broken)),
            warnings: Vec::new(),
            failing_joints: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

fn rollback(s: &mut Session, p: &Value) -> Result<Value> {
    move_marker(s, p, "timeline.rollback")
}

fn roll_to(s: &mut Session, p: &Value) -> Result<Value> {
    move_marker(s, p, "timeline.roll_to")
}

/// One step back: what the History bar's Back control does, as a command, so it can carry a
/// keyboard shortcut, which a click-only control cannot.
fn step_back(s: &mut Session, _p: &Value) -> Result<Value> {
    step_marker(s, "timeline.step_back", -1)
}

/// One step forward: what the History bar's Forward control does, as a command, so it can carry a
/// keyboard shortcut, which a click-only control cannot.
fn step_forward(s: &mut Session, _p: &Value) -> Result<Value> {
    step_marker(s, "timeline.step_forward", 1)
}

/// The history marker moved `direction` features from where it is now, bounded at either end of
/// the history: one step of the History bar's Back and Forward controls, as a command. A step at
/// an end leaves the marker where it is. Like `timeline.roll_to`, it clears the selection.
fn step_marker(s: &mut Session, cmd: &str, direction: i32) -> Result<Value> {
    let n = s.doc.features.len();
    let at = s.doc.marker.unwrap_or(n);
    let to = if direction < 0 { at.saturating_sub(1) } else { at.saturating_add(1).min(n) };
    set_marker(
        s,
        match to {
            k if k < n => Some(k),
            _ => None,
        },
    );
    s.clear_selection();
    reply(cmd, TimelineMarkerResult { marker: s.doc.marker.unwrap_or(n), features: n, failing: Vec::new(), param_warnings: Vec::new() })
}

/// To the start of the history: `timeline.roll_to` with `position: 0`, as a command of its own
/// because a keybinding carries no parameters (the Keymap binds a command id to keys and nothing
/// else), so no key could reach the start through `timeline.roll_to`.
fn roll_to_start(s: &mut Session, _p: &Value) -> Result<Value> {
    move_marker(s, &json!({"position": 0}), "timeline.roll_to_start")
}

/// To the end of the history: `timeline.roll_to` with `position: "end"`, as a command of its own,
/// for the same reason.
fn roll_to_end(s: &mut Session, _p: &Value) -> Result<Value> {
    move_marker(s, &json!({"position": "end"}), "timeline.roll_to_end")
}

/// Put the history marker at `marker`. A marker that stays leaves the design untouched: borrowing it
/// mutably would copy it, and the command would then count as a change that adds an undo step and
/// ends what Redo can bring back (#33710).
fn set_marker(s: &mut Session, marker: Option<usize>) {
    if s.doc.marker != marker {
        s.doc_mut().marker = marker;
    }
}

/// `timeline.rollback` and `timeline.roll_to`, refusing in the name of the one asked for (#4712).
fn move_marker(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let n = s.doc.features.len();
    // A null `position` means the end, as an omitted one does, so it is not given (#33913).
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if given("feature") && given("position") {
        return Err(bad(cmd, "give `feature` or `position`, not both"));
    }
    let pos = match p.get("feature") {
        Some(f) => {
            let id = feature_id(s, Some(f), cmd)?;
            s.doc.feature_index(id).map(|i| i + 1)
        }
        // A number of features, or "end" (as omitting it); anything else is refused rather than
        // read as "end".
        None => match p.get("position") {
            None | Some(Value::Null) => None,
            Some(Value::String(t)) if t.trim().eq_ignore_ascii_case("end") => None,
            Some(v) => {
                let x = v.as_f64().or_else(|| v.as_str().and_then(|t| t.trim().parse::<f64>().ok())).and_then(crate::params::finite);
                let why = "`position` must be a number of features to keep active, or \"end\"";
                let x = x.ok_or_else(|| bad(cmd, why))?;
                // A negative position was taken as 0, rolling the whole timeline back: an agent
                // meaning "one step back" by -1 lost every body without a word (#4712).
                if x < 0.0 {
                    return Err(bad(cmd, format!("`position` {x} is negative: it counts the features to keep active, 0 to {n} (or \"end\")")));
                }
                Some(x as usize)
            }
        },
    };
    set_marker(
        s,
        match pos {
            Some(k) if k < n => Some(k),
            _ => None,
        },
    );
    s.clear_selection();
    reply(cmd, TimelineMarkerResult { marker: s.doc.marker.unwrap_or(n), features: n, failing: Vec::new(), param_warnings: Vec::new() })
}

/// The features named by `feature: id|name` and/or `features: [id|name]` (or one id|name), in
/// the order given and without repeats. Each must exist.
fn feature_ids(s: &Session, p: &Value, cmd: &str) -> Result<Vec<u64>> {
    let mut given: Vec<&Value> = Vec::new();
    if let Some(f) = p.get("feature").filter(|v| !v.is_null()) {
        given.push(f);
    }
    match p.get("features") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) if a.len() <= 10_000 => given.extend(a),
        Some(Value::Array(_)) => return Err(bad(cmd, "too many features")),
        Some(one @ (Value::Number(_) | Value::String(_))) => given.push(one),
        Some(_) => return Err(bad(cmd, "`features` must be a list of feature ids or names")),
    }
    if given.is_empty() {
        return Err(bad(cmd, "`feature` (id or name) or `features` (a list of them) must name a feature"));
    }
    let mut ids = Vec::new();
    for v in given {
        let id = feature_id(s, Some(v), cmd)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

type BodyNamePins = (u64, Vec<String>, Vec<usize>, Option<solidcraft_doc::PatternBodyLayout>);

/// The names the features from the first of `ids` to be suppressed on made, for those that made a
/// body numbered by the counter (`BodyN`). Counted bodies take the next free number each time the
/// design is computed, so once a feature that made one is suppressed, every counted body after it
/// would move down one (`Body2` becoming `Body1`) and break what names it, such as a Move of
/// `Body2` (#4302). Stored as their names, they stay as they were, as when a counted body is
/// renamed (#1109). The suppressed feature keeps its own too: the counter passes the names of
/// suppressed features by, so a body made meanwhile does not take `Body1` and lose it again when
/// the feature is back.
fn counted_names_from(s: &Session, ids: &[u64]) -> Vec<BodyNamePins> {
    let made = |f: &Feature| -> Vec<String> {
        // The material a cut kept (#29393) has its names in a list of its own, pinned with the rest.
        s.model
            .result(f.id)
            .map(|r| r.state.bodies.iter().filter(|b| b.feature == f.id && !b.kept_removed).map(|b| b.name.clone()).collect())
            .unwrap_or_default()
    };
    let makes_counted = |f: &Feature| (0..made(f).len()).any(|i| super::browser::counted(f, i));
    let first = s.doc.features.iter().position(|f| ids.contains(&f.id) && !f.suppressed && makes_counted(f));
    let Some(at) = first else { return Vec::new() };
    s.doc
        .features
        .iter()
        .skip(at)
        .filter(|f| makes_counted(f))
        .filter_map(|f| {
            let state = &s.model.result(f.id)?.state;
            Some((f.id, made(f), state.pattern_left_out(f.id).to_vec(), state.pattern_body_layout(f.id).cloned()))
        })
        .collect()
}

/// The names of the bodies feature `id` makes now, and the name slots it leaves empty.
fn names_and_empty_slots(s: &Session, id: u64) -> (Vec<String>, Vec<usize>) {
    let built = s.model.result(id).filter(|r| r.error.is_none() && !r.skipped);
    let made =
        |r: &solidcraft_doc::FeatureResult| r.state.bodies.iter().filter(|b| b.feature == id && !b.kept_removed).map(|b| b.name.clone()).collect();
    built.map(|r| (made(r), r.state.pattern_left_out(id).to_vec())).unwrap_or_default()
}

/// Whether an edit of the pattern `f` finds the names of its copies stored by their places
/// (`Feature::pattern_names_by_place`): a Join says so itself, and without one they always are
/// when its result has places for them.
fn names_by_place(s: &Session, f: &Feature) -> bool {
    match f.kind {
        FeatureKind::Pattern { join: true, .. } => f.pattern_names_by_place,
        FeatureKind::Pattern { .. } => s.model.result(f.id).is_some_and(|r| r.state.pattern_body_layout(f.id).is_some()),
        _ => false,
    }
}

/// A body Pattern's copy names move with the bodies they copy (#12114). Both
/// timeline edits take explicit names in the order the copies are made.
fn edit_pattern_names(s: &mut Session, old: &Feature, edited: &mut Feature, names_given: bool) {
    let FeatureKind::Pattern { bodies, .. } = &old.kind else { return };
    if names_given || !solidcraft_doc::names_follow_copies(edited) {
        // A skipped build would otherwise save the old pieces again from the session.
        edited.inactive_pattern_pieces = None;
        s.forget_noted_pattern(old.id);
    }
    if names_given {
        edited.pattern_names_in_order = edited.pins_every_body_name();
        edited.pattern_names_by_place = false;
        return;
    }
    edited.pattern_names_by_place = names_by_place(s, old);
    // A pattern made in memory may not have stored its copies' names yet. Take
    // them from the last build before moving them with their sources.
    if old.pins_every_body_name()
        && !old.pattern_names_in_order
        && let Some(r) = s.model.result(old.id).filter(|r| r.error.is_none() && !r.skipped)
    {
        let made: Vec<String> = r.state.bodies.iter().filter(|b| b.feature == old.id).map(|b| b.name.clone()).collect();
        let left_out = r.state.pattern_left_out(old.id);
        let pinned = old.pattern_pins(&made, left_out, r.state.pattern_body_layout(old.id)).map_or(made, |(names, _)| names);
        if !pinned.is_empty() && pinned.len() != edited.body_names.len() {
            edited.body_names = pinned;
        }
    }
    edited.keep_pattern_names_with_sources(bodies);
}

/// The sheet metal changes a later feature drops, as (feature that made the change, feature that
/// drops it) over the results in history order: a sheet's mark (`SurfaceSheet::altered_by`) turns
/// on at the feature that made the change and off at the one that rebuilds the body from its sheet.
fn dropped_sheet_changes(results: &[solidcraft_doc::FeatureResult]) -> Vec<(u64, String)> {
    let mut marks: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut dropped = Vec::new();
    for r in results {
        for sheet in &r.state.surface_sheets {
            match (sheet.altered_by.is_some(), marks.contains_key(&sheet.body)) {
                (true, false) => {
                    marks.insert(sheet.body.clone(), r.id);
                }
                (false, true) => {
                    if let Some(made) = marks.remove(&sheet.body) {
                        dropped.push((made, r.name.clone()));
                    }
                }
                _ => {}
            }
        }
    }
    dropped
}

/// Whether a feature that is coming back (`back`) has a change a later sheet metal feature would
/// drop (#34081): its name and the dropping feature's. The whole history is built without the
/// timeline marker, so a marker rolled back before the later feature does not hide it. A sheet
/// records only the first change it cannot hold, so a change already lost by the design
/// (`back` aside) is taken out of the copy in turn, to show the next one.
fn unsuppressed_but_lost(s: &Session, back: &[u64]) -> Option<(String, String)> {
    if back.is_empty() || !s.doc.features.iter().any(|f| !f.suppressed && f.kind.is_sheet()) {
        return None;
    }
    let mut doc = (*s.doc).clone();
    doc.marker = None;
    let mut model = s.model.clone();
    model.keep(s.model.kept());
    for _ in 0..=doc.features.len() {
        model.evaluate(&doc);
        let dropped = dropped_sheet_changes(&model.results);
        if let Some((made, later)) = dropped.iter().find(|(made, _)| back.contains(made)) {
            let name = doc.feature(*made).map(|f| f.name.clone()).unwrap_or_default();
            return Some((name, later.clone()));
        }
        let mut more = false;
        for (made, _) in &dropped {
            if let Some(f) = doc.feature_mut(*made).filter(|f| !f.suppressed) {
                f.suppressed = true;
                more = true;
            }
        }
        if !more {
            return None;
        }
    }
    None
}

fn suppress(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.suppress";
    let groups = group_ids(s, p, false, cmd)?;
    let named = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    let mut ids = if groups.is_empty() || named("feature") || named("features") { feature_ids(s, p, cmd)? } else { Vec::new() };
    let contents = group_feature_ids(&s.doc, &groups);
    let more: Vec<u64> = s.doc.features.iter().map(|f| f.id).filter(|id| contents.contains(id) && !ids.contains(id)).collect();
    ids.extend(more);
    let joints = group_joint_ids(&s.doc, &groups);
    if ids.is_empty() && joints.is_empty() {
        return Err(bad(cmd, "the timeline folders hold no features or joints"));
    }
    let want = match bool_(p, "suppressed") {
        Some(b) => b,
        None if p.get("suppressed").is_some_and(|v| !v.is_null()) => return Err(bad(cmd, "`suppressed` must be true or false")),
        // Toggle: one feature flips; several are all suppressed unless all already are.
        None => {
            !(ids.iter().all(|id| s.doc.feature(*id).is_some_and(|f| f.suppressed))
                && joints.iter().all(|id| s.doc.assembly.joints.iter().any(|joint| joint.id == *id && joint.suppressed)))
        }
    };
    if want {
        s.pin_body_names();
    }
    let keep = if want { counted_names_from(s, &ids) } else { Vec::new() };
    // One command, so one undo step however many features it changes.
    let doc = s.doc_mut();
    for (id, made, left_out, layout) in &keep {
        if let Some(f) = doc.feature_mut(*id) {
            f.pin_body_names(made, left_out, layout.as_ref());
        }
    }
    let was_suppressed: Vec<u64> = ids.iter().copied().filter(|id| doc.feature(*id).is_some_and(|f| f.suppressed)).collect();
    for id in &ids {
        let f = doc.feature_mut(*id).ok_or_else(|| bad(cmd, format!("no feature {id}")))?;
        f.suppressed = want;
    }
    super::joints::suppress_joints(s.doc_mut(), &joints, want);
    if !want {
        let back: Vec<u64> = ids.iter().copied().filter(|id| was_suppressed.contains(id)).collect();
        if let Some((name, later)) = unsuppressed_but_lost(s, &back) {
            return Err(bad(
                cmd,
                format!(
                    "{later} rebuilds its body from the sheet metal features, which would lose what {name} changed (not supported yet): \
                     keep {name} suppressed, or suppress {later} too"
                ),
            ));
        }
    }
    let changed = match ids.as_slice() {
        [id] if groups.is_empty() && p.get("features").is_none_or(Value::is_null) => SuppressChanged::One { feature: *id, suppressed: want },
        _ if groups.is_empty() => SuppressChanged::Features { features: ids, suppressed: want },
        _ => SuppressChanged::Folders { features: ids, joints, groups, suppressed: want },
    };
    reply(cmd, TimelineSuppressResult { changed, failing: Vec::new(), warnings: Vec::new(), failing_joints: Vec::new(), param_warnings: Vec::new() })
}

/// Refuse a number in `set` that a design file cannot hold (more than [`solidcraft_doc::format::MAX_REAL`]
/// either way), naming the feature, the field and the number. A feature that is not built (behind
/// the history marker, or suppressed) takes such a number without ever meeting it, and the design
/// then saves but does not open again; a built one failed with a message that did not name the
/// number (`expected a string`, or the kernel's own text).
///
/// A field the feature stores as an integer (an id, a counter, an index) is never limited, as the
/// design file's own check leaves it: an integer in `set` where `before`, the feature as stored,
/// has an integer. An integer given for a coordinate or a size is a float once stored, and is checked.
/// A container nested deeper than a design file holds is refused rather than left unchecked.
fn refuse_numbers_beyond_the_file(set: &Value, before: Option<&Value>, feature: &str, path: &mut Vec<Step>, cmd: &str) -> Result<()> {
    const DEEPEST: usize = 32;
    match set {
        Value::Number(n) => {
            let stored_as_integer = matches!(before, Some(Value::Number(m)) if m.is_u64() || m.is_i64());
            if stored_as_integer && (n.is_u64() || n.is_i64()) {
                return Ok(());
            }
            if let Some(x) = n.as_f64().filter(|x| !x.is_finite() || x.abs() > solidcraft_doc::format::MAX_REAL) {
                return Err(bad(
                    cmd,
                    format!(
                        "{feature}: `{}` is {x:e}, past what a design file holds ({:e} either way); a design with it would not open again",
                        path_text(path),
                        solidcraft_doc::format::MAX_REAL
                    ),
                ));
            }
        }
        Value::Object(_) | Value::Array(_) if path.len() >= DEEPEST => {
            return Err(bad(cmd, format!("{feature}: `{}` nests deeper than a design file holds", path_text(path))));
        }
        Value::Object(o) => {
            for (k, v) in o {
                path.push(Step::Key(k.clone()));
                refuse_numbers_beyond_the_file(v, before.and_then(|b| b.get(k)), feature, path, cmd)?;
                path.pop();
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                path.push(Step::Index(i));
                refuse_numbers_beyond_the_file(v, before.and_then(|b| b.get(i)), feature, path, cmd)?;
                path.pop();
            }
        }
        _ => {}
    }
    Ok(())
}

fn merge(dst: &mut Value, src: &Value, depth: usize) {
    if depth > 16 {
        return;
    }
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                match d.get_mut(k) {
                    Some(slot) if slot.is_object() && v.is_object() => merge(slot, v, depth + 1),
                    _ => {
                        d.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (d, s) => *d = s.clone(),
    }
}

/// One step of a path into a feature's JSON definition.
#[derive(Clone)]
enum Step {
    Key(String),
    Index(usize),
}

fn path_text(path: &[Step]) -> String {
    let mut t = String::new();
    for s in path {
        match s {
            Step::Key(k) if t.is_empty() => t.push_str(k),
            Step::Key(k) => t.push_str(&format!(".{k}")),
            Step::Index(i) => t.push_str(&format!("[{i}]")),
        }
    }
    t
}

fn at_path<'a>(v: &'a Value, path: &[Step]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, s| match s {
        Step::Key(k) => v.get(k),
        Step::Index(i) => v.get(i),
    })
}

/// Does the stored feature read the field at `path` of `merged` (a feature's JSON with the edit
/// merged in)? serde skips a field it doesn't know whatever its value, but no field type takes a
/// flag, a text and nested lists alike.
fn reads_field(merged: &Value, path: &[Step]) -> bool {
    let Some((last, parent)) = path.split_last() else { return true };
    [json!(true), json!("\u{1}"), json!([[[]]])].into_iter().any(|probe| {
        let mut v = merged.clone();
        let slot = parent.iter().try_fold(&mut v, |v, s| match s {
            Step::Key(k) => v.get_mut(k),
            Step::Index(i) => v.get_mut(*i),
        });
        match (slot, last) {
            (Some(Value::Object(o)), Step::Key(k)) => {
                o.insert(k.clone(), probe);
            }
            (Some(Value::Array(a)), Step::Index(i)) => match a.get_mut(*i) {
                Some(x) => *x = probe,
                None => return false,
            },
            _ => return false,
        }
        serde_json::from_value::<Feature>(v).is_err()
    })
}

/// The first field of `set` that the feature's definition doesn't have. A field the definition
/// shows before or after the edit is known; one it leaves out (an unset option, a value at its
/// default) is known when the stored feature reads it. Setting an absent field to `null`
/// changes nothing either way and passes.
fn unknown_field(
    set: &Value,
    before: Option<&Value>,
    after: Option<&Value>,
    merged: &Value,
    path: &mut Vec<Step>,
    depth: usize,
) -> Option<Vec<Step>> {
    if depth > 16 {
        return None;
    }
    let check = |step: Step, v: &Value, path: &mut Vec<Step>| {
        let one = [step];
        let (b, a) = (before.and_then(|x| at_path(x, &one)), after.and_then(|x| at_path(x, &one)));
        let [step] = one;
        path.push(step);
        let found = if b.is_none() && a.is_none() && !v.is_null() && !reads_field(merged, path) {
            Some(path.clone())
        } else {
            unknown_field(v, b, a, merged, path, depth + 1)
        };
        path.pop();
        found
    };
    match set {
        Value::Object(o) => o.iter().find_map(|(k, v)| check(Step::Key(k.clone()), v, path)),
        Value::Array(items) => items.iter().enumerate().take(10_000).find_map(|(i, v)| check(Step::Index(i), v, path)),
        _ => None,
    }
}

/// "unknown field `offset`; ConstructionPlane has `plane.base.name`, `plane.distance`…": the
/// editable fields where it was given, as paths (each one timeline.edit's `set` takes as a key).
fn unknown_field_message(field: &[Step], def: &Value, kind: &FeatureKind) -> String {
    let type_name = kind.type_name();
    let heavy = heavy_fields(kind);
    let skip = |k: &str| NOT_EDITABLE.contains(&k) || heavy.iter().any(|(h, _)| *h == k);
    fn leaves(v: &Value, prefix: &str, skip: Option<&dyn Fn(&str) -> bool>, depth: usize, out: &mut Vec<String>) {
        match v {
            Value::Object(o) if depth < 4 && !o.is_empty() => {
                for (k, x) in o {
                    if skip.is_some_and(|skip| skip(k)) {
                        continue;
                    }
                    let at = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                    leaves(x, &at, None, depth + 1, out);
                }
            }
            _ if !prefix.is_empty() => out.push(format!("`{prefix}`")),
            _ => {}
        }
    }
    let parent = field.split_last().map(|(_, p)| p).unwrap_or_default();
    let mut known = Vec::new();
    if let Some(at) = at_path(def, parent) {
        let top: Option<&dyn Fn(&str) -> bool> = if parent.is_empty() { Some(&skip) } else { None };
        leaves(at, &path_text(parent), top, 0, &mut known);
    }
    const SHOWN: usize = 40;
    let more = known.len().saturating_sub(SHOWN);
    known.truncate(SHOWN);
    let mut list = known.join(", ");
    if more > 0 {
        list.push_str(&format!(" and {more} more"));
    }
    let field = path_text(field);
    if list.is_empty() {
        return format!("unknown field `{field}`; timeline.inspect lists {type_name}'s fields");
    }
    format!("unknown field `{field}`; {type_name} has {list} (timeline.inspect shows them with their values)")
}

/// Names the field in `set` that stopped the merged feature definition from deserializing, and
/// points to `timeline.redefine` for a creating command's input forms. `Feature` flattens the
/// internally tagged `FeatureKind`, so serde drops the field path on failure; probing `set`
/// against the already-valid `before` recovers it.
fn invalid_feature_message(before: &Value, set: &Value, err: &serde_json::Error) -> String {
    let mut path = Vec::new();
    let mut probes = 0;
    match locate_invalid_field(before, Some(before), set, &mut path, 0, &mut probes) {
        Some((field, field_err)) => format!(
            "invalid feature field `set.{}`: {field_err}; timeline.edit takes the stored definition form from timeline.inspect (use timeline.redefine for the creating command's input forms)",
            path_text(&field)
        ),
        None => format!("invalid feature: {err}"),
    }
}

/// `value`, given at `path` in `set`, with its numbers for expression fields as text. In the edit
/// itself a refused field beside them stops [`numbers_as_expressions`], so each field takes them by
/// itself here; else a plain `"diameter": 5` would be named instead of the refused one.
fn field_as_expressions(before: &Value, path: &[Step], value: &Value) -> Option<Value> {
    let mut set = value.clone();
    for step in path.iter().rev() {
        let Step::Key(k) = step else { return None };
        set = Value::Object([(k.clone(), set)].into_iter().collect());
    }
    at_path(&numbers_as_expressions(set, before), path).cloned()
}

/// Applies `value` at `path` inside a clone of `before` (merging objects as [`merge`] does) and
/// returns the deserialization error if `Feature` rejects it.
fn trial_feature_error(before: &Value, path: &[Step], value: &Value, probes: &mut usize) -> Option<serde_json::Error> {
    const MAX_PROBES: usize = 64;
    if *probes >= MAX_PROBES {
        return None;
    }
    *probes += 1;
    let read = field_as_expressions(before, path, value);
    let value = read.as_ref().unwrap_or(value);
    let mut trial = before.clone();
    let (last, parent) = path.split_last()?;
    let slot = at_path_mut(&mut trial, parent)?;
    let depth = path.len();
    match (slot, last) {
        (Value::Object(o), Step::Key(k)) => match o.get_mut(k) {
            Some(existing) if existing.is_object() && value.is_object() => merge(existing, value, depth),
            _ => {
                o.insert(k.clone(), value.clone());
            }
        },
        (Value::Array(a), Step::Index(i)) => {
            let existing = a.get_mut(*i)?;
            if existing.is_object() && value.is_object() {
                merge(existing, value, depth);
            } else {
                *existing = value.clone();
            }
        }
        _ => return None,
    }
    serde_json::from_value::<Feature>(trial).err()
}

fn locate_invalid_field(
    base_before: &Value,
    before_node: Option<&Value>,
    patch_node: &Value,
    path: &mut Vec<Step>,
    depth: usize,
    probes: &mut usize,
) -> Option<(Vec<Step>, serde_json::Error)> {
    if depth > 16 {
        return None;
    }
    match (before_node, patch_node) {
        (Some(Value::Object(b)), Value::Object(p)) => {
            // An object switching a tagged enum variant must be validated as a whole rather than
            // field by field against the previous variant.
            if depth > 0 && ["type", "kind"].iter().any(|tag| p.get(*tag).is_some_and(|val| b.get(*tag) != Some(val))) {
                return None;
            }
            for (k, v) in p {
                path.push(Step::Key(k.clone()));
                if let Some(err) = trial_feature_error(base_before, path, v, probes) {
                    let found = locate_invalid_field(base_before, b.get(k), v, path, depth + 1, probes).unwrap_or_else(|| (path.clone(), err));
                    path.pop();
                    return Some(found);
                }
                path.pop();
            }
            None
        }
        (Some(Value::Array(b)), Value::Array(p)) if b.len() == p.len() => {
            for (i, v) in p.iter().enumerate() {
                path.push(Step::Index(i));
                if let Some(err) = trial_feature_error(base_before, path, v, probes) {
                    let found = locate_invalid_field(base_before, b.get(i), v, path, depth + 1, probes).unwrap_or_else(|| (path.clone(), err));
                    path.pop();
                    return Some(found);
                }
                path.pop();
            }
            None
        }
        _ => None,
    }
}

/// `set` with dotted keys (`"plane.distance"`, as timeline.edit's unknown-field message lists the
/// fields) expanded into the nested form (`{"plane": {"distance": …}}`), merged with any nested
/// form given next to them. A key the definition itself has at that level stays as it is. A field
/// given twice (`plane.distance` and `plane: {distance}`) is refused.
fn expand_dotted(set: &Value, def: Option<&Value>, cmd: &str, depth: usize) -> Result<Value> {
    if depth > 16 {
        return Ok(set.clone());
    }
    match set {
        Value::Object(o) => {
            let mut nested = serde_json::Map::new();
            for (k, v) in o {
                let parts: Vec<&str> = k.split('.').collect();
                let literal = parts.len() == 1 || parts.len() > 16 || parts.iter().any(|x| x.is_empty()) || def.and_then(|d| d.get(k)).is_some();
                let parts = if literal { vec![k.as_str()] } else { parts };
                insert_field(&mut nested, &parts, v.clone(), k, cmd)?;
            }
            let mut out = serde_json::Map::new();
            for (k, v) in nested {
                let d = def.and_then(|d| d.get(&k));
                out.insert(k, expand_dotted(&v, d, cmd, depth + 1)?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .map(|(i, v)| expand_dotted(v, def.and_then(|d| d.get(i)), cmd, depth + 1))
            .collect::<Result<Vec<_>>>()
            .map(Value::Array),
        _ => Ok(set.clone()),
    }
}

/// Put `v` at `parts` in `out`, creating the objects on the way; `key` is the field as given.
fn insert_field(out: &mut serde_json::Map<String, Value>, parts: &[&str], v: Value, key: &str, cmd: &str) -> Result<()> {
    let twice = || bad(cmd, format!("`{key}` is given twice (as a dotted key and in the nested form)"));
    let Some((last, parents)) = parts.split_last() else { return Ok(()) };
    let mut at = out;
    for part in parents {
        let slot = at.entry(part.to_string()).or_insert_with(|| Value::Object(serde_json::Map::new()));
        at = slot.as_object_mut().ok_or_else(twice)?;
    }
    match (at.get_mut(*last), v) {
        (None, v) => {
            at.insert(last.to_string(), v);
        }
        (Some(Value::Object(slot)), Value::Object(more)) => {
            for (k, x) in more {
                insert_field(slot, &[k.as_str()], x, key, cmd)?;
            }
        }
        (Some(_), _) => return Err(twice()),
    }
    Ok(())
}

fn at_path_mut<'a>(v: &'a mut Value, path: &[Step]) -> Option<&'a mut Value> {
    path.iter().try_fold(v, |v, s| match s {
        Step::Key(k) => v.get_mut(k),
        Step::Index(i) => v.get_mut(*i),
    })
}

/// Paths of the finite numbers in `set` where the definition (`before`) has no number.
fn number_leaves(set: &Value, before: &Value, path: &mut Vec<Step>, out: &mut Vec<Vec<Step>>, depth: usize) {
    if depth > 16 || out.len() >= 1_000 {
        return;
    }
    match set {
        Value::Object(o) => {
            for (k, v) in o {
                path.push(Step::Key(k.clone()));
                number_leaves(v, before, path, out, depth + 1);
                path.pop();
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate().take(10_000) {
                path.push(Step::Index(i));
                number_leaves(v, before, path, out, depth + 1);
                path.pop();
            }
        }
        Value::Number(n) if crate::params::number_text(n).is_some() && !matches!(at_path(before, path), Some(Value::Number(_))) => {
            out.push(path.clone());
        }
        _ => {}
    }
}

/// Finite numbers given for expression fields become the expression's text (`8` → `"8"`, mm or
/// degrees by context), as the feature commands take them (`params::expr`). Which fields are
/// expressions is what the feature's own walk says: each number is put in as a marker text, and
/// the markers the feature then shows among its expressions are expression fields. Numbers
/// anywhere else stay numbers.
fn numbers_as_expressions(mut set: Value, before: &Value) -> Value {
    let mut found = Vec::new();
    number_leaves(&set, before, &mut Vec::new(), &mut found, 0);
    if found.is_empty() {
        return set;
    }
    let marker = |i: usize| format!("\u{1}number {i}");
    // The markers among the feature's expressions with the numbers at `which` marked, or None
    // when the feature doesn't read that way.
    let expressions = |which: &[usize]| -> Option<std::collections::BTreeSet<String>> {
        let mut marked = set.clone();
        for &i in which {
            if let Some(slot) = found.get(i).and_then(|path| at_path_mut(&mut marked, path)) {
                *slot = Value::String(marker(i));
            }
        }
        let mut v = before.clone();
        merge(&mut v, &marked, 0);
        let f: Feature = serde_json::from_value(v).ok()?;
        Some(f.kind.expressions().into_iter().filter(|e| e.starts_with('\u{1}')).map(str::to_string).collect())
    };
    let all: Vec<usize> = (0..found.len()).collect();
    let hits: Vec<usize> = match expressions(&all) {
        Some(e) => all.into_iter().filter(|i| e.contains(&marker(*i))).collect(),
        // Some of them are numbers after all: one at a time.
        None => all.into_iter().take(64).filter(|i| expressions(&[*i]).is_some_and(|e| e.contains(&marker(*i)))).collect(),
    };
    for i in hits {
        if let Some(slot) = found.get(i).and_then(|path| at_path_mut(&mut set, path))
            && let Value::Number(n) = slot
            && let Some(text) = crate::params::number_text(n)
        {
            *slot = Value::String(text);
        }
    }
    set
}

/// The stored form of a curve pick given without its `type`, as it is copied from
/// timeline.inspect or the design file (`{"loops": [["c1", "c2"]], "sides": [...], "holes": [...], "beside": [...]}`):
/// the type its loops spell, `curves` for loops of curve ids and `sided_curves` for loops of `{curve, side}`.
/// `None` for anything else, which is read as the feature commands read it.
fn untyped_stored_profiles(pv: &Value) -> Option<&'static str> {
    let o = pv.as_object()?;
    if o.contains_key("type") || o.keys().any(|k| !matches!(k.as_str(), "loops" | "sides" | "holes" | "beside")) {
        return None;
    }
    let loops = o.get("loops")?.as_array().filter(|loops| !loops.is_empty() && loops.iter().all(Value::is_array))?;
    let mut entries = loops.iter().filter_map(Value::as_array).flatten();
    if entries.clone().all(Value::is_string) {
        Some("curves")
    } else if !["sides", "holes", "beside"].iter().any(|k| o.contains_key(*k)) && entries.all(Value::is_object) {
        Some("sided_curves")
    } else {
        None
    }
}

/// `profiles` (also a loft section's) given as the feature commands take it (`"all"`,
/// `[index]`, `[{curves}]`, `[{point}]`...) becomes the stored form; the stored form passes, also
/// a curve pick copied without its `type` ([`untyped_stored_profiles`]). A
/// list that mixes forms is read with its sketch (the one `set` gives, else the feature's), as the
/// feature commands read it, and becomes a mixed selection of its entries ([`solidcraft_doc::ProfileSel::Mixed`]).
fn command_profiles(s: &mut Session, set: &Value, before: &Value, cmd: &str) -> Result<Value> {
    fn conv(s: &mut Session, v: &mut Value, before: Option<&Value>, cmd: &str) -> Result<()> {
        if let Some(kind) = v.get("profiles").and_then(untyped_stored_profiles)
            && let Some(pv) = v.get_mut("profiles").and_then(Value::as_object_mut)
        {
            let mut typed = pv.clone();
            typed.insert("type".into(), json!(kind));
            if serde_json::from_value::<solidcraft_doc::ProfileSel>(Value::Object(typed.clone())).is_ok() {
                *pv = typed;
            }
        }
        let Some(pv) = v.get("profiles").filter(|x| x.get("type").is_none()) else { return Ok(()) };
        let given = json!({"profiles": pv});
        let sel = match super::features::profiles(&given, cmd) {
            Ok(sel) => sel,
            Err(e) => {
                if super::features::mixed_picks(pv, cmd)?.is_none() {
                    // An object here is none the feature commands take; the stored form passes too.
                    return Err(match e {
                        EngineError::BadParams { msg, .. } if pv.is_object() && pv.get("offset_boundaries").is_none() => bad(
                            cmd,
                            format!(
                                r#"{msg}, or a stored selection as timeline.inspect shows it, such as `{{"type": "curves", "loops": [["c1"]]}}`"#
                            ),
                        ),
                        e => e,
                    });
                }
                let sketch = match v.get("sketch").or_else(|| before.and_then(|b| b.get("sketch"))) {
                    Some(sk) => super::features::sketch_id(s, Some(sk), cmd, "sketch")?,
                    None => return Err(bad(cmd, "a `profiles` list that mixes index, point and curve picks needs the feature's sketch")),
                };
                // The regions are read from the model as it is, with every edit before this one.
                s.flush_deferred_edits_checked()?;
                super::features::sketch_profiles(s, &given, sketch, cmd)?
            }
        };
        let sv = serde_json::to_value(sel).map_err(|e| EngineError::Other(e.to_string()))?;
        if let Some(o) = v.as_object_mut() {
            o.insert("profiles".into(), sv);
        }
        Ok(())
    }
    let mut set = set.clone();
    conv(s, &mut set, Some(before), cmd)?;
    if let Some(secs) = set.get_mut("sections").and_then(Value::as_array_mut) {
        for (k, sec) in secs.iter_mut().take(10_000).enumerate() {
            conv(s, sec, before.get("sections").and_then(|b| b.get(k)), cmd)?;
        }
    }
    Ok(set)
}

/// Fields of a stored feature left out of its definition: bookkeeping timeline.edit recomputes, and
/// the name and suppression, which timeline.rename and timeline.suppress change.
const NOT_EDITABLE: &[&str] =
    &["id", "type", "name", "suppressed", "param_names", "edge_refs", "edge_names", "face_names", "sheet_walls", "added_by_open"];

/// A construction reference given in part (`{"name": "B"}`, from `axis.name`) takes the `type` of
/// the stored one at the same place, so [`resolve_feature_names`] reads its name (#28953).
fn typed_like(set: &mut Value, stored: &Value, depth: usize) {
    if depth > 64 {
        return;
    }
    let (Value::Object(o), Value::Object(stored)) = (set, stored) else { return };
    if !o.contains_key("type")
        && o.get("name").is_some_and(Value::is_string)
        && let Some(kind) = stored.get("type").and_then(Value::as_str).filter(|k| matches!(*k, "construction" | "axis" | "construct_point"))
    {
        o.insert("type".into(), json!(kind));
    }
    for (key, x) in o.iter_mut() {
        if let Some(y) = stored.get(key) {
            typed_like(x, y, depth + 1);
        }
    }
}

/// timeline.edit keeps accepting names for pattern and mirror seeds and for construction planes,
/// axes and points (#1134, #28953): each name in the merged definition resolves to the feature's
/// id, refused when it finds no feature, as the commands that take names refuse it.
fn resolve_feature_names(v: &mut Value, doc: &solidcraft_doc::Document, component: u64, cmd: &str) -> Result<()> {
    match v {
        Value::Object(o) => {
            // A construction plane or axis (`construction`), or a construction axis or point a
            // construction feature is built from, by its name. An axis called X, Y or Z, or a
            // datum key, is an origin axis, as the commands read it.
            let origin = |name: &str| {
                matches!(name.to_ascii_uppercase().as_str(), "X" | "Y" | "Z") || solidcraft_doc::construct::DatumRef::parse_key(name).is_some()
            };
            let wanted: Option<fn(&FeatureKind) -> bool> = match o.get("type").and_then(Value::as_str) {
                Some("construction") => Some(|k| matches!(k, FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionAxis { .. })),
                Some("axis") => Some(|k| matches!(k, FeatureKind::ConstructionAxis { .. })),
                Some("construct_point") => Some(|k| matches!(k, FeatureKind::ConstructionPoint { .. })),
                _ => None,
            };
            if let Some(wanted) = wanted {
                if let Some(name) = o.get("name").and_then(Value::as_str).filter(|name| !origin(name)) {
                    let found = doc.find_one_feature_in(name, Some(component), |f| wanted(&f.kind)).map_err(|ids| {
                        let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                        bad(cmd, format!("several construction features are called `{name}` (ids {ids}): give its id"))
                    })?;
                    if let Some(f) = found {
                        let id = f.id;
                        o.remove("name");
                        o.insert("feature".into(), json!(id));
                    }
                }
                return Ok(());
            }
            if matches!(o.get("type").and_then(Value::as_str), Some("rectangular" | "circular" | "path"))
                && let Some(skip) = o.get("skip")
            {
                crate::params::pattern_skip(skip).map_err(|why| bad(cmd, why))?;
            }
            if let Some(skips) = o.get_mut("skip_members") {
                let _ = crate::params::pattern_skip_members(skips).map_err(|why| bad(cmd, why))?;
                if let Some(entries) = skips.as_array_mut() {
                    for item in entries {
                        if let Some(name) = item.get(1).and_then(Value::as_str) {
                            let id = doc.seed_feature_in(name, component).map_err(|e| bad(cmd, e.to_string()))?.id;
                            item[1] = json!(id);
                        }
                    }
                }
            }
            for (_, x) in o.iter_mut() {
                resolve_feature_names(x, doc, component, cmd)?;
            }
            if let Some(Value::Array(seeds)) = o.get_mut("features") {
                for s in seeds.iter_mut() {
                    if let Value::String(name) = s {
                        let name = name.clone();
                        let id = doc.seed_feature_in(&name, component).map_err(|e| bad(cmd, e.to_string()))?;
                        *s = json!(id.id);
                    }
                }
            }
            Ok(())
        }
        Value::Array(a) => a.iter_mut().try_for_each(|x| resolve_feature_names(x, doc, component, cmd)),
        _ => Ok(()),
    }
}

/// Payloads and source fields that timeline.edit cannot change, left out of a feature's
/// definition: (field, what it holds).
fn heavy_fields(kind: &FeatureKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        FeatureKind::Sketch { .. } => &[("sketch", "the sketch geometry (sketch.inspect; edit it with the sketch commands)")],
        FeatureKind::Import { .. } => &[
            ("step", "the imported STEP text"),
            ("components", "the imported product tree"),
            ("body_index", "the selected STEP body (choose it when importing)"),
            ("records", "the imported B-rep records (a linked design's bodies)"),
            ("link_faces", "the names a linked design gives its bodies' faces, by body (Update Links keeps them)"),
            ("link_face_numbers", "the numbers a linked file's faces go by, by body (Update Links keeps them)"),
            ("link_threads", "the cosmetic threads carried with a linked design's bodies"),
        ],
        FeatureKind::MeshImport { .. } => &[("meshes", "the imported meshes")],
        _ => &[],
    }
}

/// The report a feature keeps of its last build, as `timeline.inspect`'s `report`; `None` for
/// kinds that keep none.
fn feature_report(s: &Session, kind: &FeatureKind, id: u64) -> Option<Value> {
    match kind {
        FeatureKind::LivingHinge { .. } => super::living_hinge::report(s, id).map(Value::Object),
        _ => None,
    }
}

fn inspect_feature(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.inspect";
    if let Some(features) = p.get("features") {
        if p.get("feature").is_some() || p.get("group").is_some() {
            return Err(bad(cmd, INSPECT_FEATURES_ALONE));
        }
        let features = InspectFeatures::read(features).map_err(|e| bad(cmd, e))?;
        return reply(cmd, TimelineInspectResult { inspected: inspect_features(s, &features)?, param_warnings: Vec::new() });
    }
    if p.get("group").is_some() {
        let id = timeline_group_id(s, p, cmd)?;
        let group = s.doc.timeline_groups.iter().find(|group| group.id == id).ok_or_else(|| bad(cmd, "folder"))?;
        let inspected = Inspected::Group {
            group: id,
            name: group.name.clone(),
            parent: group.parent,
            features: group.features.clone(),
            joints: group.joints.clone(),
        };
        return reply(cmd, TimelineInspectResult { inspected, param_warnings: Vec::new() });
    }
    let id = feature_id(s, p.get("feature"), cmd)?;
    let i = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "feature"))?;
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let info = feature_info(s, &s.doc.features[i], i >= marker)?;
    reply(cmd, TimelineInspectResult { inspected: Inspected::Feature(Box::new(info)), param_warnings: Vec::new() })
}

/// `timeline.inspect {features}`: each feature asked for as the read of one gives it, with its
/// component, and the design's revision, all from the design as it is now. An id that names no
/// feature goes to `missing`. Each feature's place in the timeline is looked up once.
fn inspect_features(s: &mut Session, features: &InspectFeatures) -> Result<Inspected> {
    let revision = s.design_revision();
    let s = &*s;
    let in_order = s.doc.features.iter().enumerate();
    let (found, missing): (Vec<(usize, &Feature)>, Vec<u64>) = match features {
        InspectFeatures::All => (in_order.collect(), Vec::new()),
        InspectFeatures::Ids(ids) => {
            let by_id: std::collections::HashMap<u64, (usize, &Feature)> = in_order.map(|(i, f)| (f.id, (i, f))).collect();
            let mut seen = std::collections::HashSet::new();
            let (mut found, mut missing) = (Vec::new(), Vec::new());
            for &id in ids.iter().filter(|id| seen.insert(**id)) {
                match by_id.get(&id) {
                    Some(&at) => found.push(at),
                    None => missing.push(id),
                }
            }
            (found, missing)
        }
    };
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let features = found
        .into_iter()
        .map(|(i, f)| Ok(ListedFeature { info: feature_info(s, f, i >= marker)?, component: f.component }))
        .collect::<Result<_>>()?;
    Ok(Inspected::Features { document_id: s.document_id.clone(), revision, features, missing })
}

/// Empties the payloads of `kind` that [`heavy_fields`] leaves out for their size, so that a
/// definition is serialised without them instead of serialised and then cut (#31216): a
/// sketch's geometry, an import's STEP text, product tree and B-rep records, and imported meshes.
/// Returns the fields it emptied that held something, so that `omitted` still names them when
/// the emptied field is no longer serialised at all.
fn empty_payloads(kind: &mut FeatureKind) -> Vec<&'static str> {
    let mut emptied = Vec::new();
    match kind {
        FeatureKind::Sketch { sketch, .. } => {
            *sketch = Default::default();
            emptied.push("sketch");
        }
        FeatureKind::Import { step, components, records, .. } => {
            *step = Arc::from("");
            emptied.push("step");
            if !std::mem::take(components).is_empty() {
                emptied.push("components");
            }
            if records.take().is_some() {
                emptied.push("records");
            }
        }
        FeatureKind::MeshImport { meshes, .. } => {
            meshes.clear();
            emptied.push("meshes");
        }
        _ => {}
    }
    emptied
}

/// One feature as `timeline.inspect` describes it: the same for the read of one feature and for
/// the read of a list. `rolled_back`: whether the feature is at or after the history marker.
fn feature_info(s: &Session, f: &Feature, rolled_back: bool) -> Result<FeatureInfo> {
    // A copy is made only of a feature with payloads, whose shared parts (STEP text, records,
    // meshes) it does not copy.
    let light = (!heavy_fields(&f.kind).is_empty()).then(|| {
        let mut light = f.clone();
        let mut emptied = empty_payloads(&mut light.kind);
        // A linked design's face names and threads grow with its faces: tens of thousands of
        // names for a few bodies.
        if matches!(f.kind, FeatureKind::Import { .. }) {
            if !std::mem::take(&mut light.link_faces).is_empty() {
                emptied.push("link_faces");
            }
            if !std::mem::take(&mut light.link_face_numbers).is_empty() {
                emptied.push("link_face_numbers");
            }
            if !std::mem::take(&mut light.link_threads).is_empty() {
                emptied.push("link_threads");
            }
        }
        (light, emptied)
    });
    let emptied = light.as_ref().map_or(&[][..], |(_, emptied)| emptied.as_slice());
    let mut def = serde_json::to_value(light.as_ref().map_or(f, |(light, _)| light)).map_err(|e| EngineError::Other(e.to_string()))?;
    let mut omitted = Vec::new();
    let mut pick_names = PickNames::default();
    if let Some(o) = def.as_object_mut() {
        // The names the feature follows its picks by leave the definition for `pick_names`, as
        // serialised: what the design file stores and the exported script writes. An empty list
        // is not serialised, so it gives no key.
        pick_names.edge_names = o.remove("edge_names");
        pick_names.edge_refs = o.remove("edge_refs");
        pick_names.face_names = o.remove("face_names");
        for k in NOT_EDITABLE {
            o.remove(*k);
        }
        for (k, why) in heavy_fields(&f.kind) {
            if o.remove(*k).is_some() || emptied.contains(k) {
                omitted.push(OmittedField { field: k.to_string(), what: why.to_string() });
            }
        }
        // The design file leaves out `tangent_chain` at its default; the read gives it always.
        if let FeatureKind::Fillet { tangent_chain, .. } | FeatureKind::Chamfer { tangent_chain, .. } = &f.kind {
            o.insert("tangent_chain".into(), json!(*tangent_chain));
        }
    }
    let has_pick_names = pick_names.edge_names.is_some() || pick_names.edge_refs.is_some() || pick_names.face_names.is_some();
    let inputs: Vec<FeatureInput> = f
        .kind
        .inputs()
        .into_iter()
        .enumerate()
        .map(|(i, (label, e, k))| FeatureInput {
            label: label.to_string(),
            param: f.param_names.get(i).filter(|n| !n.is_empty()).cloned(),
            expression: e,
            unit: k.default_unit().to_string(),
        })
        .collect();
    let r = s.model.result(f.id);
    // What the feature did to the bodies, from the model just before it and just after it. A
    // feature that built nothing (rolled back, suppressed, failed) gives none. The bodies are
    // compared by content: on a reopened design the two states can come from different builds.
    let changes = r
        .filter(|r| !rolled_back && !f.suppressed && !r.skipped && r.error.is_none())
        .map(|r| Session::body_changes_read(f.id, &s.model.state_before(f.id), &r.state));
    let (created_bodies, changed_bodies, removed_bodies) = match changes {
        Some(c) => (Some(c.created), Some(c.changed), Some(c.removed)),
        None => (None, None, None),
    };
    // A hole that follows parameters or a sketch point is drilled where they put it now; its
    // stored `position` is the point it was made at.
    let position_now = s.doc.hole_position_now(&s.model.state(), f).map(|p| [p.x, p.y, p.z]);
    Ok(FeatureInfo {
        id: f.id,
        name: f.name.clone(),
        kind: f.kind.kind_key().to_string(),
        type_name: f.kind.type_name().to_string(),
        suppressed: f.suppressed,
        rolled_back,
        design_units: s.doc.units.clone(),
        definition: def,
        position_now,
        pick_names: has_pick_names.then_some(pick_names),
        omitted,
        inputs,
        error: r.and_then(|r| r.error.clone()),
        error_code: r.and_then(|r| r.error_code.as_ref()).map(Into::into),
        warning: r.and_then(|r| r.warning.clone()),
        note: r.and_then(|r| r.info_note(&s.doc)),
        notice: super::features::kept_separate_notice(s, f.id),
        report: feature_report(s, &f.kind, f.id),
        created_bodies,
        changed_bodies,
        removed_bodies,
    })
}

/// `direction: null` on a hole feature (#24113) clears its direction, back to its face's normal: the
/// key leaves `set` (the edit sets the direction itself once the hole's position is known) and the
/// answer says so. A hole at sketch points drills square to its sketch and has no direction to clear.
/// On any other feature `null` stays in `set` and is merged as it always was (a field the
/// feature has takes it or refuses it; one it hasn't is ignored).
fn take_cleared_hole_direction(mut set: Value, kind: &FeatureKind, cmd: &str) -> Result<(Value, bool)> {
    if !set.get("direction").is_some_and(Value::is_null) {
        return Ok((set, false));
    }
    match kind {
        FeatureKind::Hole { points: Some(_), .. } => Err(bad(
            cmd,
            "`direction: null`: a hole at sketch points (a single one too) keeps the direction it was given or the sketch's normal: there is no face direction to go back to",
        )),
        FeatureKind::Hole { .. } => {
            if let Some(o) = set.as_object_mut() {
                o.remove("direction");
            }
            Ok((set, true))
        }
        _ => Ok((set, false)),
    }
}

/// A clearance hole's `clearance` records the bolt it was sized for (#17948): an edit of it alone
/// would leave the hole and its recess at the old bolt's sizes. A new bolt goes through
/// `timeline.redefine`, which sizes them again; `timeline.edit` changes the hole's own numbers, and
/// `clearance: null` takes the record away (as a thread given to the hole does).
fn refuse_hole_clearance_edit(set: &Value, kind: &FeatureKind, cmd: &str) -> Result<()> {
    if matches!(kind, FeatureKind::Hole { .. }) && set.get("clearance").is_some_and(|c| !c.is_null()) {
        return Err(bad(
            cmd,
            "`clearance` is the bolt the hole was sized for: give a new size with `timeline.redefine` (`solid.hole`'s `clearance`, `fit` and `head`), which sizes the hole and its recess again; `timeline.edit` changes the hole's `diameter` and `hole` sizes",
        ));
    }
    Ok(())
}

/// A hole's sizes given by `timeline.edit` (#36051), as `solid.hole` reads them: a size given is
/// the hole's own, even at the text it had, so a diameter or a recess diameter given no longer
/// follows the bolt or grows with the allowance ([`solidcraft_doc::HoleClearance`]). A hole that
/// stops following its bolt parameter (`clearance: null`, a `thread` given) keeps the size it has
/// now, without its allowance; refused while the parameter comes to no size ISO 273 has, unless a
/// thread gives the drill. A blank allowance is none. An allowance is refused on a modelled thread,
/// as `solid.hole` refuses it.
fn hole_edit_sizes(s: &Session, set: &Value, f: &Feature, nf: &mut Feature, cmd: &str) -> Result<()> {
    if !matches!(f.kind, FeatureKind::Hole { .. }) {
        return Ok(());
    }
    let given = |seat: &str| set.get(seat).is_some_and(|h| h.get("cb_diameter").is_some() || h.get("cs_diameter").is_some());
    let (follows, drill_from_thread) =
        (solidcraft_doc::hole_bolt_follows(f), matches!(nf.kind, FeatureKind::Hole { thread: Some(_), auto_thread_diameter: true, .. }));
    let FeatureKind::Hole { clearance, diameter, allowance, thread, modeled, .. } = &mut nf.kind else { return Ok(()) };
    if let Some(bolt) = clearance.as_mut() {
        if set.get("diameter").is_some() {
            bolt.table_diameter = None;
        }
        if given("hole") {
            bolt.head_diameter = None;
        }
        if given("far") {
            bolt.far_head_diameter = None;
        }
    }
    if follows && set.get("diameter").is_none() && !drill_from_thread && (clearance.is_none() || thread.is_some()) {
        *diameter = s.doc.hole_nominal(f).map_err(|e| bad(cmd, e.to_string()))?;
    }
    if set.get("allowance").and_then(Value::as_str).is_some_and(|t| t.trim().is_empty()) {
        *allowance = None;
    }
    if allowance.is_some() && thread.is_some() && *modeled {
        return Err(bad(cmd, solidcraft_doc::HOLE_ALLOWANCE_MODELLED));
    }
    Ok(())
}

/// A chamfer's second size is a `distance2` or an `angle`, as `solid.chamfer` takes it. The edit
/// is read as it will stand: what it gives, or else what the chamfer has. Both would build the
/// distance and drop the angle without a word, so it is refused; `null` takes the other away.
fn refuse_chamfer_both_second_sizes(set: &Value, before: &Value, kind: &FeatureKind, cmd: &str) -> Result<()> {
    if !matches!(kind, FeatureKind::Chamfer { .. }) {
        return Ok(());
    }
    let stands = |key: &str| set.get(key).or_else(|| before.get(key)).is_some_and(|v| !v.is_null());
    if stands("distance2") && stands("angle") {
        return Err(bad(
            cmd,
            "a chamfer has a second `distance2` or an `angle`, not both: to change from one to the other, give the old one as null (`distance2: null` with the new `angle`)",
        ));
    }
    Ok(())
}

/// A hole made with length expressions keeps them in `at`; its `position` is the point they
/// evaluate to. `solid.hole` calls both `position`, so an expression given as `position` here goes
/// to `at`, where it is read and followed (#19632). Numbers alone stay in `position`.
fn hole_position_expressions(mut set: Value, kind: &FeatureKind) -> Value {
    if !matches!(kind, FeatureKind::Hole { .. }) {
        return set;
    }
    let Some(o) = set.as_object_mut() else { return set };
    if !o.contains_key("at")
        && o.get("position").and_then(Value::as_array).is_some_and(|a| a.iter().any(Value::is_string))
        && let Some(position) = o.remove("position")
    {
        o.insert("at".into(), position);
    }
    set
}

/// A box placed by its centre stores that point in `corner` with `centred: true`. `solid.box`
/// calls it `center`, so `timeline.edit` accepts `center` (or `centre`) directly, and refuses an
/// ambiguous `corner` edit on a centred box unless `centred: false` is passed alongside (#32654).
fn box_center_field(mut set: Value, kind: &FeatureKind, cmd: &str) -> Result<Value> {
    let FeatureKind::Box { centred: stored_centred, .. } = *kind else {
        return Ok(set);
    };
    let Some(o) = set.as_object_mut() else {
        return Ok(set);
    };
    if o.contains_key("center") && o.contains_key("centre") {
        return Err(bad(cmd, "BoxFeature: give `center` or `centre`, not both"));
    }
    let center = o.remove("center").or_else(|| o.remove("centre"));
    let has_corner = o.contains_key("corner");
    let explicit_centred = match o.get("centred") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "BoxFeature: `centred` must be true or false")),
    };
    if let Some(center) = center {
        if has_corner {
            return Err(bad(cmd, "BoxFeature: give either `center` or `corner`, not both"));
        }
        if explicit_centred == Some(false) {
            return Err(bad(cmd, "BoxFeature: `center` cannot be used with `centred: false`; pass `corner` instead"));
        }
        let center = match center {
            Value::Object(map) if map.len() == 3 && map.contains_key("x") && map.contains_key("y") && map.contains_key("z") => {
                json!([map["x"], map["y"], map["z"]])
            }
            other => other,
        };
        o.insert("corner".into(), center);
        o.insert("centred".into(), json!(true));
    } else if has_corner && explicit_centred.unwrap_or(stored_centred) {
        return Err(bad(
            cmd,
            "BoxFeature is centred (`centred: true`), so its anchor is its centre rather than a corner: pass `center` to move the centre, or pass `corner` with `centred: false` to switch to a corner-anchored box",
        ));
    }
    Ok(set)
}

/// An edit (`timeline.edit` or `timeline.redefine`) keeps what a feature was made from: a Rotate
/// step changes its angle, never which member it turns, and an Import keeps the STEP body it
/// selected.
fn keeps_source(old: &FeatureKind, new: &FeatureKind, cmd: &str) -> Result<()> {
    match (old, new) {
        (FeatureKind::FrameMemberTurn { member: before, .. }, FeatureKind::FrameMemberTurn { member: after, .. }) if before != after => {
            Err(bad(cmd, "A Rotate step keeps its member"))
        }
        (FeatureKind::Import { body_index: before, .. }, FeatureKind::Import { body_index: after, .. }) if before != after => {
            Err(bad(cmd, "An Import keeps its `body_index`. Import the STEP file again to choose another body"))
        }
        _ => Ok(()),
    }
}

/// Refuse an edit that resolves geometric picks against `s.model.state_before(id)` when active
/// features before `id` sit past the history marker: `state_before` would return the earlier
/// marker geometry and silently attach the picks to unrelated edges or faces.
fn picks_past_marker(cmd: &str, name: &str, what: &str) -> EngineError {
    bad(
        cmd,
        format!(
            "{name} is past the history marker: its {what} cannot be resolved while earlier features are rolled back; move the marker to just before {name} (or past it) first"
        ),
    )
}

/// A copy of the design with the history marker just before the feature `id`, where it is further
/// back: what `id` is made on can be read there. `None` where the design itself has it.
pub(crate) fn built_to(s: &Session, id: u64) -> Option<Session> {
    let at = s.doc.feature_index(id)?;
    if s.doc.marker.is_none_or(|marker| marker >= at) {
        return None;
    }
    let mut built = s.scratch();
    built.doc_mut().marker = Some(at);
    built.refresh();
    Some(built)
}

/// How many pieces each cut that split a body made, by feature id.
fn split_pieces(s: &Session) -> BTreeMap<u64, usize> {
    s.model.results.iter().filter_map(|r| Some((r.id, r.cut_split_pieces()?))).collect()
}

/// What the cuts say that split a body, or split one into more pieces than `before`
/// ([`split_pieces`]), each after its feature's name (#36378). `None` when there are none.
fn new_splits_note(s: &Session, before: &BTreeMap<u64, usize>) -> Option<String> {
    let more = |r: &&solidcraft_doc::FeatureResult| r.cut_split_pieces().is_some_and(|n| before.get(&r.id).is_none_or(|had| n > *had));
    let notes: Vec<String> = s.model.results.iter().filter(more).filter_map(|r| Some(format!("{}: {}", r.name, r.cut_split_note()?))).collect();
    (!notes.is_empty()).then(|| notes.join("; "))
}

fn is_construction(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. })
}

/// Whether the construction plane, axis or point `from` is built on the feature `on`, directly or
/// through other construction geometry.
fn is_built_on(doc: &solidcraft_doc::Document, from: u64, on: u64) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    let mut next = vec![from];
    while let Some(at) = next.pop() {
        let Some(f) = doc.feature(at).filter(|f| is_construction(&f.kind)) else { continue };
        for used in f.kind.referenced_features() {
            if used == on {
                return true;
            }
            if seen.insert(used) {
                next.push(used);
            }
        }
    }
    false
}

/// The construction plane, axis or point built on the feature `on` that `params` names, if any.
fn named_built_on(doc: &solidcraft_doc::Document, params: &Value, on: u64) -> Option<String> {
    let mut next = vec![params];
    while let Some(value) = next.pop() {
        match value {
            Value::String(text) if !["X", "Y", "Z"].contains(&text.as_str()) => {
                let named = doc.features.iter().find(|f| f.name == *text && f.id != on);
                if let Some(f) = named.filter(|f| is_built_on(doc, f.id, on)) {
                    return Some(f.name.clone());
                }
            }
            Value::Array(items) => next.extend(items),
            Value::Object(fields) => next.extend(fields.values()),
            _ => {}
        }
    }
    None
}

fn built_on_itself(cmd: &str, name: &str, used: &str) -> EngineError {
    bad(cmd, format!("{used} is built on {name}, so {name} can't be built on {used}: pick another plane, axis, point or face"))
}

/// Refuses an edit that would build construction geometry on itself: its new definition `kind`
/// names the feature edited, or geometry built on it.
fn refuse_construction_loop(doc: &solidcraft_doc::Document, old: &solidcraft_doc::Feature, kind: &FeatureKind, cmd: &str) -> Result<()> {
    if !is_construction(&old.kind) {
        return Ok(());
    }
    for used in kind.referenced_features() {
        if used == old.id {
            return Err(bad(cmd, format!("{} can't be built on itself: pick another plane or face", old.name)));
        }
        if is_built_on(doc, used, old.id) {
            return Err(built_on_itself(cmd, &old.name, &doc.feature_label(used)));
        }
    }
    Ok(())
}

/// Names a feature edit moves between its inputs (`d1` and `d2` swapped): every rule and
/// expression that reads one follows it to the input it moved to, as a rename does (#44370).
fn follow_moved_input_names(s: &mut Session, old: &[String], new: &[String]) -> Result<()> {
    let sorted = |names: &[String]| {
        let mut names = names.to_vec();
        names.sort();
        names
    };
    if old == new || sorted(old) != sorted(new) {
        return Ok(());
    }
    // By way of spare names, so that no name is taken while another moves onto it.
    let mut moved = Vec::new();
    let mut spare = 0_usize;
    for (from, to) in old.iter().zip(new).filter(|(from, to)| from != to && !from.is_empty()) {
        let mut held = format!("moved_input_{spare}");
        while s.doc.has_parameter(&held) {
            spare += 1;
            held = format!("moved_input_{spare}");
        }
        s.doc_mut().rename_param(from, &held)?;
        super::parameters::rename_pending(s, &|key| (key == from).then_some(held.as_str()))?;
        moved.push((held, to));
    }
    for (held, to) in moved {
        if to.is_empty() {
            continue;
        }
        s.doc_mut().rename_param(&held, to)?;
        super::parameters::rename_pending(s, &|key| (key == held).then_some(to.as_str()))?;
    }
    Ok(())
}

fn edit_feature(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.edit";
    let id = feature_id(s, p.get("feature"), cmd)?;
    let set = p.get("set").filter(|v| v.is_object()).ok_or_else(|| bad(cmd, "`set` must be an object of fields"))?;
    let reads_model_throughout = {
        let f = s.doc.feature(id).ok_or_else(|| bad(cmd, "feature"))?;
        // A feature's name, its suppression and the component that holds it are not its definition:
        // their own commands change them, with their checks (a name taken, a feature others read).
        // One given at the value it has is no change.
        for (field, now, command) in [
            ("name", Value::from(f.name.as_str()), "timeline.rename"),
            ("suppressed", Value::from(f.suppressed), "timeline.suppress"),
            ("component", Value::from(f.component), "component.move_features"),
        ] {
            if set.get(field).is_some_and(|given| *given != now) {
                return Err(bad(cmd, format!("an edit does not change a feature's `{field}`: {command} does")));
            }
        }
        // In a run of edits a batch evaluates once (`Session::set_defer_edit_refreshes`), an edit whose
        // picks are read from the model evaluates the edits before it first (`flush_deferred_edits`);
        // extrudes, frame members, captured positions and copies read it throughout, so they do, and
        // so does an Emboss, whose result is checked (`refuse_emboss_apart`).
        matches!(
            f.kind,
            FeatureKind::Extrude { .. }
                | FeatureKind::FrameMember { .. }
                | FeatureKind::CapturePosition { .. }
                | FeatureKind::Pattern { .. }
                | FeatureKind::Mirror { .. }
                | FeatureKind::Move { .. }
                | FeatureKind::Emboss { .. }
        )
    };
    let defer = s.defers_edit_refresh() && !reads_model_throughout;
    // Before the edits this one evaluates first, so their warnings and splits are told too.
    let warned = WarnedFeature::before(&s.model.results);
    let split = split_pieces(s);
    if reads_model_throughout {
        s.flush_deferred_edits_checked()?;
    }
    let idx = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "feature"))?;
    let f = s.doc.feature(id).cloned().ok_or_else(|| bad(cmd, "feature"))?;
    // Names the edit itself moves are followed before the feature is read, so its own expressions
    // follow too. An edit that gives none keeps each name with its input (`matching_input_names`).
    let f = match set.get("param_names").and_then(|names| serde_json::from_value::<Vec<String>>(names.clone()).ok()) {
        Some(names) => {
            follow_moved_input_names(s, &f.param_names, &names)?;
            s.doc.feature(id).cloned().ok_or_else(|| bad(cmd, "feature"))?
        }
        None => f,
    };
    let unbuilt_before = s.doc.marker.is_some_and(|m| s.doc.features.get(m..idx).is_some_and(|between| between.iter().any(|feat| !feat.suppressed)));
    let before = serde_json::to_value(&f).map_err(|e| EngineError::Other(e.to_string()))?;
    let set = expand_dotted(set, Some(&before), cmd, 0)?;
    refuse_numbers_beyond_the_file(&set, Some(&before), &f.name, &mut Vec::new(), cmd)?;
    let (set, clear_direction) = take_cleared_hole_direction(set, &f.kind, cmd)?;
    refuse_hole_clearance_edit(&set, &f.kind, cmd)?;
    refuse_chamfer_both_second_sizes(&set, &before, &f.kind, cmd)?;
    let set = hole_position_expressions(set, &f.kind);
    let set = box_center_field(set, &f.kind, cmd)?;
    let mut set = numbers_as_expressions(command_profiles(s, &set, &before, cmd)?, &before);
    // A Pattern constructor takes body_name as the first of body_names. Check and
    // store either spelling through the same list when editing the definition.
    if matches!(f.kind, FeatureKind::Pattern { .. })
        && let Some(fields) = set.as_object_mut()
        && let Some(name) = fields.remove("body_name")
    {
        let names = fields.entry("body_names").or_insert_with(|| Value::Array(Vec::new()));
        names.as_array_mut().ok_or_else(|| bad(cmd, "body_names must be a list"))?.insert(0, name);
    }
    // An Align's `from`, `to` and faces are picks; they, its planes and frames and `flip` decide the stored ways again.
    let align = matches!(f.kind, FeatureKind::Align { .. });
    let mut align_picks = if align { super::features_more::take_align_picks(&mut set)? } else { [None, None] };
    // Which sides were sent, before the saved points among them are dropped.
    let align_sent = [align_picks[0].is_some(), align_picks[1].is_some()];
    super::features_more::keep_saved_align_points(&f.kind, &before, &set, &mut align_picks);
    // Saved points back with no way changed decide nothing again: an older Align keeps its reading of `flip`.
    let align_resent = align_sent != [false; 2]
        && align_picks.iter().all(Option::is_none)
        && super::features_more::ALIGN_WAY_KEYS.iter().all(|k| set.get(k).is_none_or(|v| before.get(k) == Some(v)));
    let repick_align = align
        && !align_resent
        && (align_picks.iter().any(Option::is_some) || super::features_more::ALIGN_WAY_KEYS.iter().any(|k| set.get(k).is_some()));
    // A Frame Member's corner entry may give a Flip, input only: saved as an order below, as `frame.member` saves it.
    let mut flips = Vec::new();
    if matches!(f.kind, FeatureKind::FrameMember { .. }) {
        for c in set.get_mut("corners").and_then(Value::as_array_mut).into_iter().flatten() {
            flips.push(match c.as_object_mut().and_then(|c| c.remove("flip")) {
                None | Some(Value::Null) => None,
                Some(flip) => Some(flip.as_bool().ok_or_else(|| bad(cmd, "`corners`: `flip` must be true or false"))?),
            });
        }
    }
    // Names become ids before the fields are checked: `def.a.name` is read as `def.a.feature`.
    // A part of a reference (`axis.name`) is of the kind the stored reference is.
    typed_like(&mut set, &before, 0);
    resolve_feature_names(&mut set, &s.doc, f.component, cmd)?;
    let set = &set;
    let mut v = before.clone();
    merge(&mut v, set, 0);
    // A saved hole that is given another direction takes it as given, as `timeline.redefine` does.
    if let FeatureKind::Hole { mirror_outward: true, direction: stored, .. } = &f.kind
        && set.get("mirror_outward").is_none()
        && super::features::hole_direction_changed(s, stored, set.get("direction"))
        && let Some(object) = v.as_object_mut()
    {
        object.remove("mirror_outward");
    }
    resolve_feature_names(&mut v, &s.doc, f.component, cmd)?;
    let mut nf: Feature = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, invalid_feature_message(&before, set, &e)))?;
    nf.id = f.id;
    // A Coil's sizing record (#31021) says how the dialog sized it. It stays only while it still
    // gives the coil this edit leaves: the record's centre-line height equal to turns times pitch.
    // An edit of either given input (or of the section or diameter an overall height reads)
    // leaves it stale, and the next dialog OK would size the coil again from the old height.
    // The record goes; the dialog reopens on the turns and pitch the feature now has.
    let coil_record_stale = !super::features_more::coil_sizing_holds(s, &nf.kind);
    if coil_record_stale && let FeatureKind::Coil { sizing, .. } = &mut nf.kind {
        *sizing = None;
    }
    super::features::check_edited_profile_offset(s, &mut nf.kind, cmd)?;
    // A saved recognition keeps its compatibility behaviour until its definition changes.
    nf.require_sheet_faces = f.require_sheet_faces || (matches!(nf.kind, FeatureKind::SheetRecognize { .. }) && nf.kind != f.kind);
    // The default pick stays with the features whose default it is, also across an edit that
    // turns an extrude thin (#33362).
    super::features::check_drawn_material(&nf.kind, cmd)?;
    if set.get("body_names").is_some() {
        // The names a body is made with are checked as `body.rename` and the commands that make bodies check them.
        super::features::checked_body_names(&mut nf.body_names).map_err(|e| bad(cmd, e))?;
        nf.requested_body_names = nf.body_names.clone();
        while nf.requested_body_names.last().is_some_and(String::is_empty) {
            nf.requested_body_names.pop();
        }
        let asked: Vec<&str> = nf.body_names.iter().map(String::as_str).collect();
        super::kept_body::name_kept_instead(s, cmd, id, &asked)?;
        super::kept_body::pin_hidden_names(&s.doc, &f, &mut nf);
    }
    // An older script's `coped_butt` is Butt with the frame's Coped ticked, as `frame.member` reads it. A corner's
    // member of this frame itself is saved without the name; another frame's is refused.
    if let FeatureKind::FrameMember { corner, corners, coped, .. } = &mut nf.kind {
        solidcraft_doc::frame::read_coped(corner, corners, coped);
        own_corner_members(corners, &f.name).map_err(|e| bad(cmd, e))?;
        if flips.iter().any(Option::is_some) {
            if unbuilt_before {
                return Err(picks_past_marker(cmd, &f.name, "corner flips"));
            }
            super::frame::flips_as_order(&s.doc, &s.model.state_before(id), &mut nf, &flips);
        }
    }
    // A one-sided extrude made symmetric takes the convention a new one would: its old marker
    // never read a symmetric distance.
    if let (FeatureKind::Extrude { extent: old, .. }, FeatureKind::Extrude { extent: new, .. })
    | (FeatureKind::SurfaceExtrude { extent: old, .. }, FeatureKind::SurfaceExtrude { extent: new, .. }) = (&f.kind, &mut nf.kind)
        && old.direction != solidcraft_doc::Direction::Symmetric
        && new.direction == solidcraft_doc::Direction::Symmetric
        && set.get("extent").and_then(|e| e.get("convention")).is_none()
    {
        new.convention = solidcraft_doc::ExtrudeConvention::TotalDistance;
    }
    if std::mem::discriminant(&nf.kind) != std::mem::discriminant(&f.kind) {
        return Err(bad(cmd, "the feature type cannot change"));
    }
    // Its bodies are the user's choice from now on: one that is gone is an error. An edit can't
    // give the mark to a step the user made.
    nf.added_by_open = f.added_by_open.clone().filter(|_| nf.kind == f.kind);
    keeps_source(&f.kind, &nf.kind, cmd)?;
    hole_edit_sizes(s, set, &f, &mut nf, cmd)?;
    if repick_align {
        s.flush_deferred_edits_checked()?;
        super::features_more::repick_align(s, id, nf.component, &f.kind, &mut nf.kind, align_picks, align_sent)?;
    }
    // An Endplate Connector's mark, variant and ends are checked against the other types and the
    // model by its command, so only a redefine changes them.
    if let (
        FeatureKind::FrameEndPlate { mark, variant, ends, .. },
        FeatureKind::FrameEndPlate { mark: new_mark, variant: new_variant, ends: new_ends, .. },
    ) = (&f.kind, &nf.kind)
        && (mark != new_mark || variant != new_variant || ends != new_ends)
    {
        return Err(bad(cmd, "an Endplate Connector's mark, variant and ends change with timeline.redefine"));
    }
    // A modelled thread of a design saved before modelled threads set their face to the thread's
    // size keeps its face as drawn until it is edited: an edit that changes the Thread or the
    // tapped Hole makes it as one made now, at the thread's size. No edit sets the mark.
    if nf.kind != f.kind
        && let FeatureKind::Thread { face_as_drawn, .. } | FeatureKind::Hole { face_as_drawn, .. } = &mut nf.kind
    {
        *face_as_drawn = false;
    }
    // A tapped hole's half-turn flank faces stay through an edit, and so does an older one's drill
    // before its wall is set to the thread's size.
    if let (
        FeatureKind::Hole { half_turn_flanks: was, drilled_then_sized: drilled, .. },
        FeatureKind::Hole { half_turn_flanks, drilled_then_sized, .. },
    ) = (&f.kind, &mut nf.kind)
    {
        *half_turn_flanks = *was;
        *drilled_then_sized = *drilled;
    }
    // How a conversion ends its bends beside a rip stays as the design saved it: no edit sets it.
    if let (
        FeatureKind::SheetConvert { panel_clearance: was, .. } | FeatureKind::SheetSurfaceConvert { panel_clearance: was, .. },
        FeatureKind::SheetConvert { panel_clearance, .. } | FeatureKind::SheetSurfaceConvert { panel_clearance, .. },
    ) = (&f.kind, &mut nf.kind)
    {
        *panel_clearance = *was;
    }
    // A Thread of an older design that takes its series from its designation's words
    // (`series_from_designation`) does so until it is edited: an edit that changes it saves the
    // series it is built in, that of the words its designation comes to now (or the series the edit
    // names), and drops the mark, as `timeline.redefine` does. No edit sets the mark.
    let took_series = matches!(f.kind, FeatureKind::Thread { series_from_designation: true, .. }) && !sets_path(set, "series");
    if nf.kind != f.kind
        && let FeatureKind::Thread { series_from_designation, series, designation, .. } = &mut nf.kind
    {
        if took_series {
            let vals = s.doc.param_values().0;
            let words = designation.as_deref().map(|text| s.doc.eval_thread_designation(text, &vals));
            *series = solidcraft_doc::thread_forms::formless_series(words.as_deref());
        }
        *series_from_designation = false;
    }
    // A tapped hole of an older design keeps the drill it was saved with (`saved_drill_for`) while
    // it keeps its size and that drill: an edit of another of its fields keeps the mark, one that
    // gives it another drill, another size or another way of drilling (`auto_thread_diameter`)
    // drops it, and no edit sets it.
    if let FeatureKind::Hole { saved_drill_for, diameter, thread, auto_thread_diameter, .. } = &mut nf.kind {
        let keeps = match &f.kind {
            FeatureKind::Hole { saved_drill_for: Some(size), diameter: drill, thread: tapped, auto_thread_diameter: follows, .. } => {
                let vals = s.doc.param_values().0;
                let read = |t: &str| super::threads::tapped_thread(&s.doc.eval_thread_designation(t.trim(), &vals)).ok();
                saved_drill_for.as_ref() == Some(size)
                    && *diameter == *drill
                    && *auto_thread_diameter == *follows
                    && (*thread == *tapped || thread.as_deref().and_then(read).is_some_and(|t| t.designation == *size))
            }
            _ => false,
        };
        if !keeps {
            *saved_drill_for = None;
        }
    }
    // A tapped hole is the thread's: a thread given to a clearance hole ends its record (#17948). A
    // tapped hole's record of the head that sized its recess (#36051) stays.
    if let FeatureKind::Hole { thread: Some(_), clearance, .. } = &mut nf.kind
        && !matches!(f.kind, FeatureKind::Hole { thread: Some(_), .. })
    {
        *clearance = None;
    }
    // Its thread taken away, it is a plain hole at its drill, as before: that record is none of it.
    if let (FeatureKind::Hole { thread: Some(_), .. }, FeatureKind::Hole { thread: None, clearance, .. }) = (&f.kind, &mut nf.kind) {
        *clearance = None;
    }
    solidcraft_doc::normalise_box_turn(&mut nf.kind).map_err(|e| bad(cmd, e.to_string()))?;

    // A turn point given by an edit is where the turn goes, no longer one that follows the bodies.
    if let FeatureKind::Move { follows_bodies, .. } = &mut nf.kind
        && ["origin", "rotate_about"].iter().any(|k| sets_path(set, k))
        && !sets_path(set, "follows_bodies")
    {
        *follows_bodies = None;
    }

    // A removed pair's id is never given again: `next_pair` can't go down, and every pair's id is
    // a `pair<N>` below it, given once.
    if let (FeatureKind::FrameMember { next_pair: was, .. }, FeatureKind::FrameMember { next_pair, pairs, .. }) = (&f.kind, &nf.kind) {
        if next_pair < was {
            return Err(bad(cmd, format!("`next_pair` can't go below {was}: a removed pair's id is never given again")));
        }
        let mut seen = std::collections::BTreeSet::new();
        if let Some(p) = pairs.iter().find(|p| !solidcraft_doc::frame::parse_pair_id(&p.id).is_some_and(|n| n < *next_pair && seen.insert(n))) {
            return Err(bad(cmd, format!("pair id `{}` must be a pair<N> given once, below `next_pair` ({next_pair})", p.id)));
        }
        if let Some(p) = pairs.iter().find(|p| removed_pair_id(&f.kind, &p.id)) {
            return Err(bad(cmd, removed_pair_message(&p.id)));
        }
    }
    // A Surface Chamfer keeps the up it was made with (#38421). One given its second size, or
    // another surface, by this edit takes the design's now, as `surface.chamfer` does, and so does
    // one whose saved up is no direction, and one that chose by its first or second surface.
    let [chose_by_up, by_up] = [&f.kind, &nf.kind].map(FeatureKind::chamfers_by_up);
    if let (FeatureKind::SurfaceChamfer { a: old_a, b: old_b, up: was, .. }, FeatureKind::SurfaceChamfer { a, b, up, .. }) = (&f.kind, &mut nf.kind) {
        *up = if !by_up {
            None
        } else if chose_by_up && a == old_a && b == old_b && was.is_none_or(solidcraft_doc::is_direction) {
            *was
        } else {
            s.flush_deferred_edits_checked()?;
            let built = built_to(s, id);
            let s = built.as_ref().unwrap_or(&*s);
            super::surface::design_up(s, &s.model.state_before(id), a, b)
        };
    }
    // serde drops fields the definition doesn't have without a word: refuse them, or a typo
    // would report success and change nothing.
    let after = serde_json::to_value(&nf).map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some(field) = unknown_field(set, Some(&before), Some(&after), &v, &mut Vec::new(), 0) {
        return Err(bad(cmd, unknown_field_message(&field, &before, &f.kind)));
    }
    super::features::check_component_pattern_skips(s, id, &f.kind, &nf.kind, cmd)?;
    // A value the edit gives is checked as one given to the feature's own command (#37974). One the
    // feature was saved with stays as it is, so its other values can still be edited.
    super::features::check_changed_values(&s.doc, &f.kind, &nf.kind, cmd)?;
    super::features::refuse_edit_listing_twice(&f.kind, &nf.kind, cmd)?;
    let _saved = super::features::SavedValues::keep(&s.doc, f.kind.values().into_iter().map(|(_, value)| value));
    super::features::normalize_pattern_exclusions(
        s,
        &mut nf.kind,
        nf.component,
        &s.model.state_before(id),
        Some(&f.kind),
        cmd,
        false,
        s.doc.feature_index(id),
    )?;
    if let FeatureKind::BodyTransfer { bodies, from, to, transform } = &nf.kind {
        solidcraft_doc::validate_body_transfer(&s.doc, &solidcraft_doc::plain(bodies), *from, *to, transform)?;
        nf.component = *to;
    }
    // Cell Grid refuses what its command refuses: a voronoi field on another shape would be stored
    // and ignored. A design that already holds one can still have its other fields edited.
    super::cell_grid::check_edit(&f.kind, &mut nf.kind, set)?;
    // Tab and Slot refuses, before evaluation, what its command refuses (design 11.1), against
    // the model the feature is added to.
    if matches!(nf.kind, FeatureKind::TabSlot { .. }) {
        s.flush_deferred_edits_checked()?;
        super::tab_slot::check(s, &s.model.state_before(id), &nf.kind)?;
    }
    // A plate the edit adds gets its key here, as the command gives one: from `next_plate_key`,
    // which never goes back, so no key is handed out twice in the life of the feature.
    if let (FeatureKind::TabSlot { next_plate_key: old, .. }, FeatureKind::TabSlot { tab_plates, slot_plates, next_plate_key, .. }) =
        (&f.kind, &mut nf.kind)
    {
        let largest = tab_plates.iter().chain(slot_plates.iter()).filter_map(|p| p.key).max();
        let mut next = largest.map_or(1, |k| k.saturating_add(1)).max(*old).max(*next_plate_key);
        for pick in tab_plates.iter_mut().chain(slot_plates.iter_mut()).filter(|p| p.key.is_none()) {
            pick.key = Some(next);
            next = next.checked_add(1).ok_or_else(|| bad(cmd, "the plate key space of this tab and slot is exhausted"))?;
        }
        *next_plate_key = next;
    }
    if let (FeatureKind::Sketch { sketch: a, .. }, FeatureKind::Sketch { sketch: b, .. }) = (&nf.kind, &f.kind)
        && a != b
    {
        return Err(bad(cmd, "edit sketch geometry with the sketch commands"));
    }
    // New edges for a blend (or edge points sent by an edit even at the same coordinates, as for
    // broken references re-picked via #16661): remember where they sit now (in the model before
    // the feature). An edit sending only radius, distance, or options leaves the names alone.
    if let (
        FeatureKind::Fillet { edges: a, body, .. } | FeatureKind::Chamfer { edges: a, body, .. } | FeatureKind::Dogbone { edges: a, body, .. },
        FeatureKind::Fillet { edges: b, body: was, .. }
        | FeatureKind::Chamfer { edges: b, body: was, .. }
        | FeatureKind::Dogbone { edges: b, body: was, .. },
    ) = (&nf.kind, &f.kind)
        && (a != b || body != was || sets_path(set, "edges"))
    {
        if unbuilt_before {
            return Err(picks_past_marker(cmd, &f.name, "picked edges"));
        }
        s.flush_deferred_edits_checked()?;
        let before = s.model.state_before(id);
        let points = solidcraft_doc::plain(a);
        let mut refs = solidcraft_doc::edge_refs(&before, body, &points);
        let mut names = solidcraft_doc::edge_names_for(&before, body, &points);
        // A point sent as it was saved means the pick's own edge while that edge is there, as for
        // the window (#31498): another edge, or none, may lie at the point by now. An edge that is
        // gone is picked again by the point (#16661).
        if body == was {
            let old: Vec<cad_values::Vec3> = solidcraft_doc::plain(b);
            let kept: Vec<Option<usize>> = points
                .iter()
                .map(|point| {
                    old.iter().position(|w| w.dist(*point) < 1e-9).filter(|&k| {
                        let mut on = before.bodies.iter().filter(|m| body.as_ref().is_none_or(|named| named.0 == m.name));
                        // A name the build does not trust (an older design's, of another body's edge) is made anew.
                        solidcraft_doc::trusted_edge_name(&f, k, *point)
                            .is_some_and(|n| on.any(|m| solidcraft_doc::naming::find_edge(m, n, *point).is_ok()))
                    })
                })
                .collect();
            if kept.iter().any(Option::is_some) {
                names.resize(points.len(), String::new());
                for (name, k) in names.iter_mut().zip(&kept) {
                    if let Some(saved) = k.and_then(|k| f.edge_names.get(k)) {
                        *name = saved.clone();
                    }
                }
                let saved: Vec<_> = kept.iter().map(|k| k.and_then(|k| f.edge_refs.get(k)).cloned()).collect();
                if refs.len() == points.len() {
                    for (slot, saved) in refs.iter_mut().zip(saved) {
                        if let Some(saved) = saved {
                            *slot = saved;
                        }
                    }
                } else if let Some(saved) = saved.into_iter().collect() {
                    refs = saved;
                }
            }
        }
        nf.edge_refs = refs;
        nf.edge_names = names;
    }
    // New edges for a path along a body's edges (or edges re-sent at the same coordinates): the names
    // of the edges there now, so the path follows them when an earlier feature moves them (#35212).
    if let Some(path) = nf.kind.edge_path() {
        if f.kind.edge_path() != Some(path) || sets_path(set, "path_edges") {
            let saved = f.kind.edge_path().filter(|(body, _)| *body == path.0).map(|(_, edges)| solidcraft_doc::plain(edges)).unwrap_or_default();
            // Past the history marker the edges cannot be named: new points alone are read, as
            // before. The saved ones keep their names.
            if unbuilt_before {
                nf.edge_names = solidcraft_doc::saved_edge_path_names(&nf.kind, &saved, &f.edge_names);
                if nf.edge_names.iter().all(String::is_empty) {
                    nf.edge_names.clear();
                }
            } else {
                s.flush_deferred_edits_checked()?;
                let before = s.model.state_before(id);
                nf.edge_names = solidcraft_doc::resent_edge_path_names(&s.doc, &before, nf.component, &nf.kind, &saved, &f.edge_names);
            }
        }
    } else if f.kind.edge_path().is_some() {
        nf.edge_names.clear();
    }
    // Picked again, also at the same points: a saved feature takes the body picked now. An edit that
    // sends no pick keeps it on its body.
    nf.exact_box_pick = f.exact_box_pick && !FeatureKind::BODY_PICKS.iter().any(|field| sets_path(set, field)) && f.kind.finds_body_as(&nf.kind);
    // A patch's or a boundary surface's edges picked anew: their names now (#33103). An edit of
    // anything else leaves the names alone, the picks being where the edges were, not where they are.
    // A pick the edit leaves as it was keeps the name it has: its point may be where the edge was,
    // where no edge, or another one, is now. So does a saved point sent again, while its pick's edge
    // is there.
    // Which lists of picks the caller sent, by the field each list is given in.
    let sent_lists: Vec<bool> = match &nf.kind {
        FeatureKind::Patch { .. } => {
            let body = sets_path(set, "body");
            vec![body || sets_path(set, "edges"), body || sets_path(set, "continuity")]
        }
        FeatureKind::SurfaceNetwork { u, v, .. } => {
            let (su, sv) = (sets_path(set, "u"), sets_path(set, "v"));
            u.iter().map(|_| su).chain(v.iter().map(|_| sv)).collect()
        }
        FeatureKind::SurfaceExtend { .. } => vec![sets_path(set, "body") || sets_path(set, "edges")],
        _ => Vec::new(),
    };
    let resent = sent_lists.iter().any(|sent| *sent);
    if let (Some(now), Some(was)) = (surface_edge_picks(&nf.kind), surface_edge_picks(&f.kind))
        && (now != was || resent)
    {
        // Each pick with the list it is in.
        let flat = |picks: &SurfaceEdgePicks| -> Vec<(usize, (Option<String>, cad_values::Vec3))> {
            let lists = picks.1.iter().enumerate();
            lists.flat_map(|(list, (body, points))| points.iter().map(move |p| (list, (body.clone(), *p)))).collect()
        };
        let (now_flat, was_flat) = (flat(&now), flat(&was));
        // The name a pick has from before the edit, when the edit left the pick as it was. With each
        // name goes where its edge was when it was named (#37158).
        let kept = |pick: &(Option<String>, cad_values::Vec3)| {
            (now.0 == was.0).then(|| was_flat.iter().position(|(_, w)| w == pick)).flatten().and_then(|k| f.edge_pick(k))
        };
        // Before the marker nothing can be named anew: only the names kept stay.
        let before = if unbuilt_before {
            None
        } else {
            s.flush_deferred_edits_checked()?;
            Some(s.model.state_before(id))
        };
        let named = |exact: bool| {
            before.as_ref().map(|st| solidcraft_doc::surface_edge_picks(&s.doc, st, nf.component, &nf.kind, exact, None)).unwrap_or_default()
        };
        let (fresh_refs, fresh) = named(nf.exact_box_pick);
        // Picks sent again with no body named may take a saved feature to another body
        // (`exact_box_pick`): there they are named anew.
        let same_body = nf.exact_box_pick == f.exact_box_pick || named(f.exact_box_pick).1 == fresh;
        // Whether a pick sent is a saved one whose edge is still there. A Patch's loop and its edges
        // with a continuity of their own are apart, and its picks may lie on several bodies.
        let patch = matches!(nf.kind, FeatureKind::Patch { .. });
        let on_its_edge = |list: usize, (body, point): &(Option<String>, cad_values::Vec3), name: &String| {
            same_body
                && (!patch || was.1.get(list).is_some_and(|(_, had)| had.contains(point)))
                && before.as_ref().is_some_and(|st| {
                    let mut on = st.bodies.iter().filter(|m| patch || body.as_ref().is_none_or(|named| *named == m.name));
                    on.any(|m| solidcraft_doc::naming::locate_edge(m, name, *point).is_ok())
                })
        };
        let picks: Vec<(EdgeRef, String)> = now_flat
            .iter()
            .enumerate()
            .map(|(k, (list, pick))| {
                let new = || {
                    let name = fresh.get(k).filter(|n| !n.is_empty())?;
                    Some((fresh_refs.get(k).cloned().unwrap_or(EdgeRef::NONE), name.clone()))
                };
                let old = kept(pick);
                // A new point of a list the caller sent is named where it is now, if an edge is
                // there. A saved point, sent or left alone, keeps its pick's edge.
                let sent = sent_lists.get(*list).copied().unwrap_or(false);
                let anew = sent && !old.as_ref().is_some_and(|(_, name)| on_its_edge(*list, pick, name));
                let pick = if anew { new().or(old) } else { old.or_else(new) };
                pick.unwrap_or((EdgeRef::NONE, String::new()))
            })
            .collect();
        (nf.edge_refs, nf.edge_names) = solidcraft_doc::picks_to_keep(picks);
        nf.settle_extension_names(Some(&f), s.model.lacks_rim_anchors());
    }
    // New or reordered flange edges (or edges re-sent at the same coordinates): their names now, so
    // each edge's own angle and height stay with the edge they were given for. On another sheet the
    // names it had find nothing: the edges at the same points there are named anew (#34762).
    if let (FeatureKind::SheetFlange { edges: a, body, .. }, FeatureKind::SheetFlange { edges: b, body: was, .. }) = (&nf.kind, &f.kind) {
        let moved = body != was && {
            s.flush_deferred_edits_checked()?;
            !super::features::flange_stays_on_sheet(s, &s.model.state_before(id), &f, &nf)
        };
        let points = |e: &[solidcraft_doc::FlangeEdge]| e.iter().map(|x| x.point).collect::<Vec<_>>();
        if points(a) != points(b) || sets_path(set, "edges") || moved {
            if unbuilt_before {
                return Err(picks_past_marker(cmd, &f.name, "picked edges"));
            }
            s.flush_deferred_edits_checked()?;
            let before = s.model.state_before(id);
            let mut names = solidcraft_doc::sheet::flange_edge_names_for(&s.doc, &before, body, nf.component, &solidcraft_doc::plain(&points(a)));
            // A point sent as it was saved means the pick's own edge while that edge is there, as
            // for the window (#31498): another edge may lie at the point by now.
            if let FeatureKind::SheetFlange { body: was, .. } = &f.kind
                && body == was
            {
                for (name, point) in names.iter_mut().zip(points(a)) {
                    let saved = b.iter().position(|w| w.point.0.dist(point.0) < 1e-9).and_then(|k| f.edge_names.get(k));
                    if let Some(saved) = saved.filter(|n| {
                        let mut on = before.bodies.iter().filter(|m| body.as_ref().is_none_or(|named| named.0 == m.name));
                        !n.is_empty() && on.any(|m| solidcraft_doc::naming::find_edge(m, n, point.0).is_ok())
                    }) {
                        *name = saved.clone();
                    }
                }
            }
            nf.edge_names = names;
        }
    }
    // Edges the edit sends that the flange did not have, or has on another sheet now, are new picks
    // (#34762).
    if let (FeatureKind::SheetFlange { edges: a, body, .. }, FeatureKind::SheetFlange { edges: b, body: was, .. }) = (&nf.kind, &f.kind)
        && (body != was || a.iter().map(|x| x.point).ne(b.iter().map(|x| x.point)))
    {
        s.flush_deferred_edits_checked()?;
        let st = s.model.state_before(id);
        let old = super::features::flange_stays_on_sheet(s, &st, &f, &nf).then_some(&f);
        let open = super::features::flange_open_picks(&st, old, a, &nf.edge_names);
        let from = super::features::flange_setback_from(&st, old, a, &nf.edge_names);
        if let FeatureKind::SheetFlange { open_picks, setback_from, .. } = &mut nf.kind {
            *open_picks = open;
            *setback_from = from;
        }
    }
    // A hem's or a path flange's edges picked anew: their names now, or the old edge's name would
    // go on deciding where they are built.
    if let (Some((now, body)), Some((was, was_body))) = (sheet_edge_picks(&nf.kind), sheet_edge_picks(&f.kind))
        && (now != was || body != was_body)
    {
        if unbuilt_before {
            return Err(picks_past_marker(cmd, &f.name, "picked edges"));
        }
        s.flush_deferred_edits_checked()?;
        let points = solidcraft_doc::plain(&now);
        let fresh = solidcraft_doc::sheet::sheet_edge_names_for(&s.doc, &s.model.state_before(id), body, nf.component, &points);
        nf.edge_names = sheet_pick_names(&f, &nf.kind, fresh);
    }
    // A hole's `direction: null` (#24113): back to the way a hole made without a `direction` drills, against the
    // outward normal of the face its position lies on, kept as numbers like any direction.
    if clear_direction && let FeatureKind::Hole { position, at, direction, .. } = &mut nf.kind {
        if unbuilt_before {
            return Err(picks_past_marker(cmd, &f.name, "the face the hole starts on"));
        }
        s.flush_deferred_edits_checked()?;
        let spot = match at {
            Some(exprs) => {
                let mut v = [0.0; 3];
                for (slot, e) in v.iter_mut().zip(exprs.iter()) {
                    *slot = crate::cmd::features::typed_value(&s.doc, e, solidcraft_doc::expr::Kind::Length)
                        .map_err(|err| bad(cmd, format!("`at`: {err}")))?;
                }
                v.into()
            }
            None => position.0,
        };
        // The bodies whose faces decide, as `solid.hole` chooses them: those named, every body for
        // `*`, else the bodies a pick at the position met.
        let st = s.model.state_before(id);
        let scope: Vec<String> = if nf.participants.iter().any(|b| b == "*") {
            Vec::new()
        } else if !nf.participant_features.is_empty() {
            let mut names = nf.participants.clone();
            for fid in &nf.participant_features {
                for name in st.feature_body_names(fid.0) {
                    if !names.iter().any(|n| n == name) {
                        names.push(name.to_string());
                    }
                }
            }
            names
        } else if nf.participants.is_empty() {
            super::features::picked_bodies(s, spot).unwrap_or_default()
        } else {
            nf.participants.clone()
        };
        let face = solidcraft_doc::hole_direction_at(&st, spot, &scope);
        *direction = solidcraft_doc::dir_expr(face.ok_or_else(|| bad(cmd, "no face at the hole's position, so it has no normal to drill along"))?);
    }
    // New reference edges for a hole (#37), or reference edges re-sent: the names of the edges there now.
    if let (FeatureKind::Hole { references: a, position, .. }, FeatureKind::Hole { references: b, .. }) = (&nf.kind, &f.kind) {
        let edges = |r: &[solidcraft_doc::HoleReference]| r.iter().map(|x| x.edge.0).collect::<Vec<_>>();
        if edges(a) != edges(b) || sets_path(set, "references") {
            if a.is_empty() {
                nf.edge_names.clear();
            } else if unbuilt_before {
                return Err(picks_past_marker(cmd, &f.name, "reference edges"));
            } else {
                s.flush_deferred_edits_checked()?;
                nf.edge_names = solidcraft_doc::hole_reference::resent_reference_edge_names(
                    &s.model.state_before(id),
                    position.0,
                    &edges(a),
                    &edges(b),
                    &f.edge_names,
                );
            }
        }
    }
    // New reference edges for a cylinder (#6380) or a cone (#24230), or reference edges re-sent:
    // likewise.
    if let (FeatureKind::Cylinder { references: a, base, .. }, FeatureKind::Cylinder { references: b, .. })
    | (FeatureKind::Cone { references: a, base, .. }, FeatureKind::Cone { references: b, .. }) = (&nf.kind, &f.kind)
    {
        let edges = |r: &[solidcraft_doc::HoleReference]| r.iter().map(|x| x.edge.0).collect::<Vec<_>>();
        if edges(a) != edges(b) || sets_path(set, "references") {
            if a.is_empty() {
                nf.edge_names.clear();
            } else if unbuilt_before {
                return Err(picks_past_marker(cmd, &f.name, "reference edges"));
            } else {
                s.flush_deferred_edits_checked()?;
                let at = solidcraft_doc::hole_reference::base_point(base);
                nf.edge_names =
                    solidcraft_doc::hole_reference::resent_reference_edge_names(&s.model.state_before(id), at, &edges(a), &edges(b), &f.edge_names);
            }
        }
    }
    // New bend edges for a conversion (or bends re-sent): the names of the body's edges there now.
    if let (FeatureKind::SheetConvert { bends: a, body, .. }, FeatureKind::SheetConvert { bends: b, body: was, .. })
    | (FeatureKind::SheetSurfaceConvert { bends: a, body, .. }, FeatureKind::SheetSurfaceConvert { bends: b, body: was, .. })
    | (FeatureKind::SheetRecognize { bends: a, body, .. }, FeatureKind::SheetRecognize { bends: b, body: was, .. }) = (&nf.kind, &f.kind)
        && (a != b || body != was || sets_path(set, "bends"))
    {
        if a.is_empty() {
            nf.edge_names.clear();
        } else if unbuilt_before {
            return Err(picks_past_marker(cmd, &f.name, "bend edges"));
        } else {
            s.flush_deferred_edits_checked()?;
            let before = s.model.state_before(id);
            let mut names = solidcraft_doc::sheet::bend_edge_names(&before, body, &solidcraft_doc::plain(a));
            // A point sent as it was saved means the bend's own edge while that edge is there: by
            // now another edge, or none, may lie at the point.
            if body == was
                && let Some(made_on) = before.body(body)
            {
                for (name, point) in names.iter_mut().zip(solidcraft_doc::plain(a)) {
                    let saved = b.iter().position(|w| w.0 == point).and_then(|k| f.edge_names.get(k));
                    if let Some(saved) = saved.filter(|n| !n.is_empty() && solidcraft_doc::naming::locate_edge(made_on, n, point).is_ok()) {
                        name.clone_from(saved);
                    }
                }
            }
            nf.edge_names = names;
        }
    }
    // Profiles picked by index or point are kept by their curves, as when the feature was made.
    let old_profiles = f.kind.profile_sels();
    if nf.kind.profile_sels() != old_profiles {
        s.flush_deferred_edits_checked()?;
        let st = s.model.state();
        let unbuilt_sketch = nf.kind.profile_sels().into_iter().any(|(sketch, sel)| {
            !matches!(sel, solidcraft_doc::ProfileSel::All)
                && !old_profiles.iter().any(|(old_sk, old_sel)| *old_sk == sketch && *old_sel == sel)
                && st.sketch(sketch).is_none()
                && s.doc.feature_index(sketch).is_some_and(|si| s.doc.marker.is_some_and(|m| si >= m))
        });
        if unbuilt_sketch {
            return Err(picks_past_marker(cmd, &f.name, "picked profiles"));
        }
        super::features::stable_profiles(s, &mut nf.kind, false)?;
    }
    // A patch's 3D loops picked anew, or saved before their curves were: their curves now.
    if let FeatureKind::Patch { sketch: Some(sketch), profiles_3d, loops_3d, .. } = &nf.kind {
        let same = matches!(&f.kind, FeatureKind::Patch { sketch: Some(was), profiles_3d: had, .. } if was == sketch && had == profiles_3d);
        let named = loops_3d.len() == profiles_3d.len() && loops_3d.iter().zip(profiles_3d).all(|(l, i)| l.names(sketch.0, *i));
        if !profiles_3d.is_empty() && (!named || !same || sets_path(set, "profiles_3d")) {
            s.flush_deferred_edits_checked()?;
            if s.model.state().sketch(sketch.0).is_some() {
                super::features::stable_patch_loops(s, &mut nf.kind);
            } else if !same && s.doc.feature_index(sketch.0).is_some_and(|si| s.doc.marker.is_some_and(|m| si >= m)) {
                // Rolled back: the loops there now can't be read. The same ones sent again keep
                // the curves they have.
                return Err(picks_past_marker(cmd, &f.name, "3D loops"));
            }
        }
    }
    if matches!(nf.kind, FeatureKind::Patch { .. }) {
        if !solidcraft_doc::same_patch_picks(&f.kind, &nf.kind) {
            s.flush_deferred_edits();
        }
        super::features::keep_patch_facets(s, Some(&f.kind), &mut nf.kind);
    }
    if !nf.kind.same_frame_inputs(&f.kind) {
        s.flush_deferred_edits_checked()?;
        let st = s.model.state_before(id);
        nf.profile_frame = solidcraft_doc::fill_frame_after_edit(&s.placed_document(), &st, &f, &nf.kind)
            .unwrap_or_else(|| super::features::cross_component_profile_frame_for(s, nf.component, &nf.kind, &st));
    }
    super::split_picks::after_edit(s, &f, &mut nf);
    if matches!(nf.kind, FeatureKind::BoundaryFill { .. }) {
        s.flush_deferred_edits_checked()?;
        let kept = solidcraft_doc::fill_cells(&s.placed_document(), &s.model.state_before(id), &nf, Some(&f));
        if let FeatureKind::BoundaryFill { cell_sides, .. } = &mut nf.kind {
            *cell_sides = kept;
        }
    }
    edit_pattern_names(s, &f, &mut nf, set.get("body_names").is_some());
    if let FeatureKind::Mirror { bodies: old, combine: false, .. } = &f.kind
        && set.get("body_names").is_none()
        && nf.body_names.len() == old.len()
    {
        nf.keep_pattern_names_with_sources(old);
    }
    // An Unstitch given names, or of another body, names its pieces anew.
    if set.get("body_names").is_some() || nf.kind != f.kind {
        nf.pieces_by_face.clear();
    }
    // Names the edit gives are those of the picks it gives.
    if f.names_by_pick && set.get("body_names").is_none() && !nf.keeps_places_of_picks(&f) {
        s.flush_deferred_edits();
        let (made, left_out) = names_and_empty_slots(s, id);
        nf.close_empty_pick_slots(&f, &made, &left_out, false);
    }
    // Before the names: a point that keeps or loses its reference names a face or not.
    keep_object_refs(
        &f,
        &mut nf,
        [sets_path(set, "extent.to_ref") || sets_path(set, "to_ref"), sets_path(set, "extent.from_ref"), sets_path(set, "extent.to2_ref")],
    );
    // New face points: their faces' names now. So are the points an edit sends even when they
    // equal the stored ones: that is how a broken reference is picked again (#16661), where
    // the stored name would be kept and fail the same way. An edit that sends no point (a new
    // thickness) leaves the names alone, and so does a sweep's new angle to the faces it is square
    // to, though it sends them too.
    if nf.kind.face_points() != f.kind.face_points()
        || !f.kind.same_sweep_faces(&nf.kind)
        || f.kind.face_point_fields().iter().any(|path| sets_path(set, path))
    {
        if nf.kind.face_points().is_empty() {
            nf.face_names.clear();
            nf.sheet_walls.clear();
        } else if unbuilt_before {
            return Err(picks_past_marker(cmd, &f.name, "picked faces"));
        } else {
            s.flush_deferred_edits_checked()?;
            let before = s.model.state_before(id);
            nf.face_names = solidcraft_doc::face_point_names(&s.doc, &before, &nf.kind, nf.component)?;
            super::face::keep_names_sent_again(&before, &f, &mut nf);
            super::face::name_on_picked_bodies(&before, &nf.kind, None, &mut nf.face_names);
            nf.sheet_walls = solidcraft_doc::sheet_walls(&s.doc, &before, &nf.kind, &nf.face_names, nf.component);
            nf.plain_face_names = false;
            nf.piece_face_names = solidcraft_doc::offset_face_names_one_piece(&before, &nf.kind, &nf.face_names);
        }
    } else {
        name_morph_references_on_their_new_bodies(s, &f, &mut nf, unbuilt_before)?;
    }
    // Hole edits refuse out-of-range drill tip angles (#9088), matching `solid.hole` while leaving
    // saved designs untouched when evaluated directly.
    if matches!(nf.kind, FeatureKind::Hole { .. })
        && (nf.kind != f.kind || nf.participants != f.participants || nf.participant_features != f.participant_features)
    {
        super::features::check_hole_tip_angle_on(s, &nf.kind, cmd)?;
    }
    // A new To or From Object pick measures against the placements shown now (#16732).
    if let (FeatureKind::Extrude { extent: a, .. }, FeatureKind::Extrude { extent: b, .. })
    | (FeatureKind::SurfaceExtrude { extent: a, .. }, FeatureKind::SurfaceExtrude { extent: b, .. }) = (&nf.kind, &f.kind)
        && (a.to != b.to || a.from != b.from)
    {
        let has_object = a.to.is_some() || a.from.is_some() || a.to2.is_some();
        if has_object && unbuilt_before {
            return Err(picks_past_marker(cmd, &f.name, "picked faces"));
        }
        s.flush_deferred_edits_checked()?;
        let before = s.model.state_before(id);
        super::component::pin_picked_placements_in(s, &mut nf.kind, nf.component, &before);
    }
    if !sets_path(set, "extent.from_level") {
        keep_from_level_on_the_same_face(s, &f, &mut nf);
    }
    if !sets_path(set, "extent.from_curved_level") {
        keep_from_curved_level_on_the_same_face(s, &f, &mut nf);
    }
    keep_scale_thread_records(&f, &mut nf);
    keep_connectors_nearest_for_the_same_points(&f.kind, &mut nf.kind);
    if sets_path(set, "sections") {
        s.flush_deferred_edits();
    }
    let on_its_rails = !sets_path(set, "rails_leaning") && keep_rails_leaning_for_the_same_loft(s, &f, &mut nf);
    if !sets_path(set, "extent.pick_clamped") {
        keep_pick_clamped_for_the_same_picks(&f, &mut nf);
    }
    let resized = !sets_path(set, "saved_radii") && keep_saved_radii_for_the_same_round(s, &f, &mut nf);
    let note = resized.then(|| saved_radii_dropped_note(&f.name));
    if !sets_path(set, "extent.to_snapped_face") {
        keep_to_snapped_face_on_the_same_pick(&f, &mut nf);
    }
    if !sets_path(set, "extent.to_guessed_end") {
        keep_to_guessed_end(&f, &mut nf);
    }
    // A one-sided extrude made symmetric remembers the way it went, so what was picked on its
    // start cap is still found on the cap facing the same way.
    solidcraft_doc::keep_one_sided_direction(&s.model, &f, &mut nf);
    // A ruled surface whose edges change remembers one staying edge's chain direction so adding,
    // removing or reordering edges keeps the strip on the same side (#43662).
    if matches!(nf.kind, FeatureKind::SurfaceRuled { .. }) && !sets_path(set, "chain_side") {
        if sets_path(set, "edges") || sets_path(set, "body") {
            s.flush_deferred_edits_checked()?;
        }
        solidcraft_doc::keep_ruled_chain_side(&s.doc, &s.model.state_before(id), &f, &mut nf);
    }
    let mut copy_sources = super::features::copy_sources_of(s, Some(id), &nf.kind);
    if copy_sources.is_some() {
        s.flush_deferred_edits_checked()?;
        // A copy of a feature's bodies reads them from the model: read them again once the
        // deferred edits are in it.
        copy_sources = super::features::copy_sources_of(s, Some(id), &nf.kind);
    }
    let previous_copy_sources: std::collections::HashMap<String, String> = if copy_sources.is_some() {
        super::features::copy_sources_of(s, Some(id), &f.kind)
            .and_then(|old_sources| super::features::copy_pairs_for(s, id, &old_sources))
            .map(|pairs| pairs.into_iter().collect())
            .unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };
    let mut capture_removed_joints = std::collections::BTreeSet::new();
    let mut capture_edited = false;
    if let (FeatureKind::CapturePosition { joints: old_joints, .. }, FeatureKind::CapturePosition { moves, joints }) = (&f.kind, &nf.kind) {
        capture_edited = true;
        if moves.len() > solidcraft_doc::MAX_PLACEMENTS {
            return Err(bad(cmd, format!("too many moves (at most {})", solidcraft_doc::MAX_PLACEMENTS)));
        }
        if joints.len() > 10_000 {
            return Err(bad(cmd, "too many joints (at most 10000)"));
        }
        let (vals, _) = s.doc.param_values();
        for m in moves {
            if !s.doc.occurrences.iter().any(|o| o.id == m.occurrence) {
                return Err(bad(cmd, format!("no occurrence `{}`", m.occurrence)));
            }
            if let Some(path) = &m.path {
                if path.len() > solidcraft_doc::MAX_PLACEMENT_DEPTH + 1 || path.last() != Some(&m.occurrence) {
                    return Err(bad(cmd, "invalid occurrence path"));
                }
                s.occurrence_placement(path).map_err(|e| bad(cmd, e.to_string()))?;
            }
            if let Some(rot) = &m.rotation
                && (!solidcraft_doc::is_placement(rot) || rot[3][..3].iter().any(|v| v.abs() >= 1e-9))
            {
                return Err(bad(cmd, "invalid rotation matrix"));
            }
            if let Some(axis) = m.rotate_axis
                && axis.iter().any(|v| !v.is_finite())
            {
                return Err(bad(cmd, "invalid rotation axis"));
            }
            m.eval_delta(&vals).map_err(|e| bad(cmd, e.to_string()))?;
        }
        for cj in joints {
            let Some(dj) = s.doc.assembly.joints.iter().find(|dj| dj.id == cj.joint) else {
                return Err(bad(cmd, format!("no joint `{}`", cj.joint)));
            };
            if dj.kind == solidcraft_doc::joints::JointKind::Rigid {
                return Err(bad(cmd, format!("joint `{}` is rigid", dj.name)));
            }
            if cj.values.len() > 64 || cj.exprs.len() > 64 {
                return Err(bad(cmd, "joint values exceed supported DOF count"));
            }
            if cj.values.iter().any(|v| !v.is_finite() || v.abs() >= 1e9) {
                return Err(bad(cmd, "joint values must be finite and within range"));
            }
            if cj.exprs.iter().flatten().any(|e| e.trim().is_empty() || e.len() > 4096) {
                return Err(bad(cmd, "joint expressions must be non-empty and at most 4096 characters"));
            }
            solidcraft_doc::eval_captured_joint(&s.doc, &vals, cj).map_err(|e| bad(cmd, e.to_string()))?;
        }
        let new_joints: std::collections::BTreeSet<u64> = joints.iter().map(|cj| cj.joint).collect();
        for cj in old_joints {
            if !new_joints.contains(&cj.joint) {
                capture_removed_joints.insert(cj.joint);
            }
        }
        let active = !nf.suppressed && s.doc.feature_index(id).is_some_and(|idx| s.doc.marker.is_none_or(|m| idx < m));
        let occ_ids: std::collections::BTreeSet<u64> = moves.iter().map(|m| m.occurrence).collect();
        let mut pending_bases = std::mem::take(&mut s.pending_joint_bases);
        let doc = s.doc_mut();
        for o in &mut doc.occurrences {
            if occ_ids.contains(&o.id) {
                o.base_transform.get_or_insert(o.transform);
            }
        }
        for cj in joints {
            if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == cj.joint) {
                let dofs = j.kind.dofs().len();
                if j.base_values.is_none() {
                    let (base_vals, base_exprs) = if active { pending_bases.remove(&j.id) } else { pending_bases.get(&j.id).cloned() }
                        .unwrap_or_else(|| (j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, dofs)));
                    j.base_values = Some(base_vals);
                    j.base_exprs = base_exprs;
                } else if active {
                    pending_bases.remove(&j.id);
                }
            }
        }
        s.pending_joint_bases = pending_bases;
    }
    // An extrude's To or From point sent again as it was saved may lie on no face by now, the part
    // having changed size: it still means the face it was saved on. A point on another face picks
    // that one (#16661).
    if matches!(nf.kind, FeatureKind::Extrude { .. } | FeatureKind::SurfaceExtrude { .. })
        && nf.face_names.iter().any(String::is_empty)
        && !f.plain_face_names
        && !f.piece_face_names
    {
        s.flush_deferred_edits_checked()?;
        let before = s.model.state_before(id);
        let old = f.kind.face_points();
        for (name, point) in nf.face_names.iter_mut().zip(nf.kind.face_points()) {
            let saved = old.iter().position(|w| w.dist(point) < 1e-9).and_then(|k| f.face_names.get(k));
            if name.is_empty()
                && let Some(saved) = saved.filter(|n| !n.is_empty() && solidcraft_doc::naming::locate_face(&before, n, point).is_some())
            {
                name.clone_from(saved);
            }
        }
    }
    if set.get("param_names").is_none() {
        // Allocate before replacing the feature so even a name removed in this edit is still taken.
        if input_names_read_model(&f) || input_names_read_model(&nf) {
            s.flush_deferred_edits_checked()?;
        }
        nf.param_names = matching_input_names(s, &f, &nf);
        if nf.param_names.iter().any(String::is_empty) {
            for (slot, fresh) in nf.param_names.iter_mut().filter(|name| name.is_empty()).zip(s.doc.free_d_names()) {
                *slot = fresh;
            }
        }
    }
    refuse_construction_loop(&s.doc, &f, &nf.kind, cmd)?;
    refuse_later_face_plane(&s.doc, &f, &nf.kind, cmd)?;
    let worked = super::working_features(s);
    let old_pattern_occurrences = match &f.kind {
        FeatureKind::Pattern { occurrences, .. } if !occurrences.is_empty() => occurrences.clone(),
        _ => Vec::new(),
    };
    if let Some(slot) = s.doc_mut().feature_mut(id) {
        *slot = nf;
        super::piece_names::touching_chosen(s.doc_mut(), &f);
    }
    if !old_pattern_occurrences.is_empty() && !s.doc.is_component_pattern(id) {
        s.doc_mut().remove_occurrences(&old_pattern_occurrences.into_iter().collect());
        if let Some(FeatureKind::Pattern { occurrences, seeds, .. }) = s.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
            occurrences.clear();
            seeds.clear();
        }
    }
    if capture_edited {
        for jid in cleanup_capture_position_bases(s.doc_mut(), &capture_removed_joints) {
            s.pending_joint_bases.remove(&jid);
        }
        s.doc_mut().name_feature_inputs(id);
    }
    let table = drop_columns_of_lost_inputs(s, &f);
    let note = |s: &Session| {
        let note = note.or_else(|| moved_onto_its_rails(s, id, on_its_rails));
        note.into_iter().chain(table).reduce(|a, b| format!("{a}. {b}"))
    };
    if defer && copy_sources.is_none() && set.get("body_names").is_none() {
        // Evaluated with the rest of the run; its error, if any, is the batch's then.
        s.defer_edit(id);
        let note = note(s);
        return reply(
            cmd,
            TimelineEditResult {
                feature: id,
                recomputed: 0,
                restored: 0,
                failing: Vec::new(),
                warnings: Vec::new(),
                note,
                notice: None,
                failing_joints: Vec::new(),
                param_warnings: Vec::new(),
            },
        );
    }
    s.finish_deferred_edits(None)?;
    if let Some(e) = s.model.result(id).and_then(|r| r.error.clone()) {
        return Err(EngineError::Other(e));
    }
    if matches!(f.kind, FeatureKind::Emboss { .. }) {
        super::features_more::refuse_emboss_apart(s, id, Some(f.clone()))?;
    }
    super::features::unbuilt_copies_take_plastic_rules(s, &f);
    if let Some(sources) = copy_sources {
        let _ = super::features::copy_keeps_appearance_for(s, id, &sources, Some(&previous_copy_sources), &f.body_names, cmd);
    }
    reply(
        cmd,
        TimelineEditResult {
            feature: id,
            recomputed: s.model.last_recomputed,
            restored: s.model.last_restored,
            failing: super::newly_failing_features(s, &worked),
            warnings: WarnedFeature::changed(&warned, &s.model.results),
            note: [note(s), new_splits_note(s, &split)].into_iter().flatten().reduce(|a, b| format!("{a} {b}")),
            failing_joints: Vec::new(),
            notice: super::features::kept_separate_notice(s, id),
            param_warnings: Vec::new(),
        },
    )
}

/// Refuses an edit of `old` into `new` that puts a feature on a plane on a body's face that comes
/// after it in the timeline: it would be built where the plane was saved and stay there, not follow
/// the plane. That is `old` itself, or, where `old` is a plane that now stands on a face, what uses
/// it and comes before it. What a saved design has on such a plane already is not refused, so the
/// rest of that feature can be edited.
fn refuse_later_face_plane(doc: &Document, old: &Feature, new: &FeatureKind, cmd: &str) -> Result<()> {
    let had = old.kind.referenced_features();
    let picked = new.referenced_features().into_iter().filter(|used| !had.contains(used)).collect();
    if let Some(plane) = doc.later_face_plane(picked, old.id) {
        return Err(bad(cmd, format!("{plane} comes after {0} in the timeline and is on a face: move {0} after it first", old.name)));
    }
    if !matches!(new, FeatureKind::ConstructionPlane { .. }) {
        return Ok(());
    }
    let mut edited = doc.clone();
    if let Some(plane) = edited.feature_mut(old.id) {
        plane.kind = new.clone();
    }
    for user in doc.features.iter().take_while(|f| f.id != old.id) {
        let mut used = user.kind.referenced_features();
        used.retain(|plane| doc.later_face_plane(vec![*plane], user.id).is_none());
        if let Some(plane) = edited.later_face_plane(used, user.id) {
            return Err(bad(
                cmd,
                format!(
                    "{0} uses {1}, and {plane}, which would be on a face, comes after {0} in the timeline: move {0} after it first",
                    user.name, old.name
                ),
            ));
        }
    }
    Ok(())
}

type ConvertedBlend = (BlendTarget, BlendTarget, FeatureKind, Vec<String>);

/// Convert a Fillet or Chamfer `FeatureKind` into the requested (or opposite) blend kind, or
/// return the plain-English reason why the conversion is refused. Also returns any non-fatal
/// notices for fillet-only settings dropped when converting to a chamfer.
fn convert_blend_kind(kind: &FeatureKind, target: Option<BlendTarget>) -> std::result::Result<ConvertedBlend, String> {
    use solidcraft_doc::{FilletCorner, FilletFit, FilletOverflow, FilletStyle, FilletTurn};
    match kind {
        FeatureKind::Fillet {
            faces,
            edges,
            radius,
            body,
            style,
            fit,
            corner,
            setbacks,
            turn,
            tangent_chain,
            edge_radii,
            overflow: _,
            saved_radii: _,
        } => {
            let to = target.unwrap_or(BlendTarget::Chamfer);
            if to == BlendTarget::Fillet {
                return Err("feature is already a fillet".into());
            }
            if !faces.is_empty() {
                return Err("cannot convert a fillet picked by faces to a chamfer".into());
            }
            if !edge_radii.is_empty() {
                return Err("cannot convert a fillet with per-edge radii to a chamfer".into());
            }
            if !setbacks.is_empty() {
                return Err("cannot convert a fillet with corner setbacks to a chamfer".into());
            }
            if !fit.is_exact() {
                return Err("cannot convert a reduced or tapered fillet to a chamfer".into());
            }
            if !corner.is_rolling() {
                return Err("cannot convert a fillet with G2 corners to a chamfer".into());
            }
            let (distance2, flip) = match style {
                FilletStyle::Constant => (None, false),
                FilletStyle::AcrossChamfer => return Err("remove this fillet to restore the earlier chamfer".into()),
                FilletStyle::FullRound => return Err("cannot convert a full round to a chamfer".into()),
                FilletStyle::TwoDistance { distance2, flip } => (Some(distance2.clone()), *flip),
                FilletStyle::Chord => return Err("cannot convert a chord-length fillet to a chamfer".into()),
                FilletStyle::Curvature => return Err("cannot convert a curvature (G2) fillet to a chamfer".into()),
                FilletStyle::Variable { .. } => return Err("cannot convert a variable-radius fillet to a chamfer".into()),
                FilletStyle::Spline { .. } => return Err("cannot convert a spline-radius fillet to a chamfer".into()),
            };
            let mut warnings = Vec::new();
            match turn {
                FilletTurn::Auto => {}
                FilletTurn::Mitre => warnings.push("dropped fillet turn setting (`mitre`), which chamfer does not support".into()),
                FilletTurn::Swept => warnings.push("dropped fillet turn setting (`swept`), which chamfer does not support".into()),
            }
            Ok((
                BlendTarget::Fillet,
                BlendTarget::Chamfer,
                FeatureKind::Chamfer {
                    edges: edges.clone(),
                    distance: radius.clone(),
                    distance2,
                    angle: None,
                    flip,
                    body: body.clone(),
                    tangent_chain: *tangent_chain,
                    // Made now, so measured as a new chamfer is.
                    measure: solidcraft_doc::ChamferMeasure::NEW,
                    corner: solidcraft_doc::ChamferCorner::Mitre,
                    // As a new chamfer: past the far edge, which is also what `roll_past` asks.
                    overflow: FilletOverflow::NEW_CHAMFER,
                },
                warnings,
            ))
        }
        FeatureKind::Chamfer { edges, distance, distance2, angle, flip, body, tangent_chain, measure: _, corner, overflow: _ } => {
            let to = target.unwrap_or(BlendTarget::Fillet);
            if to == BlendTarget::Chamfer {
                return Err("feature is already a chamfer".into());
            }
            if angle.is_some() {
                return Err("cannot convert a distance-and-angle chamfer to a fillet".into());
            }
            let mut warnings = Vec::new();
            if *corner == solidcraft_doc::ChamferCorner::Chamfer {
                warnings.push("dropped chamfer corner setting (`chamfer`), which fillet does not support".into());
            }
            let style = match distance2 {
                Some(d2) => FilletStyle::TwoDistance { distance2: d2.clone(), flip: *flip },
                None => FilletStyle::Constant,
            };
            Ok((
                BlendTarget::Chamfer,
                BlendTarget::Fillet,
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: edges.clone(),
                    radius: distance.clone(),
                    body: body.clone(),
                    style,
                    fit: FilletFit::Exact,
                    corner: FilletCorner::Rolling,
                    setbacks: Vec::new(),
                    turn: FilletTurn::Auto,
                    tangent_chain: *tangent_chain,
                    edge_radii: Vec::new(),
                    overflow: FilletOverflow::NEW,
                    saved_radii: Vec::new(),
                },
                warnings,
            ))
        }
        _ => Err("only Fillet and Chamfer features can be converted".into()),
    }
}

/// If `kind` is a Fillet or Chamfer that cannot be converted in place to the opposite blend type,
/// returns the user-facing refusal reason (shared by `solid.convert_blend` and UI context menus).
pub fn convert_blend_refusal(kind: &FeatureKind) -> Option<String> {
    match kind {
        FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } => convert_blend_kind(kind, None).err(),
        _ => None,
    }
}

fn convert_blend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.convert_blend";
    let id = feature_id(s, p.get("feature"), cmd)?;
    let target = match p.get("target") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => match text.to_ascii_lowercase().as_str() {
            "fillet" => Some(BlendTarget::Fillet),
            "chamfer" => Some(BlendTarget::Chamfer),
            _ => return Err(bad(cmd, format!("`target` must be `fillet` or `chamfer`, not `{text}`"))),
        },
        Some(_) => return Err(bad(cmd, "`target` must be `fillet` or `chamfer`")),
    };
    let pos = s.doc.features.iter().position(|feat| feat.id == id).ok_or_else(|| bad(cmd, format!("no feature {id}")))?;
    let f = s.doc.features[pos].clone();
    let (from, to, new_kind, warnings) = convert_blend_kind(&f.kind, target).map_err(|why| bad(cmd, why))?;
    s.flush_deferred_edits();
    let worked = super::working_features(s);
    let prev_marker = s.doc.marker;
    let behind_marker = prev_marker.is_some_and(|m| m <= pos);
    let mut nf = f.clone();
    nf.kind = new_kind;
    if behind_marker {
        s.doc_mut().marker = Some(pos + 1);
    }
    if let Some(slot) = s.doc_mut().feature_mut(id) {
        *slot = nf;
    }
    s.refresh();
    let eval_err = s.model.result(id).and_then(|r| r.error.clone());
    if behind_marker {
        s.doc_mut().marker = prev_marker;
        s.refresh();
    }
    if let Some(e) = eval_err {
        return Err(EngineError::Other(e));
    }
    reply(
        cmd,
        ConvertBlendResult {
            feature: id,
            name: f.name,
            from,
            to,
            recomputed: s.model.last_recomputed,
            restored: s.model.last_restored,
            failing: super::newly_failing_features(s, &worked),
            warnings,
            failing_joints: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

/// Whether `set` sends the field at `path`, a dotted path into nested objects (`extent.to`).
fn sets_path(set: &Value, path: &str) -> bool {
    path.split('.').try_fold(set, |at, key| at.get(key)).is_some()
}

/// Complete a partial script pick without changing the stored selection type or reinterpreting
/// an existing index-and-point pair. Unlike Measure, selection keeps the exact face/edge index:
/// it must not merge a cylinder's patches or a circular rim's arcs into a different item.
pub(super) fn selection_item(s: &Session, value: Value) -> Result<Sel> {
    let (face, PartialPick { body, index, point }) = match read_item(value).map_err(|e| bad("select.set", e))? {
        SelectItem::Exact(sel) => return Ok(sel.in_edited_sketch(s)),
        SelectItem::Pick { face, pick } => (face, pick),
    };
    let state = s.world_state()?;
    let b = state.body(&body).ok_or_else(|| bad("select.set", format!("no body `{body}`")))?;
    let missing = || bad("select.set", format!("no {} of `{body}` at the given index or point", if face { "face" } else { "edge" }));
    let (index, point) = match (index, point) {
        (Some(index), None) => {
            let point = if face {
                solidcraft_doc::naming::face_spot(b, index).map(|spot| spot.point)
            } else {
                // The middle of the edge's exact curve (a mesh body's edge: of its polyline).
                b.body.edges(edge_chord(b)).ok().and_then(|edges| edges.into_iter().find(|e| e.index == index)).map(|e| e.mid)
            };
            (index, point.filter(|p| p.is_finite()).ok_or_else(missing)?)
        }
        (None, Some(point)) if point.is_finite() => {
            let index = if face {
                solidcraft_doc::appearance::face_index_at(b, point)
            } else {
                // Each edge drawn within its chord of the exact curve (a mesh body's: its polyline).
                let edges = b.body.edge_polylines(edge_chord(b)).map_err(|e| bad("select.set", e.to_string()))?;
                edges
                    .iter()
                    .enumerate()
                    .filter_map(|(index, edge)| {
                        let distance =
                            edge.windows(2).filter_map(|w| Some(point.dist_to_segment(*w.first()?, *w.get(1)?))).fold(f64::INFINITY, f64::min);
                        (distance <= solidcraft_doc::appearance::pick_tolerance(b)).then_some((index, distance))
                    })
                    .min_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map(|(index, _)| index)
            };
            (index.ok_or_else(missing)?, point)
        }
        _ => return Err(bad("select.set", "a face or edge needs an index or a finite point")),
    };
    Ok(if face { Sel::Face { body, index, point } } else { Sel::Edge { body, index, point } })
}

/// The chord an edge pick reads a body's edges at: two thousandths of its size, at least 1 µm, as
/// Fillet's edge picks read them.
pub(super) fn edge_chord(b: &solidcraft_doc::ModelBody) -> f64 {
    (b.body.size() * 2e-3).max(1e-3)
}

/// The most items a selection lists: `select.set` refuses more, and Select All lists the shown
/// bodies up to this many. Above it Select All selects them as a scope
/// ([`Session::selection_all_bodies`]) instead of a list.
pub(crate) const MAX_SELECTION: usize = 10_000;

/// Select All's bodies: the shown ones as a list, as always, up to [`MAX_SELECTION`]; `None` when
/// there are more, for the whole-body scope.
pub(crate) fn listed_bodies(shown: impl Iterator<Item = Sel>) -> Option<Vec<Sel>> {
    let listed: Vec<Sel> = shown.take(MAX_SELECTION + 1).collect();
    (listed.len() <= MAX_SELECTION).then_some(listed)
}

pub(super) fn select_set(s: &mut Session, p: &Value) -> Result<Value> {
    let items = p.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    if items.len() > MAX_SELECTION {
        return Err(bad("select.set", "too many items"));
    }
    let mut sel: Vec<Sel> = Vec::new();
    // The world's body names, read at the first item that names a body and then looked up, not
    // searched, per item (searching cost items × bodies). Nothing changes the session in the loop.
    let world: std::cell::OnceCell<Arc<solidcraft_doc::ModelState>> = std::cell::OnceCell::new();
    let names: std::cell::OnceCell<std::collections::HashSet<&str>> = std::cell::OnceCell::new();
    let origins: std::cell::OnceCell<std::collections::HashSet<&str>> = std::cell::OnceCell::new();
    let add = bool_(p, "add").unwrap_or(false);
    let mut cuts: Vec<Arc<crate::cut_face::CutFace>> = Vec::new();
    for it in items {
        let one = selection_item(s, it)?;
        match &one {
            Sel::Occurrence { path } => {
                s.occurrence_bodies(path, true).map_err(|e| bad("select.set", e.to_string()))?;
            }
            Sel::JointOrigin { name } => {
                let origins = origins.get_or_init(|| s.doc.assembly.origins.iter().map(|origin| origin.name.as_str()).collect());
                if !origins.contains(name.as_str()) {
                    return Err(bad("select.set", format!("no joint origin `{name}`")));
                }
            }
            // A selection may not name a body that isn't there: left selected it would delete
            // nothing, or the next body to take that name (#9737).
            other => {
                if let Some(name) = other.body_name() {
                    if world.get().is_none() {
                        let _ = world.set(s.world_state()?);
                    }
                    let names = names.get_or_init(|| {
                        #[cfg(test)]
                        select_set_probes::count(|c| c.bodies_visited += world.get().map_or(0, |w| w.bodies.len() as u64));
                        world.get().into_iter().flat_map(|w| w.bodies.iter().map(|b| b.name.as_str())).collect()
                    });
                    #[cfg(test)]
                    select_set_probes::count(|c| c.bodies_visited += 1);
                    if !names.contains(name) {
                        return Err(bad("select.set", format!("no body `{name}`")));
                    }
                }
            }
        }
        if one.cut().is_some() {
            let face = s.cut_face(&one).map_err(|e| bad("select.set", format!("no cut face there: {e}")))?;
            // Another point of a cut face that is listed is the same one.
            if matches!(one, Sel::CutFace { .. }) {
                if cuts.iter().any(|x| x.same(&face)) || add && s.selection.iter().any(|x| s.same_cut_face(x, &one)) {
                    continue;
                }
                cuts.push(face);
            }
        }
        if let Sel::Drawing { drawing, object } = &one
            && !s.selectable_in_drawing(*drawing, *object)
        {
            let object = solidcraft_doc::ids::encode(*object);
            return Err(bad("select.set", format!("the drawing open has no selectable object {object}")));
        }
        sel.push(one);
    }
    if add {
        if s.all_bodies_selected() {
            // Adding shown bodies to a whole-body selection changes nothing: the scope stays,
            // without listing its bodies. Anything else is added to the bodies it covers.
            if sel.iter().all(|x| matches!(x, Sel::Body { name } if s.body_visible(name))) {
                s.refresh_display();
                return reply("select.set", SelectSetResult { selected: s.selected_count()?, param_warnings: Vec::new() });
            }
            s.selection = s.selected_items()?;
        }
    } else {
        s.selection.clear();
    }
    // Named items replace the whole-body scope (only once every item checked out, so a refused
    // select leaves the selection as it was).
    s.selection_all_bodies = false;
    // An item already listed is not listed again: the listed items by hash, each new one compared
    // (`==`) with those of its hash only, not with the whole list (items²).
    let mut listed: std::collections::HashMap<u64, Vec<usize>> = std::collections::HashMap::new();
    for (at, x) in s.selection.iter().enumerate() {
        listed.entry(sel_hash(x)).or_default().push(at);
    }
    for x in sel {
        let same_hash = listed.entry(sel_hash(&x)).or_default();
        #[cfg(test)]
        select_set_probes::count(|c| c.items_compared += same_hash.len() as u64);
        if !same_hash.iter().any(|&at| s.selection.get(at) == Some(&x)) {
            same_hash.push(s.selection.len());
            s.selection.push(x);
        }
    }
    s.refresh_display();
    reply("select.set", SelectSetResult { selected: s.selection.len(), param_warnings: Vec::new() })
}

/// A hash of a selection item that agrees with its `==`: equal items hash the same. A point's
/// coordinates are hashed by their bits with `-0.0` as `0.0`, since the two are equal; a NaN is
/// equal to nothing, so its hash does not matter. The hash only sorts items into buckets: `==`
/// still decides whether two are the same.
fn sel_hash(x: &Sel) -> u64 {
    use std::hash::{Hash, Hasher};
    fn point(p: &cad_values::Vec3, h: &mut impl Hasher) {
        for v in [p.x, p.y, p.z] {
            (if v == 0.0 { 0 } else { v.to_bits() }).hash(h);
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(x).hash(&mut h);
    match x {
        Sel::Occurrence { path } => path.hash(&mut h),
        Sel::JointOrigin { name } => name.hash(&mut h),
        Sel::Plane { name, feature } | Sel::ConstructionPoint { name, feature } | Sel::Axis { name, feature } => (name, feature).hash(&mut h),
        Sel::Body { name }
        | Sel::SketchPoint { id: name }
        | Sel::SketchMidpoint { id: name }
        | Sel::SketchConstraint { id: name }
        | Sel::SketchPattern { id: name } => name.hash(&mut h),
        Sel::Edge { body, index, point: p } | Sel::Face { body, index, point: p } => {
            (body, index).hash(&mut h);
            point(p, &mut h);
        }
        Sel::Vertex { body, point: p } => {
            body.hash(&mut h);
            point(p, &mut h);
        }
        Sel::PointCloudPoint { cloud, index, point: p } => {
            (cloud, index).hash(&mut h);
            point(p, &mut h);
        }
        Sel::CutFace { body, plane, point: p } | Sel::CutEdge { body, plane, point: p } | Sel::CutVertex { body, plane, point: p } => {
            (body, plane).hash(&mut h);
            point(p, &mut h);
        }
        Sel::Feature { id } => id.hash(&mut h),
        Sel::Drawing { drawing, object } => (drawing, object).hash(&mut h),
        Sel::SketchCurve { id, sketch } => (id, sketch).hash(&mut h),
        Sel::PlacedSketchPoint { sketch, id, path } => (sketch, id, path).hash(&mut h),
        Sel::ExternalSketchCurve { sketch, id } | Sel::ExternalSketchPoint { sketch, id } => (sketch, id).hash(&mut h),
        Sel::Profile { sketch, index } => (sketch, index).hash(&mut h),
    }
    h.finish()
}

/// What `select.set` checks, counted per thread to prove its cost in tests: bodies visited to
/// check that a named body is there, and listed items compared with a new one.
#[cfg(test)]
pub(crate) mod select_set_probes {
    #[derive(Clone, Copy, Debug, Default)]
    pub(crate) struct Probes {
        pub bodies_visited: u64,
        pub items_compared: u64,
    }
    thread_local!(static PROBES: std::cell::Cell<Probes> = const { std::cell::Cell::new(Probes { bodies_visited: 0, items_compared: 0 }) });
    pub(crate) fn count(f: impl FnOnce(&mut Probes)) {
        PROBES.with(|p| {
            let mut c = p.get();
            f(&mut c);
            p.set(c);
        });
    }
    pub(crate) fn take() -> Probes {
        PROBES.with(|p| p.replace(Probes::default()))
    }
}

fn select_filter(_s: &mut Session, p: &Value) -> Result<Value> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        mode: String,
    }
    let request: Request = serde_json::from_value(p.clone()).map_err(|e| bad("select.filter", e.to_string()))?;
    let mode = SelectMode::parse(&request.mode).ok_or_else(|| bad("select.filter", "mode must be body, face or component"))?;
    reply("select.filter", SelectFilterResult { mode, param_warnings: Vec::new() })
}

fn select_same_look(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SameLookParams = serde_json::from_value(p.clone()).map_err(|e| bad("select.same_look", e.to_string()))?;
    let selected = s.selection.last();
    let name = request
        .body
        .as_deref()
        .or(match selected {
            Some(Sel::Body { name }) => Some(name.as_str()),
            Some(Sel::Face { body, .. }) => Some(body.as_str()),
            _ => None,
        })
        .ok_or_else(|| bad("select.same_look", "select an object or face"))?;
    let state = s.world_state()?;
    let body = state.body(name).ok_or_else(|| bad("select.same_look", "unknown object"))?;
    let face = request.face.or(match selected {
        Some(Sel::Face { body, index, .. }) if request.body.is_none() && body == name => Some(*index),
        _ => None,
    });
    if let Some(face) = face
        && face >= body.body.face_count()
    {
        return Err(bad("select.same_look", "unknown face"));
    }
    let look = face.map_or_else(|| s.doc.model_display_look(body), |face| s.doc.model_face_look(body, face));
    let items: Vec<_> =
        state.bodies.iter().filter(|b| s.doc.model_used_looks(b).contains(&look)).take(10_001).map(|b| Sel::Body { name: b.name.clone() }).collect();
    if items.len() > 10_000 {
        return Err(bad("select.same_look", "too many objects"));
    }
    select_set(s, &json!({"items":items}))
}

/// The kind of surface face `face` of `body` lies on, as Select Same Surface Type tells them apart:
/// what the kernel holds the face on, whatever its size, place or radius.
fn surface_type(body: &crate::kernel::Body, face: usize) -> SurfaceType {
    use solidcraft_kernel::{FaceSurface, FaceSurfaceKind};
    match solidcraft_kernel::face_surface_kind(body, face) {
        FaceSurfaceKind::Analytic(FaceSurface::Plane { .. }) => SurfaceType::Plane,
        FaceSurfaceKind::Analytic(FaceSurface::Cylinder { .. }) => SurfaceType::Cylinder,
        FaceSurfaceKind::Analytic(FaceSurface::Cone { .. }) => SurfaceType::Cone,
        FaceSurfaceKind::Analytic(FaceSurface::Sphere { .. }) => SurfaceType::Sphere,
        FaceSurfaceKind::Analytic(FaceSurface::Torus { .. }) => SurfaceType::Torus,
        FaceSurfaceKind::Spline | FaceSurfaceKind::Other => SurfaceType::Freeform,
    }
}

/// Select Same Surface Type (#18104): every face of a body on the same kind of surface as a picked
/// one, or on a named kind. Several selected faces each give their own body and kind.
fn select_same_surface(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.same_surface";
    if !p.is_object() {
        return Err(bad(CMD, "the parameters must be an object"));
    }
    let request: SameSurfaceParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let state = s.world_state()?;
    let body_named = |name: &str| {
        let body = state.body(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
        if body.body.is_mesh() {
            return Err(bad(CMD, format!("`{name}` is a mesh body: its triangles lie on no cylinder, cone or other surface")));
        }
        Ok(body)
    };
    let kind_of = |name: &str, face: usize| {
        let body = body_named(name)?;
        if face >= body.body.face_count() {
            return Err(bad(CMD, format!("`{name}` has no face {face}")));
        }
        Ok(surface_type(&body.body, face))
    };
    // The kinds wanted on each body, bodies in name order.
    let mut wanted: BTreeMap<String, Vec<SurfaceType>> = BTreeMap::new();
    match (request.body, request.face, request.kind) {
        (_, Some(_), Some(_)) => return Err(bad(CMD, "give a `face` or a `kind`, not both")),
        (Some(body), Some(face), None) => {
            let kind = kind_of(&body, face)?;
            wanted.insert(body, vec![kind]);
        }
        (None, Some(_), None) => return Err(bad(CMD, "name the `body` the face is on")),
        (Some(body), None, Some(kind)) => {
            wanted.insert(body, vec![kind]);
        }
        (body, None, kind) => {
            for sel in &s.selection {
                let (name, picked) = match sel {
                    Sel::Face { body, index, .. } => (body, Some(*index)),
                    // A selected body says where to look, not for what.
                    Sel::Body { name } if kind.is_some() => (name, None),
                    _ => continue,
                };
                if body.as_ref().is_some_and(|b| b != name) {
                    continue;
                }
                let one = match (kind, picked) {
                    (Some(kind), _) => kind,
                    (None, Some(face)) => kind_of(name, face)?,
                    (None, None) => continue,
                };
                let kinds = wanted.entry(name.clone()).or_default();
                if !kinds.contains(&one) {
                    kinds.push(one);
                }
            }
            if wanted.is_empty() {
                return Err(bad(CMD, "select a face, or name a `body` and a `face` or `kind`"));
            }
        }
    }
    let mut items: Vec<Sel> = Vec::new();
    for (name, kinds) in &wanted {
        let body = body_named(name)?;
        let faces: Vec<usize> = (0..body.body.face_count()).filter(|&i| kinds.contains(&surface_type(&body.body, i))).collect();
        if items.len() + faces.len() > MAX_SELECTION {
            return Err(bad(CMD, "more than 10,000 faces are of that kind"));
        }
        let spots = solidcraft_doc::naming::face_spots(body);
        // A face with no point to stand for it (a degenerate one) is left out.
        items.extend(faces.into_iter().filter_map(|index| {
            let point = spots.get(index)?.as_ref()?.point;
            point.is_finite().then(|| Sel::Face { body: name.clone(), index, point })
        }));
    }
    select_set(s, &json!({"items": items}))
}

/// Faces whose normals turn by no more than this many degrees across an edge meet tangentially:
/// such an edge is never sharp, whatever the threshold.
const TANGENT_DEG: f64 = 1.0;

/// The angle Select Sharp Edges takes when the call gives none (command search, a key, the menu).
const SHARP_DEG: f64 = 30.0;

fn select_sharp_edges(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.sharp_edges";
    if !p.is_object() {
        return Err(bad(CMD, "the parameters must be an object"));
    }
    let request: SharpEdgesParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let angle = request.angle_deg.unwrap_or(SHARP_DEG);
    if !(TANGENT_DEG..=179.0).contains(&angle) {
        return Err(bad(CMD, "`angle_deg` must be 1…179 degrees"));
    }
    let state = s.world_state()?;
    let bodies: Vec<&solidcraft_doc::ModelBody> = match request.body.as_deref() {
        Some(name) => {
            let body = state.body(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
            if body.body.is_mesh() {
                return Err(bad(CMD, format!("`{name}` is a mesh body: sharp edges are found on solid bodies")));
            }
            if body.is_surface() {
                return Err(bad(CMD, format!("`{name}` is a surface body: sharp edges are found on solid bodies")));
            }
            vec![body]
        }
        None => state.bodies.iter().filter(|b| !b.body.is_mesh() && !b.is_surface() && s.body_visible(&b.name)).collect(),
    };
    // The normal angle is judged on the faces' exact surfaces at stations along each edge's own
    // curve (the continuity analysis's measure), never on the mesh.
    let tolerances = crate::kernel::ContinuityTolerances { angle_deg: TANGENT_DEG, ..Default::default() };
    let convexity = request.convexity.unwrap_or(EdgeConvexity::Any);
    let min_angle = TANGENT_DEG.to_radians();
    let mut items = Vec::new();
    let mut unclassified = Vec::new();
    for body in bodies {
        let report = crate::kernel::seam_diagnostics(&body.body, &[], crate::kernel::DEFAULT_SAMPLES, tolerances)?;
        // Classify each sharp edge three ways (outward, inward, unknown) on the exact faces at the
        // least angle that is no tangent (the threshold itself is applied to `worst` below, on the
        // continuity analysis's points). Edges the kernel cannot classify go to `unclassified` and
        // never into either selection.
        let query = (convexity != EdgeConvexity::Any).then(|| solidcraft_kernel::query::Query::of(&body.body));
        let accept = query.is_some().then(|| (body.body.ray_tolerance().max(body.body.size() * 1e-9) * 10.0).max(1e-9));
        for seam in &report.seams {
            let worst = seam.normal_angle_deg.value;
            if seam.order.is_none() || !(worst > angle.max(TANGENT_DEG)) {
                continue;
            }
            if let (Some(q), Some(accept)) = (&query, accept) {
                let Some(outward) = q.sharp_edge_side(seam.edge, min_angle, accept) else {
                    unclassified.push(UnclassifiedEdge { body: body.name.clone(), edge: seam.edge });
                    continue;
                };
                if outward != (convexity == EdgeConvexity::Convex) {
                    continue;
                }
            }
            let Some(point) = seam.points.get(seam.points.len() / 2) else { continue };
            items.push(Sel::Edge { body: body.name.clone(), index: seam.edge, point: *point });
            if items.len() > 10_000 {
                return Err(bad(CMD, "more than 10,000 sharp edges: name a `body` or raise `angle_deg`"));
            }
        }
    }
    let add = request.add.unwrap_or(false);
    if add {
        // An edge already selected is the same edge whatever point it was picked at: the items'
        // points are the analysis's stations, not the user's.
        let picked =
            |body: &str, index: usize| s.selection.iter().any(|x| matches!(x, Sel::Edge { body: b, index: i, .. } if b == body && *i == index));
        items.retain(|x| !matches!(x, Sel::Edge { body, index, .. } if picked(body, *index)));
    }
    let mut reply = select_set(s, &json!({"items": items, "add": add}))?;
    if !unclassified.is_empty()
        && let Some(map) = reply.as_object_mut()
    {
        map.insert("unclassified".into(), serde_json::to_value(&unclassified).map_err(|e| bad(CMD, e.to_string()))?);
    }
    Ok(reply)
}

/// `select.edge_loop`: the loop of edges around one of an edge's faces, or round the opening of a
/// sheet that a free edge bounds, from the body's exact topology (#18094, #18126). See [`EdgeLoopParams`] for which face gives the loop.
fn select_edge_loop(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.edge_loop";
    let request: EdgeLoopParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let (name, edge) = match (request.body, request.edge) {
        (Some(body), Some(edge)) => (body, edge),
        (None, None) => s
            .selection
            .iter()
            .rev()
            .find_map(|x| match x {
                Sel::Edge { body, index, .. } => Some((body.clone(), *index)),
                _ => None,
            })
            .ok_or_else(|| bad(CMD, "select an edge, or give body and edge"))?,
        _ => return Err(bad(CMD, "give body and edge together")),
    };
    let state = s.world_state()?;
    let body = state.body(&name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
    let topology = body.body.topology();
    if topology.face_count() == 0 {
        return Err(bad(CMD, format!("`{name}` is a mesh body: it has no edge loops")));
    }
    let wanted = u32::try_from(edge).ok().filter(|_| edge < topology.edge_count()).ok_or_else(|| bad(CMD, format!("no edge {edge} of `{name}`")))?;
    let face_loops: BTreeMap<usize, Vec<TopoLoop>> = (0..topology.face_count()).map(|f| (f, topology.face_loops(f).unwrap_or_default())).collect();
    // Each face's loop that runs along the edge (a face holds an edge in one loop; a seam twice in it).
    let loops: Vec<(usize, &[(u32, bool)])> = face_loops
        .iter()
        .filter_map(|(&f, face)| {
            face.iter().find_map(|l| match l {
                TopoLoop::Edges(edges) if edges.iter().any(|(e, _)| *e == wanted) => Some((f, edges.as_slice())),
                _ => None,
            })
        })
        .collect();
    let chosen = match request.face {
        Some(face) => {
            loops.iter().find(|(f, _)| *f == face).ok_or_else(|| bad(CMD, format!("face {face} of `{name}` is not one of edge {edge}'s faces")))?
        }
        None => loops
            .iter()
            .max_by_key(|(f, _)| {
                let several_loops = face_loops.get(f).is_some_and(|face| face.len() > 1);
                (body.body.planar_face(*f).is_some(), several_loops, std::cmp::Reverse(*f))
            })
            .ok_or_else(|| bad(CMD, format!("edge {edge} of `{name}` bounds no face")))?,
    };
    let (face, used) = *chosen;
    // The free edge of a sheet: the opening it bounds, which runs on along the faces beside this
    // one, is what gets closed; the face round it is still there by `face` (#18126).
    let uses = edge_uses(&face_loops);
    let opening = (request.face.is_none() && uses.get(&edge).is_some_and(|u| u.len() == 1))
        .then(|| boundary_walks(&face_loops, &uses).into_iter().find(|walk| walk.contains(&edge)))
        .flatten();
    let mut edges: Vec<usize> = Vec::new();
    for e in opening.unwrap_or_else(|| used.iter().map(|(e, _)| *e as usize).collect()) {
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    drop(state);
    // With `add`, an edge already selected stays as it is, at the point it was picked: it is the
    // same body and edge index, so it is not added again at another point.
    let add = request.add.unwrap_or(false);
    let picked = |e: usize| s.selection.iter().any(|x| matches!(x, Sel::Edge { body, index, .. } if *body == name && *index == e));
    let items: Vec<Value> = edges.iter().filter(|e| !(add && picked(**e))).map(|e| json!({"type": "edge", "body": name, "index": e})).collect();
    let set = select_set(s, &json!({"items": items, "add": add}))?;
    let selected = set.get("selected").and_then(Value::as_u64).unwrap_or_default() as usize;
    reply(CMD, EdgeLoopResult { selected, face, edges, param_warnings: Vec::new() })
}

/// In an open sketch, every curve of it (construction ones too) and every point of it on no
/// curve, leaving out its origin and projected geometry; outside a sketch, every shown body.
fn select_all(s: &mut Session, p: &Value) -> Result<Value> {
    let request: crate::schema::select::SelectAllParams = crate::schema::read("select.all", p)?;
    // The drawing's sheet, unless the model has the focus (the Design workspace with a drawing open).
    let drawing = s.open_drawing.filter(|_| s.active_sketch.is_none() && !s.model_focus);
    if drawing.is_none() && request.sheet.is_some() {
        return Err(bad("select.all", "sheet: only with a drawing open"));
    }
    let mut whole_bodies = false;
    let all: Vec<Sel> = match (s.active_sketch, drawing) {
        (None, Some(open)) => {
            let d = s.drawing("select.all")?;
            let sheet = match &request.sheet {
                Some(named) => crate::drawing_scene::sheet_id(d, named, "select.all")?,
                None => d.sheets.first().map(|sheet| sheet.id).ok_or_else(|| bad("select.all", "the drawing open has no sheet"))?,
            };
            let on = d.on_sheet(sheet);
            on.views
                .iter()
                .chain(&on.dimensions)
                .chain(&on.balloons)
                .chain(&on.notes)
                .chain(&on.tags)
                .chain(&on.tables)
                .filter(|object| d.has_object(**object))
                .take(MAX_SELECTION + 1)
                .map(|object| Sel::Drawing { drawing: open, object: *object })
                .collect()
        }
        (active, _) => match active {
            Some(id) => {
                let sk = super::sketch_store::read(&s.doc, id)?;
                let own = sk.curves.iter().filter(|c| c.link.is_none());
                let on_curve = |q: usize| own.clone().any(|c| c.kind.uses(q));
                own.clone()
                    .map(|c| Sel::SketchCurve { id: c.id.clone(), sketch: None })
                    .chain(
                        sk.points
                            .iter()
                            .enumerate()
                            .filter(|(q, p)| p.link.is_none() && p.id != "origin" && !on_curve(*q))
                            .map(|(_, p)| Sel::SketchPoint { id: p.id.clone() }),
                    )
                    .take(MAX_SELECTION + 1)
                    .collect()
            }
            None => {
                // The shown bodies, listed, as on any design; past the cap a list would be refused
                // (and slow to show), so they are selected as a scope: see
                // `Session::selection_all_bodies`. Shown as the scope counts it: a hidden
                // placement, folder or group hides its bodies too.
                let st = s.world_state()?;
                match listed_bodies(st.bodies.iter().filter(|b| s.body_visible(&b.name)).map(|b| Sel::Body { name: b.name.clone() })) {
                    Some(listed) => listed,
                    None => {
                        whole_bodies = true;
                        Vec::new()
                    }
                }
            }
        },
    };
    if all.len() > MAX_SELECTION {
        return Err(bad("select.all", "too many items"));
    }
    s.selection = all;
    s.selection_all_bodies = whole_bodies;
    s.refresh_display();
    let selected = s.selected_count()?;
    reply("select.all", SelectSetResult { selected, param_warnings: Vec::new() })
}

fn select_mode(_s: &mut Session, p: &Value) -> Result<Value> {
    let mode = pick_mode(p.get("mode").unwrap_or(&Value::Null)).map_err(|e| bad("select.mode", e))?;
    reply("select.mode", SelectModeResult { mode, param_warnings: Vec::new() })
}

/// `select.dimensions_on_click`: check the request and echo it. The window applies it to its
/// preference; the session and the design are not changed.
fn dimensions_on_click(_s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.dimensions_on_click";
    let p = match p {
        Value::Null => json!({}),
        Value::Object(_) => p.clone(),
        _ => return Err(bad(CMD, "parameters must be an object")),
    };
    let request: DimensionsOnClickParams = serde_json::from_value(p).map_err(|e| bad(CMD, e.to_string()))?;
    reply(CMD, DimensionsOnClick { on: request.on, param_warnings: Vec::new() })
}

/// `select.mode`'s `mode`, with the handler's message for anything else.
pub(crate) fn pick_mode(v: &Value) -> std::result::Result<PickMode, String> {
    PickMode::deserialize(v).map_err(|_| "mode must be faces, bodies, features, parts, components or sketch".to_string())
}

fn select_parallel_edges(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.parallel_edges";
    if !p.is_object() {
        return Err(bad(CMD, "the parameters must be an object"));
    }
    let request: ParallelEdgesParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let selected = s.selection.iter().rev().find_map(|sel| match sel {
        Sel::Edge { body, index, .. } if request.body.as_ref().is_none_or(|b| b == body) => Some((body.clone(), *index)),
        _ => None,
    });
    let (name, index) = match (request.body, request.edge) {
        (Some(body), Some(edge)) => (body, edge),
        (None, Some(edge)) => (selected.map(|(body, _)| body).ok_or_else(|| bad(CMD, "name the `body` the edge is on"))?, edge),
        (_, None) => selected.ok_or_else(|| bad(CMD, "select a straight edge, or name a `body` and an `edge`"))?,
    };
    let state = s.world_state()?;
    let body = state.body(&name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
    if body.body.is_mesh() {
        return Err(bad(CMD, format!("`{name}` is a mesh body: parallel edges are found on solid bodies")));
    }
    let edges = body.body.edge_count();
    if edges > 100_000 {
        return Err(bad(CMD, "the body has more than 100,000 edges"));
    }
    if index >= edges {
        return Err(bad(CMD, format!("`{name}` has no edge {index}")));
    }
    let line = body.body.edge_line(index).ok_or_else(|| bad(CMD, format!("edge {index} of `{name}` is not straight")))?;
    let items: Vec<Sel> =
        (0..edges)
            .filter_map(|i| {
                let edge = body.body.edge_line(i)?;
                cad_geom::affine::directions_parallel(edge.direction.into(), line.direction.into(), cad_geom::affine::PARALLEL_ANGLE)
                    .then(|| Sel::Edge { body: name.clone(), index: i, point: edge.start.lerp(edge.end, 0.5) })
            })
            .collect();
    select_set(s, &json!({"items": items}))
}

/// Invert Selection (#18107): each kind of item, faces, edges and bodies, is swapped for the items
/// of that kind that are not selected. Faces and edges stay inside the bodies they belong to; a
/// body selected together with faces or edges of it is the body they invert in, not a body to
/// swap for the others. Bodies swap for the other shown bodies. Other items stay as they are.
fn select_invert(s: &mut Session, _p: &Value) -> Result<Value> {
    const MAX: usize = MAX_SELECTION;
    // Select All holds every shown body: inverted, nothing shown is left to select.
    if s.all_bodies_selected() {
        s.clear_selection();
        s.refresh_display();
        return reply("select.invert", SelectSetResult { selected: 0, param_warnings: Vec::new() });
    }
    let state = s.world_state()?;
    let mut picked_faces: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut picked_edges: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut bodies: Vec<&str> = Vec::new();
    let mut kept: Vec<Sel> = Vec::new();
    for sel in &s.selection {
        match sel {
            Sel::Face { body, index, .. } => picked_faces.entry(body.as_str()).or_default().push(*index),
            Sel::Edge { body, index, .. } => picked_edges.entry(body.as_str()).or_default().push(*index),
            Sel::Body { name } => bodies.push(name.as_str()),
            other => kept.push(other.clone()),
        }
    }
    // A body with some of its faces or edges selected is where those invert (triage on #18107).
    bodies.retain(|b| !picked_faces.contains_key(b) && !picked_edges.contains_key(b));
    if picked_faces.is_empty() && picked_edges.is_empty() && bodies.is_empty() {
        return Err(bad("select.invert", "select faces, edges or bodies to invert"));
    }
    let mut items: Vec<Value> = Vec::new();
    for (picked, face) in [(&picked_faces, true), (&picked_edges, false)] {
        for (name, indices) in picked {
            let Some(b) = state.body(name) else { continue };
            let count = if face { b.body.face_count() } else { b.body.edge_count() };
            let kind = if face { "face" } else { "edge" };
            for index in (0..count).filter(|i| !indices.contains(i)) {
                if kept.len() + items.len() >= MAX {
                    return Err(bad("select.invert", "too many items"));
                }
                items.push(json!({"type": kind, "body": name, "index": index}));
            }
        }
    }
    if !bodies.is_empty() {
        // Not the bodies the faces or edges invert in, and only bodies the view shows (a hidden
        // folder or occurrence hides its bodies too).
        let inverted_in = |name: &str| picked_faces.contains_key(name) || picked_edges.contains_key(name);
        for b in state.bodies.iter().filter(|b| !bodies.contains(&b.name.as_str()) && !inverted_in(&b.name) && s.body_visible(&b.name)) {
            if kept.len() + items.len() >= MAX {
                return Err(bad("select.invert", "too many items"));
            }
            items.push(json!({"type": "body", "name": b.name}));
        }
    }
    let mut sel = kept;
    for item in items {
        // An item with no point to stand for it (a degenerate face or edge) is left out.
        if let Ok(one) = selection_item(s, item)
            && !sel.contains(&one)
        {
            sel.push(one);
        }
    }
    // The kept items count too; refused, the selection stays as it was.
    if sel.len() > MAX {
        return Err(bad("select.invert", "too many items"));
    }
    s.selection = sel;
    s.selection_all_bodies = false;
    s.refresh_display();
    reply("select.invert", SelectSetResult { selected: s.selection.len(), param_warnings: Vec::new() })
}

fn select_clear(s: &mut Session, _p: &Value) -> Result<Value> {
    s.clear_selection();
    s.refresh_display();
    reply("select.clear", SelectClearResult { selected: 0, param_warnings: Vec::new() })
}

/// `select.boundary`: the edges round a set of faces, or a body's free edges, from the body's
/// exact topology (#18098). See [`crate::schema::select::BoundaryParams`].
fn select_boundary(s: &mut Session, p: &Value) -> Result<Value> {
    use std::collections::BTreeSet;
    const CMD: &str = "select.boundary";
    let request: crate::schema::select::BoundaryParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    // The body and its face set (None: every face of the body).
    let (name, faces): (String, Option<BTreeSet<usize>>) = match (request.body, request.faces) {
        (Some(body), faces) => (body, faces.map(|f| f.into_iter().collect())),
        (None, Some(_)) => return Err(bad(CMD, "give body with faces")),
        (None, None) => {
            let picked: Vec<(&String, usize)> = s
                .selection
                .iter()
                .filter_map(|x| match x {
                    Sel::Face { body, index, .. } => Some((body, *index)),
                    _ => None,
                })
                .collect();
            match picked.first() {
                Some((body, _)) if picked.iter().any(|(b, _)| b != body) => return Err(bad(CMD, "select faces of one body")),
                Some((body, _)) => ((*body).clone(), Some(picked.iter().map(|(_, f)| *f).collect())),
                None => {
                    let body = s
                        .selection
                        .iter()
                        .rev()
                        .find_map(|x| match x {
                            Sel::Body { name } => Some(name.clone()),
                            _ => None,
                        })
                        .ok_or_else(|| bad(CMD, "select faces or a body, or give body"))?;
                    (body, None)
                }
            }
        }
    };
    let state = s.world_state()?;
    let body = state.body(&name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
    let topology = body.body.topology();
    if topology.face_count() == 0 {
        return Err(bad(CMD, format!("`{name}` is a mesh body: it has no edge topology")));
    }
    let face_set = faces.is_some();
    let set: BTreeSet<usize> = match faces {
        Some(f) if f.is_empty() => return Err(bad(CMD, "faces is empty")),
        Some(f) => match f.iter().find(|i| **i >= topology.face_count()) {
            Some(i) => return Err(bad(CMD, format!("no face {i} of `{name}`"))),
            None => f,
        },
        None => (0..topology.face_count()).collect(),
    };
    let face_loops: BTreeMap<usize, Vec<TopoLoop>> = set.iter().map(|&f| (f, topology.face_loops(f).unwrap_or_default())).collect();
    let uses = edge_uses(&face_loops);
    let loops = boundary_walks(&face_loops, &uses);
    if loops.is_empty() {
        return Err(bad(CMD, if face_set { format!("the faces of `{name}` have no boundary") } else { format!("`{name}` has no free edges") }));
    }
    // A face's first loop is its outer loop (SMLib's form, which every B-rep body is imported
    // into); a walk made only of inner loops' edges goes round a hole or an island of the set.
    let is_hole = |walk: &Vec<usize>| walk.iter().all(|e| uses.get(e).and_then(|u| u.first()).is_some_and(|(_, l, _)| *l > 0));
    let keep_holes = !face_set || request.holes.unwrap_or(false);
    let (kept, left): (Vec<Vec<usize>>, Vec<Vec<usize>>) = loops.into_iter().partition(|walk| keep_holes || !is_hole(walk));
    if kept.is_empty() {
        return Err(bad(CMD, format!("the faces of `{name}` are bounded by holes only: give holes: true")));
    }
    let edges: Vec<usize> = kept.iter().flatten().copied().collect();
    let add = request.add.unwrap_or(false);
    // An edge already selected stays as it was picked (its pick point is part of the selection).
    let new: Vec<Value> = edges
        .iter()
        .filter(|e| !add || !s.selection.iter().any(|x| matches!(x, Sel::Edge { body, index, .. } if *body == name && index == *e)))
        .map(|e| json!({"type": "edge", "body": name, "index": e}))
        .collect();
    drop(state);
    let selected = if new.is_empty() {
        s.selection.len()
    } else {
        let set = select_set(s, &json!({"items": new, "add": add}))?;
        set.get("selected").and_then(Value::as_u64).unwrap_or_default() as usize
    };
    let result =
        crate::schema::select::BoundaryResult { selected, body: name, edges, loops: kept.len(), holes_left: left.len(), param_warnings: Vec::new() };
    reply(CMD, result)
}

/// The most the surface may turn across an edge that `select.region` goes on past, in radians
/// (40°): wide enough for walls that meet a few degrees off smooth and for shallow creases, and
/// short of a 45° chamfer and of a square rim, which end the region.
const REGION_TURN: f64 = 40.0 * std::f64::consts::PI / 180.0;

/// `select.tangent_faces`: a set of faces with every face that runs on from them smoothly, on the
/// body's exact surfaces (#18097). See [`crate::schema::select::TangentFacesParams`].
fn select_tangent_faces(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.tangent_faces";
    let request: crate::schema::select::TangentFacesParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    select_face_run(s, CMD, (request.body, request.faces), request.add, solidcraft_geom::TANGENT_CHAIN)
}

/// `select.region`: as [`select_tangent_faces`], going on past creases up to [`REGION_TURN`]. See
/// [`crate::schema::select::RegionParams`].
fn select_region(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.region";
    let request: crate::schema::select::RegionParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    select_face_run(s, CMD, (request.body, request.faces), request.add, REGION_TURN)
}

/// Select the faces `set` names (a body and faces of it; neither: the selected faces) with every
/// face reached from them across edges where the two faces meet within `angle` all along.
fn select_face_run(s: &mut Session, cmd: &'static str, set: (Option<String>, Option<Vec<usize>>), add: Option<bool>, angle: f64) -> Result<Value> {
    let (name, picked): (String, Vec<usize>) = match set {
        (Some(body), Some(faces)) => (body, faces),
        (None, None) => {
            let mut selected = s.selection.iter().filter_map(|x| match x {
                Sel::Face { body, index, .. } => Some((body, *index)),
                _ => None,
            });
            let (body, first) = selected.next().ok_or_else(|| bad(cmd, "select a face, or give body and faces"))?;
            let mut faces = vec![first];
            for (other, index) in selected {
                if other != body {
                    return Err(bad(cmd, "select faces of one body"));
                }
                faces.push(index);
            }
            (body.clone(), faces)
        }
        _ => return Err(bad(cmd, "give body and faces together")),
    };
    let state = s.world_state()?;
    let body = state.body(&name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    if body.body.is_mesh() {
        return Err(bad(cmd, format!("`{name}` is a mesh body: the faces that run on from a face are found on solid and surface bodies")));
    }
    if picked.is_empty() {
        return Err(bad(cmd, "faces is empty"));
    }
    let count = body.body.face_count();
    if let Some(i) = picked.iter().find(|i| **i >= count) {
        return Err(bad(cmd, format!("no face {i} of `{name}`")));
    }
    let (faces, undecided_edges) = solidcraft_kernel::tangent_face_chain_and_undecided(&body.body, &picked, angle)?;
    drop(state);
    // A face already selected stays as it was picked (its pick point is part of the selection).
    let mut kept: std::collections::HashMap<usize, &Sel> = std::collections::HashMap::new();
    for x in &s.selection {
        if let Sel::Face { body, index, .. } = x
            && *body == name
        {
            kept.entry(*index).or_insert(x);
        }
    }
    let items: Vec<Value> = faces
        .iter()
        .map(|f| match kept.get(f) {
            Some(kept) => json!(kept),
            None => json!({"type": "face", "body": name, "index": f}),
        })
        .collect();
    let set = select_set(s, &json!({"items": items, "add": add.unwrap_or(false)}))?;
    let selected = set.get("selected").and_then(Value::as_u64).unwrap_or_default() as usize;
    reply(cmd, crate::schema::select::TangentFacesResult { selected, body: name, faces, undecided_edges, param_warnings: Vec::new() })
}

/// Every use of an edge in the loops of a face set: (face, loop, place in the loop). One use is
/// the boundary; two are an edge between two faces of the set, or a seam of one face.
fn edge_uses(face_loops: &BTreeMap<usize, Vec<TopoLoop>>) -> BTreeMap<usize, Vec<(usize, usize, usize)>> {
    let mut uses: BTreeMap<usize, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (f, loops) in face_loops {
        for (l, lp) in loops.iter().enumerate() {
            if let TopoLoop::Edges(edges) = lp {
                for (i, (e, _)) in edges.iter().enumerate() {
                    uses.entry(*e as usize).or_default().push((*f, l, i));
                }
            }
        }
    }
    uses
}

/// The closed walks round the boundary of a face set: each boundary edge (one use in the set) is
/// followed by the next use round its face's loop; where that edge is inside the set, the walk
/// crosses to the edge's other use and goes on round that face's loop. So two loops that only
/// meet at a vertex are two walks. `uses` holds every use of an edge in the set's loops.
fn boundary_walks(face_loops: &BTreeMap<usize, Vec<TopoLoop>>, uses: &BTreeMap<usize, Vec<(usize, usize, usize)>>) -> Vec<Vec<usize>> {
    let loop_of = |f: usize, l: usize| match face_loops.get(&f).and_then(|face| face.get(l)) {
        Some(TopoLoop::Edges(edges)) => edges.as_slice(),
        _ => &[],
    };
    let edge_at = |(f, l, i): (usize, usize, usize)| loop_of(f, l).get(i).map(|(e, _)| *e as usize);
    let next = |(f, l, i): (usize, usize, usize)| (f, l, (i + 1) % loop_of(f, l).len().max(1));
    // Every step moves to another use, so a walk takes at most this many.
    let limit = uses.values().map(Vec::len).sum::<usize>() + 1;
    let mut seen: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut walks = Vec::new();
    for (start, first) in uses.iter().filter_map(|(e, u)| match u.as_slice() {
        [one] => Some((*e, *one)),
        _ => None,
    }) {
        if seen.contains(&start) {
            continue;
        }
        let mut walk = Vec::new();
        let mut at = first;
        for _ in 0..limit {
            let Some(edge) = edge_at(at) else { break };
            if !seen.insert(edge) {
                break;
            }
            walk.push(edge);
            // The use after this one, crossing inner edges to the face on their other side.
            let mut n = next(at);
            for _ in 0..limit {
                match edge_at(n).and_then(|e| uses.get(&e)).map(Vec::as_slice) {
                    Some([a, b]) => n = next(if *a == n { *b } else { *a }),
                    _ => break,
                }
            }
            // An edge used by three or more faces of the set ends the walk.
            if edge_at(n).and_then(|e| uses.get(&e)).map(Vec::len) != Some(1) {
                break;
            }
            at = n;
        }
        walks.push(walk);
    }
    walks
}

/// Features that worked in `before` and fail in `after`: (name, error). When `include_left_out`
/// is true, body patterns that newly leave out a source body they copied before are reported too
/// (so a timeline reorder cannot silently drop pattern copies with a warning and zero errors).
pub(super) fn newly_broken(
    before: &solidcraft_doc::Model,
    after: &solidcraft_doc::Model,
    include_left_out: &dyn Fn(u64) -> bool,
) -> Vec<(String, String)> {
    after
        .results
        .iter()
        .filter_map(|r| {
            let prev = before.result(r.id).filter(|b| b.error.is_none() && !b.skipped)?;
            if let Some(e) = r.error.clone() {
                return Some((r.name.clone(), e));
            }
            if !include_left_out(r.id) || r.skipped {
                return None;
            }
            let prev_left = prev.state.pattern_left_out(r.id);
            let after_left = r.state.pattern_left_out(r.id);
            if after_left.iter().any(|s| !prev_left.contains(s)) {
                let reason = r.warning.clone().unwrap_or_else(|| "a patterned body could not be copied".into());
                return Some((r.name.clone(), reason));
            }
            None
        })
        .collect()
}

/// [`newly_broken`] over the whole history, from `before` (the model of `before_doc`) to `after`
/// (the model of `after_doc`). With the history rolled back, the features after the marker are
/// evaluated too, on copies of the models (which share their cache): a delete made in the
/// rolled-back history that breaks them says so before it is made, rather than leaving error marks
/// that only show at the end of the timeline (#3471). A change that leaves them the same inputs
/// needs no such evaluation ([`only_constraints_changed`]).
pub(super) fn newly_broken_in_history(
    before_doc: &solidcraft_doc::Document,
    before: &solidcraft_doc::Model,
    after_doc: &solidcraft_doc::Document,
    after: &solidcraft_doc::Model,
) -> Vec<(String, String)> {
    newly_broken_in_history_with_left_out(before_doc, before, after_doc, after, false)
}

/// [`newly_broken_in_history`], or with `to_marker` in a delete's `p` only up to the history marker,
/// and the names of the features after it that this left unchecked: those that build something.
/// Building them again can take minutes, only to ask about the delete (#6958); moving the marker on
/// checks them.
pub(super) fn newly_broken_as_asked(
    p: &Value,
    before_doc: &solidcraft_doc::Document,
    before: &solidcraft_doc::Model,
    after_doc: &solidcraft_doc::Document,
    after: &solidcraft_doc::Model,
) -> (Vec<(String, String)>, Vec<String>) {
    if let Some(marker) = after_doc.marker
        && p.get("to_marker").and_then(Value::as_bool) == Some(true)
        && !only_constraints_changed(before_doc, before, after_doc, after)
    {
        let unchecked = after_doc.features.iter().skip(marker).filter(|f| !f.suppressed).map(|f| f.name.clone()).collect();
        return (newly_broken(before, after, &|_| false), unchecked);
    }
    (newly_broken_in_history(before_doc, before, after_doc, after), Vec::new())
}

fn newly_broken_in_history_with_left_out(
    before_doc: &solidcraft_doc::Document,
    before: &solidcraft_doc::Model,
    after_doc: &solidcraft_doc::Document,
    after: &solidcraft_doc::Model,
    include_left_out: bool,
) -> Vec<(String, String)> {
    // An Endplate Connector's empty name slots are the ends it skips (saying so) and the face
    // plates it hasn't, a Joint Plate's the plates and packers it doesn't make, and those of a feature
    // that names its bodies by pick the picks that make none: not copies a pattern dropped.
    let include_left_out = |id: u64| {
        include_left_out
            && !after_doc.feature(id).is_some_and(|f| {
                f.names_by_pick
                    || matches!(
                        f.kind,
                        solidcraft_doc::FeatureKind::FrameEndPlate { .. }
                            | solidcraft_doc::FeatureKind::FrameJointPlate { .. }
                            | solidcraft_doc::FeatureKind::FrameMember { .. }
                    )
            })
    };
    if (before_doc.marker.is_none() && after_doc.marker.is_none()) || only_constraints_changed(before_doc, before, after_doc, after) {
        return newly_broken(before, after, &include_left_out);
    }
    // Only a feature that fails after the change can be newly broken: when none does, the
    // history before it needn't be built again (#9917: each build ran every boolean after the
    // marker, half a minute on a large design).
    let after = whole_history(after_doc, after);
    if after.results.iter().all(|r| r.error.is_none() && (!include_left_out(r.id) || r.state.pattern_left_out(r.id).is_empty())) {
        return Vec::new();
    }
    newly_broken(&whole_history(before_doc, before), &after, &include_left_out)
}

/// `doc` built to the end of its history, the marker left out, on a copy of `model`.
fn whole_history(doc: &solidcraft_doc::Document, model: &solidcraft_doc::Model) -> solidcraft_doc::Model {
    let mut doc = doc.clone();
    doc.marker = None;
    // A copy keeps nothing on its own: it keeps what the model keeps, so a delete checked
    // ahead finds this build there when it runs (#9917).
    let mut copy = model.clone();
    copy.keep(model.kept());
    copy.evaluate(&doc);
    copy
}

/// Whether `after_doc` differs from `before_doc` only in sketch constraints and dimensions (and
/// model parameters nothing uses any more), every sketch whose constraints changed solving to
/// the same geometry, profiles and ends as before. The features after the marker are then built
/// from the same inputs, so evaluating the whole history twice would find nothing new (#7253):
/// deleting one dimension of a sketch with a long rolled-back history after it took minutes.
fn only_constraints_changed(
    before_doc: &solidcraft_doc::Document,
    before: &solidcraft_doc::Model,
    after_doc: &solidcraft_doc::Document,
    after: &solidcraft_doc::Model,
) -> bool {
    let without_constraints = |doc: &solidcraft_doc::Document| {
        let mut doc = doc.clone();
        for f in &mut doc.features {
            if let FeatureKind::Sketch { sketch, .. } = &mut f.kind {
                sketch.constraints.clear();
            }
        }
        doc
    };
    let (mut b, a) = (without_constraints(before_doc), without_constraints(after_doc));
    if b.params.iter().any(|p| !a.params.contains(p) && (!p.model || !after_doc.param_users(&p.name).is_empty())) {
        return false;
    }
    b.params.retain(|p| a.params.contains(p));
    if b != a {
        return false;
    }
    // What a later feature reads of a sketch: the solved geometry, its plane, profiles and ends.
    let solved = |model: &solidcraft_doc::Model, id: u64| {
        let r = model.result(id).filter(|r| !r.skipped && r.error.is_none())?;
        let s = r.state.sketch(id)?;
        let mut sketch = s.sketch.clone();
        sketch.constraints.clear();
        Some((s.plane, sketch, serde_json::to_value(&s.profiles).ok()?, s.ends.clone(), s.report.ok()))
    };
    before_doc.features.iter().zip(&after_doc.features).all(|(fb, fa)| match (&fb.kind, &fa.kind) {
        (FeatureKind::Sketch { sketch: sb, .. }, FeatureKind::Sketch { sketch: sa, .. }) if sb.constraints != sa.constraints => {
            solved(before, fb.id).is_some_and(|x| solved(after, fa.id).is_some_and(|y| x == y))
        }
        _ => true,
    })
}

// A Join consumes its tools. Moving a blend across it can change which body owns the
// very same edges. Only change the body scope if every persistent name survives on
// exactly one input (or, moving later, the joined result). Never repick by proximity.
fn blend_across_join(old: &Document, next: &mut Document, after: &solidcraft_doc::Model, from: usize, to: usize) -> Option<()> {
    let f = next.features.get_mut(to)?;
    let (body, edges) = match &mut f.kind {
        FeatureKind::Chamfer { body, edges, .. } | FeatureKind::Fillet { body, edges, .. } => (body, edges),
        _ => return None,
    };
    let owner = body.as_ref()?;
    if edges.is_empty() || f.edge_names.len() != edges.len() || f.edge_names.iter().any(String::is_empty) {
        return None;
    }
    let crossed = if to < from { old.features.get(to..from)? } else { old.features.get(from + 1..=to)? };
    let state = after.state_before(f.id);
    let mut found = None;
    for step in crossed {
        let FeatureKind::Combine { target, tools, operation: Operation::Join, keep_tools: false, placement, .. } = &step.kind else { continue };
        if !placement.is_empty() {
            continue;
        }
        let candidates = if to < from && owner == target {
            tools.as_slice()
        } else if to > from && tools.contains(owner) {
            std::slice::from_ref(target)
        } else {
            continue;
        };
        for candidate in candidates {
            let Some(b) = state.body(&candidate.0) else { continue };
            let names = solidcraft_doc::naming::edge_names(b);
            if f.edge_names.iter().all(|n| names.iter().filter(|x| solidcraft_doc::naming::edge_called(b, x, n)).count() == 1) {
                if found.is_some() {
                    return None;
                }
                found = Some(candidate.clone());
            }
        }
    }
    *body = Some(found?);
    f.edge_refs = solidcraft_doc::edge_refs(&state, body, &solidcraft_doc::plain(edges));
    Some(())
}

/// `next` with the chamfer or fillet `id`, moved from `from` to `to`, on the body that owns its
/// named edges there ([`blend_across_join`]), and `next`'s model rebuilt with it: when the blend
/// built before the move, fails after it, and builds on that body. Judged over the whole history,
/// as the move's check is, so a history marker that skips the blend changes nothing. `None` keeps
/// the move as asked, the blend on the body it had: a transfer that does not build is never kept,
/// even by a move made with `allow_errors`.
fn blend_moved_across_join(
    s: &Session,
    next: &Document,
    after: &solidcraft_doc::Model,
    id: u64,
    from: usize,
    to: usize,
) -> Option<(Document, solidcraft_doc::Model)> {
    if !matches!(next.features.get(to)?.kind, FeatureKind::Chamfer { .. } | FeatureKind::Fillet { .. }) {
        return None;
    }
    let rolled = s.doc.marker.is_some() || next.marker.is_some();
    let builds = |m: &solidcraft_doc::Model| m.result(id).is_some_and(|r| r.error.is_none() && !r.skipped);
    let whole;
    let moved_whole = if rolled {
        whole = whole_history(next, after);
        &whole
    } else {
        after
    };
    if !moved_whole.result(id).is_some_and(|r| r.error.is_some()) {
        return None;
    }
    let built = if rolled { builds(&whole_history(&s.doc, &s.model)) } else { builds(&s.model) };
    if !built {
        return None;
    }
    let mut moved = next.clone();
    blend_across_join(&s.doc, &mut moved, moved_whole, from, to)?;
    let mut rebuilt = after.clone();
    rebuilt.evaluate(&moved);
    let builds_now = if rolled { builds(&whole_history(&moved, &rebuilt)) } else { builds(&rebuilt) };
    builds_now.then_some((moved, rebuilt))
}

pub(super) fn reorder(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.reorder";
    let id = feature_id(s, p.get("feature"), cmd)?;
    let n = s.doc.features.len();
    let from = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "feature"))?;
    let (slot, named) = move_slot(s, p, &[id], cmd)?;
    // `position` is the feature's new index; a slot next to a named feature is counted with the
    // moved feature still in place, so one ahead of the slot ends up one index lower.
    let asked = if named && from < slot { slot - 1 } else { slot };
    // A position past the end means the last slot; the reply says so (#12140).
    let to = asked.min(n.saturating_sub(1));
    let capped = (asked != to).then(|| format!("position {asked} is past the end, so the last slot, {to}, was used"));
    let active = active_param(p, cmd)?;
    if from == to && active.is_none() {
        let why = capped.map_or_else(|| format!("it is already at position {to}"), |c| format!("{c}, where it already is"));
        let note = Some(format!("nothing moved: {why}"));
        return reply(
            cmd,
            TimelineReordered {
                feature: id,
                position: to,
                from,
                moved: false,
                note,
                broken: None,
                warnings: Vec::new(),
                failing_joints: Vec::new(),
                param_warnings: Vec::new(),
            },
        );
    }
    // Pin evaluated body names (including disambiguated suffixes) before reordering so moving a
    // later same-named component or import earlier does not renumber existing bodies.
    s.pin_timeline_body_names();
    let mut next = (*s.doc).clone();
    let f = next.features.remove(from);
    let name = f.name.clone();
    next.features.insert(to, f);
    sort_group_features(&mut next);
    require_contiguous_groups(&next, cmd)?;
    // Everything in the history that evaluated before must still evaluate.
    let mut after = s.model.clone();
    // The check becomes the session model. Carry the batch's results across the clone (#33072).
    after.keep(s.model.kept());
    after.evaluate(&next);
    if let Some((moved, rebuilt)) = blend_moved_across_join(s, &next, &after, id, from, to) {
        (next, after) = (moved, rebuilt);
    }
    let broken = newly_broken_in_history_with_left_out(&s.doc, &s.model, &next, &after, true);
    // `allow_errors`: made anyway, with what it broke said (#5962).
    let allow = allow_errors(p, cmd)?;
    // A feature put ahead of one it uses, which the build alone may not show (#9622).
    let ahead = ahead_of_what_they_use(&s.doc, &next);
    if broken.is_empty() && !ahead.is_empty() && !allow {
        return Err(bad(cmd, ahead_refusal(&format!("moving {name} to position {to}"), &ahead)));
    }
    // A move the build check refuses keeps its message: the features now ahead of what they use
    // are added only to what a move made with `allow_errors` reports.
    if !broken.is_empty() && !allow {
        // The moved feature itself failing: say why, and only when it moved earlier suggest that
        // it now comes before something it uses, such as an extrude ahead of its sketch (#12140).
        // Moved later, it fails for another reason, such as a feature that removed its body.
        if let Some((_, error)) = broken.iter().find(|(n, _)| *n == name) {
            let hint = if to < from {
                "; if it uses a feature that would now come after it, move that feature earlier first"
            } else {
                "; a feature it would now come after changes what it works on"
            };
            return Err(bad(cmd, format!("moving {name} to position {to} breaks {name} ({error}){hint}")));
        }
        let list: Vec<String> = broken.iter().map(|(n, e)| format!("{n} ({e})")).collect();
        return Err(bad(cmd, format!("moving {name} there breaks {}", list.join("; "))));
    }
    let broken = with_ahead(broken, &ahead);
    let marker = next.marker;
    place_marker(s, &mut next, &[id], active, cmd)?;
    // Never report a move that didn't happen (#12140): the reply gives where the feature is now.
    let now = next.feature_index(id).ok_or_else(|| bad(cmd, "feature"))?;
    if now != to {
        return Err(bad(cmd, format!("{name} would stay at position {now}, not {to}")));
    }
    if next != *s.doc {
        // The check evaluated the new order: keep its results, so setting the design doesn't
        // evaluate the moved part of the timeline a second time (#6186). Placing the marker
        // elsewhere makes them stale.
        if next.marker == marker {
            s.model = after;
        }
        *s.doc_mut() = next;
    }
    // With `active`, a feature left in place may still cross the history marker: say which.
    let stayed = (now == from).then(|| {
        let what = if s.doc.marker == marker { "nothing moved" } else { "only the history marker moved" };
        format!("{what}: {name} is already at position {now}")
    });
    let note: Vec<String> = [capped, stayed].into_iter().flatten().collect();
    let out = TimelineReordered {
        feature: id,
        position: now,
        from,
        moved: now != from,
        note: (!note.is_empty()).then(|| note.join("; ")),
        broken: allow.then(|| broken_features(&broken)),
        warnings: Vec::new(),
        failing_joints: Vec::new(),
        param_warnings: Vec::new(),
    };
    reply(cmd, out)
}

/// The optional `allow_errors` of a move: make it even when it breaks features that worked.
fn allow_errors(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("allow_errors") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(allow)) => Ok(*allow),
        Some(_) => Err(bad(cmd, "`allow_errors` must be true or false")),
    }
}

/// The features a move broke, as `[{feature, error}]`.
fn broken_features(broken: &[(String, String)]) -> Vec<BrokenFeature> {
    broken.iter().map(|(feature, error)| BrokenFeature { feature: feature.clone(), error: error.clone() }).collect()
}

/// The optional `active` of a move: whether the moved features end up before the history marker.
fn active_param(p: &Value, cmd: &str) -> Result<Option<bool>> {
    match p.get("active") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(active)) => Ok(Some(*active)),
        Some(_) => Err(bad(cmd, "`active` must be true or false")),
    }
}

/// Where a move goes: the insertion slot, counted before the `moving` features are taken out, and
/// whether `after` or `before` named it (#34381). `position` gives the slot as a number, which
/// means a place only in the order the caller read. `after` and `before` name a feature, by id or
/// name, found in the timeline as it is now, so the move lands next to that feature even when
/// the timeline changed since that read. A call gives exactly one of the three keys, and a
/// feature that moves can't be the place it goes.
fn move_slot(s: &Session, p: &Value, moving: &[u64], cmd: &str) -> Result<(usize, bool)> {
    let given: Vec<&str> = ["position", "after", "before"].into_iter().filter(|key| p.get(*key).is_some()).collect();
    let key = match given[..] {
        ["position"] => {
            let slot = num(p, "position").map(|x| x.max(0.0) as usize).ok_or_else(|| bad(cmd, "`position` must be a number"))?;
            return Ok((slot, false));
        }
        [key] => key,
        _ => return Err(bad(cmd, "give one of `position`, `after` or `before`")),
    };
    let anchor = match p.get(key) {
        Some(v @ (Value::Number(_) | Value::String(_))) => feature_id(s, Some(v), cmd)?,
        _ => return Err(bad(cmd, format!("`{key}` must be an id or name"))),
    };
    let index = s.doc.feature_index(anchor).ok_or_else(|| bad(cmd, format!("`{key}` names no feature in this timeline")))?;
    if moving.contains(&anchor) {
        let name = s.doc.features.get(index).map_or("it", |feature| feature.name.as_str());
        return Err(bad(cmd, format!("`{key}` names {name}, which this call moves: name a feature that stays in place")));
    }
    Ok((if key == "after" { index + 1 } else { index }, true))
}

/// With `active` given, put the history marker of the reordered `next` so the `moving` features
/// are active (before it) or rolled back (behind it) while every other feature keeps its state, in
/// the same step as the move. Refused when `position` puts them on the other side of it.
fn place_marker(s: &Session, next: &mut solidcraft_doc::Document, moving: &[u64], active: Option<bool>, cmd: &str) -> Result<()> {
    let Some(active) = active else { return Ok(()) };
    let n = s.doc.features.len();
    let was_active: std::collections::BTreeSet<u64> = s.doc.features.iter().take(s.doc.marker.unwrap_or(n)).map(|feature| feature.id).collect();
    let stays_active = |id: u64| if moving.contains(&id) { active } else { was_active.contains(&id) };
    let count = next.features.iter().filter(|feature| stays_active(feature.id)).count();
    if !next.features.iter().take(count).all(|feature| stays_active(feature.id)) {
        let side = if active { "before" } else { "behind" };
        return Err(bad(cmd, format!("`position` is not {side} the history marker, as `active: {active}` asks")));
    }
    next.marker = (count < next.features.len()).then_some(count);
    Ok(())
}

fn reorder_many(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.reorder_many";
    let ids = group_features(s, p, true, cmd)?;
    let (slot, _) = move_slot(s, p, &ids, cmd)?;
    let active = active_param(p, cmd)?;
    let allow = allow_errors(p, cmd)?;
    s.pin_timeline_body_names();
    let (next, ordered, broken, checked) = reorder_features(s, (*s.doc).clone(), &ids, slot, active, allow, cmd)?;
    if next != *s.doc {
        if let Some(model) = checked {
            s.model = model;
        }
        *s.doc_mut() = next;
    }
    let position = slot.min(s.doc.features.len());
    reply(
        cmd,
        TimelineReorderedMany {
            features: ordered,
            position,
            broken: allow.then(|| broken_features(&broken)),
            warnings: Vec::new(),
            failing_joints: Vec::new(),
            param_warnings: Vec::new(),
        },
    )
}

/// The reordered design, the moved features in order, and the model the move was checked on
/// (none when neither the order nor the history marker changed), for the caller to keep (#6186).
fn reorder_features(
    s: &Session,
    mut next: solidcraft_doc::Document,
    ids: &[u64],
    slot: usize,
    active: Option<bool>,
    allow_errors: bool,
    cmd: &str,
) -> Result<(solidcraft_doc::Document, Vec<u64>, Vec<(String, String)>, Option<solidcraft_doc::Model>)> {
    let n = next.features.len();
    let slot = slot.min(n);
    let selected: std::collections::BTreeSet<u64> = ids.iter().copied().collect();
    let ordered: Vec<u64> = next.features.iter().filter(|feature| selected.contains(&feature.id)).map(|feature| feature.id).collect();
    let before_slot = next.features.iter().take(slot).filter(|feature| selected.contains(&feature.id)).count();
    let insert_at = slot.saturating_sub(before_slot).min(n.saturating_sub(ordered.len()));

    let mut moving = Vec::new();
    next.features.retain(|feature| {
        if selected.contains(&feature.id) {
            moving.push(feature.clone());
            false
        } else {
            true
        }
    });
    next.features.splice(insert_at..insert_at, moving);
    sort_group_features(&mut next);
    let (next, broken, checked) = check_reorder(s, next, &ordered, active, allow_errors, "moving the selected features there", cmd)?;
    Ok((next, ordered, broken, checked))
}

/// `next`, the design with its features in a new order, with the history marker placed for the
/// `moving` features (see [`place_marker`]), what the order breaks, and the model it was checked on
/// (none when neither the order nor the history marker changed). Refused when it splits a folder
/// or, without `allow_errors`, when it breaks a feature; `what` says in the refusal what was moved.
fn check_reorder(
    s: &Session,
    mut next: Document,
    moving: &[u64],
    active: Option<bool>,
    allow_errors: bool,
    what: &str,
    cmd: &str,
) -> Result<(Document, Vec<(String, String)>, Option<solidcraft_doc::Model>)> {
    require_contiguous_groups(&next, cmd)?;
    let unchanged = s.doc.features.iter().map(|feature| feature.id).eq(next.features.iter().map(|feature| feature.id));
    let marker = next.marker;
    place_marker(s, &mut next, moving, active, cmd)?;
    if unchanged && next.marker == marker {
        return Ok((next, Vec::new(), None));
    }
    // From the session's own results: the features before the first one moved are kept, not
    // evaluated again from an empty model (#6186). Carry the batch across the clone as in reorder.
    let mut after = s.model.clone();
    after.keep(s.model.kept());
    after.evaluate(&next);
    let broken = if unchanged { Vec::new() } else { newly_broken_in_history_with_left_out(&s.doc, &s.model, &next, &after, true) };
    // A feature put ahead of one it uses, which the build alone may not show (#9622).
    let ahead = if unchanged { Vec::new() } else { ahead_of_what_they_use(&s.doc, &next) };
    if broken.is_empty() && !ahead.is_empty() && !allow_errors {
        return Err(bad(cmd, ahead_refusal(what, &ahead)));
    }
    // A move the build check refuses keeps its message; `allow_errors` reports both kinds.
    if !broken.is_empty() && !allow_errors {
        let list: Vec<String> = broken.iter().map(|(name, error)| format!("{name} ({error})")).collect();
        return Err(bad(cmd, format!("{what} breaks {}", list.join("; "))));
    }
    let broken = with_ahead(broken, &ahead);
    Ok((next, broken, Some(after)))
}

/// The features a reorder from `before` to `after` puts ahead of features they use, each with the
/// names of those it would come before: a pattern or mirror ahead of a feature it copies, a feature
/// ahead of its sketch, a plane ahead of the plane it is built on, a Move ahead of a construction it
/// carries or leaves. It reads every reference the design's reference walk records
/// ([`solidcraft_doc::FeatureKind::referenced_features`] and
/// [`solidcraft_doc::FeatureKind::referenced_feature_names`]). It does not see references by body
/// name or by persistent face or edge name (left to the build check, which finds a missing body or
/// face), nor sketch links to construction geometry (the walk skips sketches; such a link is marked
/// lost with a warning). Evaluating the new order does not always show these: a pattern whose seed
/// has not run yet builds the seed from its own inputs, so a pattern moved above its seed still
/// built, copying a boss that came after it (#9622). Only an order the move makes counts: a design
/// saved with a feature ahead of one it uses can still be reordered in other ways.
pub(super) fn ahead_of_what_they_use(before: &solidcraft_doc::Document, after: &solidcraft_doc::Document) -> Vec<(String, Vec<String>)> {
    let places = |doc: &solidcraft_doc::Document| -> std::collections::HashMap<u64, usize> {
        doc.features.iter().enumerate().map(|(k, f)| (f.id, k)).collect()
    };
    let (was, now) = (places(before), places(after));
    let newly_ahead = |user: u64, used: u64| match (was.get(&user), was.get(&used), now.get(&user), now.get(&used)) {
        (Some(a), Some(b), Some(c), Some(d)) => b < a && d > c,
        _ => false,
    };
    let mut out = Vec::new();
    for f in &after.features {
        // A name is found as `resolve_feature_name_in` finds it: the feature's own component first,
        // an exact name before the id it reads as (#9748, #11258), so a frame called "1" naming
        // itself is not feature 1. An ambiguous name is left to the build check.
        let named = f.kind.referenced_feature_names().into_iter().filter_map(|n| after.resolve_feature_name_in(&n, f.component).ok().map(|g| g.id));
        let mut used: Vec<u64> = f.kind.referenced_features().into_iter().chain(named).filter(|id| *id != f.id && newly_ahead(f.id, *id)).collect();
        used.sort_unstable_by_key(|id| now.get(id).copied());
        used.dedup();
        let used: Vec<String> = used.iter().filter_map(|id| after.feature(*id).map(|g| g.name.clone())).collect();
        if !used.is_empty() {
            out.push((f.name.clone(), used));
        }
    }
    out
}

/// "A and B" for a list of feature names.
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why a move that puts features ahead of features they use ([`ahead_of_what_they_use`]) is
/// refused, naming each pair.
fn ahead_refusal(moving: &str, ahead: &[(String, Vec<String>)]) -> String {
    let why: Vec<String> = ahead
        .iter()
        .map(|(user, used)| format!("{user} uses {}, so it must come after {}", and_list(used), if used.len() == 1 { "it" } else { "them" }))
        .collect();
    format!("{moving} would put a feature before one it uses: {}", why.join("; "))
}

/// `broken` with each feature of `ahead` it doesn't already name, for a move made with
/// `allow_errors` to report.
fn with_ahead(mut broken: Vec<(String, String)>, ahead: &[(String, Vec<String>)]) -> Vec<(String, String)> {
    for (user, used) in ahead {
        if !broken.iter().any(|(name, _)| name == user) {
            let verb = if used.len() == 1 { "comes" } else { "come" };
            broken.push((user.clone(), format!("it uses {}, which now {verb} after it", and_list(used))));
        }
    }
    broken
}

/// The edges a patch on edges, a boundary surface or an extension picks, each list with the body it is given
/// on, in the order their names are kept (`solidcraft_doc::surface_edge_picks`), after whether
/// they are picked where the bodies are shown. `None` for every other kind.
type SurfaceEdgePicks = (bool, Vec<(Option<String>, Vec<cad_values::Vec3>)>);

fn surface_edge_picks(kind: &FeatureKind) -> Option<SurfaceEdgePicks> {
    match kind {
        FeatureKind::Patch { body, edges, continuity, shown_pick, .. } => {
            let body = body.as_ref().map(|b| b.0.clone());
            Some((*shown_pick, vec![(body.clone(), solidcraft_doc::plain(edges)), (body, continuity.edges.iter().map(|e| e.edge.0).collect())]))
        }
        FeatureKind::SurfaceNetwork { u, v, .. } => {
            Some((false, u.iter().chain(v).map(|c| (c.body.as_ref().map(|b| b.0.clone()), solidcraft_doc::plain(&c.edges))).collect()))
        }
        FeatureKind::SurfaceExtend { body, edges, .. } => Some((false, vec![(Some(body.to_string()), solidcraft_doc::plain(edges))])),
        _ => None,
    }
}

/// The sheet edges a hem or a path flange is picked on, and its body. `None` for every other kind.
type SheetEdgePicks<'a> = (Vec<solidcraft_doc::Position>, &'a Option<solidcraft_doc::BodyName>);

fn sheet_edge_picks(kind: &FeatureKind) -> Option<SheetEdgePicks<'_>> {
    match kind {
        FeatureKind::SheetHem { edges, body, .. } => Some((edges.clone(), body)),
        FeatureKind::SheetPath { edge, body, .. } => Some((vec![*edge], body)),
        _ => None,
    }
}

/// The names a hem's or a path flange's picks have once `old` is edited into `kind`: `old`'s own
/// for a pick left where it was on its sheet, else the one in `fresh`. An edit window sends the
/// saved points back, where another edge may lie by now.
pub(super) fn sheet_pick_names(old: &Feature, kind: &FeatureKind, fresh: Vec<String>) -> Vec<String> {
    let (Some((now, body)), Some((was, was_body))) = (sheet_edge_picks(kind), sheet_edge_picks(&old.kind)) else { return fresh };
    let same_sheet = body.is_none() || was_body.is_none() || body == was_body;
    let names: Vec<String> = now
        .iter()
        .enumerate()
        .map(|(k, point)| {
            let kept = was.iter().position(|w| same_sheet && w.0.dist(point.0) < 1e-9).and_then(|k| old.edge_names.get(k));
            kept.filter(|n| !n.is_empty()).or_else(|| fresh.get(k)).cloned().unwrap_or_default()
        })
        .collect();
    if names.iter().all(String::is_empty) { Vec::new() } else { names }
}

/// The edge a `sheet.flange` input's key names: the persistent name of the edge its pick stored
/// (`Feature::edge_names`, `<face A>|<face B>`, #7990), length-prefixed so the key reads back
/// without parsing the name; or, for an edge with no name, its pick point exactly, the only key
/// such a reference has (docs/design/persistent-naming-proposal.md, change 1). Two picks are the
/// same edge when they name the same edge, never by how near their points are.
fn edge_token(names: &[String], k: usize, point: cad_values::Vec3) -> String {
    match names.get(k).filter(|n| !n.is_empty()) {
        Some(name) => format!("name{}:{name}", name.len()),
        None => format!("point:{},{},{}", point.x.to_bits(), point.y.to_bits(), point.z.to_bits()),
    }
}

/// A `sheet.flange` key's edge token (see [`edge_token`]) and what the key names after it.
fn split_edge_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("sheet.flange.edge")?;
    let end = if let Some(named) = rest.strip_prefix("name") {
        let (len, _) = named.split_once(':')?;
        "name".len() + len.len() + 1 + len.parse::<usize>().ok()?
    } else {
        rest.strip_prefix("point:")?;
        rest.find('.')?
    };
    Some((rest.get(..end)?, rest.get(end..)?.strip_prefix('.')?))
}

/// The edge and stretch (`from`, `to`) a `sheet.flange` segment input's key names:
/// `sheet.flange.edge<edge>.stretch<from bits>.<to bits>.<field>`. The stretch is the one the
/// feature's definition gives, so reordering the `edges` list or the segments moves no name onto
/// another stretch.
fn segment_span(key: &str) -> Option<(&str, f64, f64)> {
    let (edge, named) = split_edge_key(key)?;
    let mut parts = named.split('.');
    let from = f64::from_bits(parts.next()?.strip_prefix("stretch")?.parse::<u64>().ok()?);
    let to = f64::from_bits(parts.next()?.parse::<u64>().ok()?);
    Some((edge, from, to))
}

/// The edge a `sheet.flange` edge-level input belongs to, for the edge's own `angle` and `height`.
/// A segment input carries its stretch as well, so `segment_span` reads those; this reads only the
/// keys that name the edge itself.
fn edge_of_key(key: &str) -> Option<&str> {
    let (edge, named) = split_edge_key(key)?;
    matches!(named, "angle" | "height").then_some(edge)
}

/// How the key of a loft connector's place starts; the point's section follows.
const LOFT_CONNECTOR: &str = "loft.connector.section";

/// The section of the connector's point whose place a key from [`input_keys`] names.
fn connector_section(key: &str) -> Option<&str> {
    key.strip_prefix(LOFT_CONNECTOR)?.split('.').next()
}

/// The curves the connector of such a key joins.
fn connector_curves(key: &str) -> Option<&str> {
    key.strip_prefix(LOFT_CONNECTOR)?.split_once(" on ").map(|(_, curves)| curves)
}

/// What names each section of a loft in its connectors' keys: its sketch, so the names stay with
/// the sketch when the sections change places.
fn connector_section_names(kind: &FeatureKind) -> Vec<String> {
    let sketches: Vec<Option<u64>> = match kind {
        FeatureKind::Loft { sections, .. } => sections.iter().map(|s| Some(s.sketch.0)).collect(),
        FeatureKind::SurfaceLoft { sections, .. } => sections.iter().map(|s| s.body.is_none().then_some(s.sketch.0)).collect(),
        _ => Vec::new(),
    };
    let nth = |i: usize| sketches.iter().take(i).filter(|&other| Some(other) == sketches.get(i)).count();
    sketches.iter().enumerate().map(|(i, sketch)| format!("{}#{}", sketch.map_or("edges".into(), |id| id.to_string()), nth(i))).collect()
}

/// The keys of a feature's inputs. `sections` names a loft's sections ([`connector_section_names`]).
fn input_keys(kind: &FeatureKind, edge_names: &[String], sections: &[String]) -> Vec<(String, solidcraft_doc::expr::Kind)> {
    let mut keys: Vec<_> = kind.inputs().into_iter().map(|(label, _, unit)| (label.to_string(), unit)).collect();
    // The places of a loft's connectors all have one label (#44657). Key each to its section, the
    // curves its connector joins, and which of the connectors on those curves it is, of how many:
    // taking one away, or giving a place as a number, moves no name onto another place.
    if let FeatureKind::Loft { connectors, .. } | FeatureKind::SurfaceLoft { connectors, .. } = kind {
        let section = |s: usize| sections.get(s).cloned().unwrap_or_default();
        let curves = |c: &solidcraft_doc::LoftConnector| {
            let mut on: Vec<_> = c.points.iter().enumerate().map(|(s, p)| (section(s), p.curve.clone())).collect();
            on.sort();
            on
        };
        let mut places = Vec::new();
        for (c, connector) in connectors.iter().enumerate() {
            let on = curves(connector);
            let which = connectors.iter().take(c).filter(|other| curves(other) == on).count();
            let count = connectors.iter().filter(|other| curves(other) == on).count();
            for (s, point) in connector.points.iter().enumerate() {
                if matches!(point.at, solidcraft_doc::LoftConnectorAt::Expr(_)) {
                    places.push(format!("{LOFT_CONNECTOR}{}.{which} of {count} on {on:?}", section(s)));
                }
            }
        }
        let mut places = places.into_iter();
        for (key, _) in &mut keys {
            if key == "Connector (0 to 1)"
                && let Some(place) = places.next()
            {
                *key = place;
            }
        }
    }
    if let FeatureKind::Hole { references, .. } | FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. } = kind {
        // The walk emits each distance, then the two offsets for a circular reference.
        let reference_keys = references.iter().enumerate().flat_map(|(i, reference)| {
            let edge = edge_token(edge_names, i, reference.edge.0);
            let fields: &[&str] = if reference.circle.is_some() { &["circle.distance", "circle.x", "circle.y"] } else { &["distance"] };
            fields.iter().map(move |field| format!("reference.edge{edge}.{field}"))
        });
        let reference_inputs = keys.iter_mut().filter(|(label, _)| matches!(label.as_str(), "Reference distance" | "Offset X" | "Offset Y"));
        for ((key, _), reference_key) in reference_inputs.zip(reference_keys) {
            *key = reference_key;
        }
    }
    // Rotation labels repeat across groups. Key each to its path and unordered line set, also
    // in the canonical flat form, so deleting an earlier group cannot take the survivor's name.
    if let FeatureKind::FrameMember { path_sketch, .. } = kind {
        let mut rotations = solidcraft_doc::frame::member_groups(kind).into_iter().filter(|g| g.angle.is_some()).map(|mut g| {
            g.lines.sort();
            format!("frame.member.rotation.{path_sketch:?}.{:?}", g.lines)
        });
        for (key, _) in &mut keys {
            if key == "Rotation"
                && let Some(identity) = rotations.next()
            {
                *key = identity;
            }
        }
    }
    // A corner's gap is keyed by the corner's unordered line set, so taking one corner away
    // cannot give its name to a later corner's gap. The corners are walked before the frame's
    // own gap, so the first gaps are theirs.
    if let FeatureKind::FrameMember { corners, .. } = kind {
        let mut gaps = corners.iter().filter(|c| c.gap.is_some()).map(|c| {
            let mut lines: Vec<&str> = c.lines().collect();
            lines.sort_unstable();
            format!("frame.member.corner.{lines:?}")
        });
        for (key, _) in &mut keys {
            if key == "Gap"
                && let Some(identity) = gaps.next()
            {
                *key = identity;
            }
        }
    }
    if let FeatureKind::Fillet { style, .. } = kind {
        if let Some((key, _)) = keys.first_mut() {
            *key = "fillet.radius".into();
        }
        match style {
            solidcraft_doc::FilletStyle::Variable { mid, .. } => {
                for ((key, _), (position, _)) in keys.iter_mut().skip(2).zip(mid) {
                    *key = format!("fillet.mid.{}", position.to_bits());
                }
            }
            solidcraft_doc::FilletStyle::Spline { .. } => {
                for (i, (key, _)) in keys.iter_mut().enumerate().skip(1) {
                    *key = format!("fillet.control.{i}");
                }
            }
            solidcraft_doc::FilletStyle::TwoDistance { .. } => {
                if let Some((key, _)) = keys.get_mut(1) {
                    *key = "fillet.distance2".into();
                }
            }
            solidcraft_doc::FilletStyle::Constant
            | solidcraft_doc::FilletStyle::AcrossChamfer
            | solidcraft_doc::FilletStyle::FullRound
            | solidcraft_doc::FilletStyle::Chord
            | solidcraft_doc::FilletStyle::Curvature => {}
        }
    }
    // Every segment's angle and height has the same label ("Segment angle", "Segment height"), so
    // a name could only be matched by position: inserting, deleting or reordering stretches or
    // edges moved a named height onto another stretch (#5927, #5928). Each segment input is keyed
    // by the edge it is on (the persistent name its pick stored, see `edge_token`) and by the
    // stretch it describes (its `from` and `to`, exactly), so a name stays on its own stretch however
    // the list is reordered. An edge's own angle and height are keyed by the edge for the same
    // reason: reordering the edges moves no name onto another edge. The order is the walk's: an
    // edge's angle before its height before its segments, edges in order, and only the expressions
    // that carry a value.
    if let FeatureKind::SheetFlange { edges, .. } = kind {
        let mut edge_keys = Vec::new();
        let mut segment_keys = Vec::new();
        for (k, e) in edges.iter().enumerate() {
            let point = edge_token(edge_names, k, e.point.0);
            if e.angle.is_some() {
                edge_keys.push(format!("sheet.flange.edge{point}.angle"));
            }
            if e.height.is_some() {
                edge_keys.push(format!("sheet.flange.edge{point}.height"));
            }
            for s in &e.segments {
                let stretch = format!("sheet.flange.edge{point}.stretch{}.{}", s.from.to_bits(), s.to.to_bits());
                if s.angle.is_some() {
                    segment_keys.push(format!("{stretch}.angle"));
                }
                if s.height.is_some() {
                    segment_keys.push(format!("{stretch}.height"));
                }
                if let Some(relief) = &s.relief {
                    if relief.width.is_some() {
                        segment_keys.push(format!("{stretch}.relief_width"));
                    }
                    if relief.depth.is_some() {
                        segment_keys.push(format!("{stretch}.relief_depth"));
                    }
                }
            }
        }
        let mut next = edge_keys.into_iter();
        for (key, _) in keys.iter_mut() {
            if (key == "Edge angle" || key == "Edge height")
                && let Some(unique) = next.next()
            {
                *key = unique;
            }
        }
        let mut next = segment_keys.into_iter();
        for (key, _) in keys.iter_mut() {
            if matches!(key.as_str(), "Segment angle" | "Segment height" | "Segment relief width" | "Segment relief depth")
                && let Some(unique) = next.next()
            {
                *key = unique;
            }
        }
    }
    if let FeatureKind::CapturePosition { moves, .. } = kind {
        let mut occ_counts: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
        let mut pos = 0;
        for m in moves {
            let count = occ_counts.entry(m.occurrence).or_insert(0);
            let n = 3 + usize::from(m.angle.is_some());
            for (key, _) in keys.iter_mut().skip(pos).take(n) {
                *key = format!("capture_position.occ{}.{count}.{key}", m.occurrence);
            }
            *count += 1;
            pos += n;
        }
    }
    // A Joint Plate's member reaches and its own reach are all "Reach": key each member's to the
    // member and its joint (a chord runs through several), and the plate's apart, so reordering
    // joints or members, or dropping one, moves no name onto another reach. The walk gives the
    // members' (joint by joint), then the plate's.
    if let FeatureKind::FrameJointPlate { joints, .. } = kind {
        let mut reaches = joints
            .iter()
            .flat_map(|j| {
                let set = solidcraft_doc::joint_plate::member_set(j);
                let reaches = j.members.iter().filter(|m| m.reach.is_some());
                reaches.map(move |m| format!("joint_plate.member.{}:{}{JOINT_OF_REACH}{set:?}", m.member.feature.0, m.member.line))
            })
            .chain(std::iter::once("joint_plate.reach".to_string()));
        for (key, _) in &mut keys {
            if key == "Reach"
                && let Some(identity) = reaches.next()
            {
                *key = identity;
            }
        }
    }
    keys
}

/// Between the member and its joint's members in the key of a Joint Plate member's own reach.
const JOINT_OF_REACH: &str = ".reach in ";

/// Whether [`matching_input_names`] resolves missing edge names of `f` against the model before
/// it, which in a deferred batch run must first evaluate the edits before it.
fn input_names_read_model(f: &Feature) -> bool {
    let missing = |refs: &[solidcraft_doc::HoleReference]| (0..refs.len()).any(|i| f.edge_names.get(i).is_none_or(String::is_empty));
    match &f.kind {
        FeatureKind::SheetFlange { .. } => f.edge_names.is_empty(),
        FeatureKind::Hole { references, .. } | FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. } => missing(references),
        _ => false,
    }
}

/// Take out of the configuration table what is about inputs feature `old` had before its edit and has no more
/// (#43992): no row could be activated with their columns. Says what went.
fn drop_columns_of_lost_inputs(s: &mut Session, old: &Feature) -> Option<String> {
    let lost: Vec<String> = old.param_names.iter().filter(|name| !name.is_empty() && !s.doc.has_parameter(name)).cloned().collect();
    if lost.is_empty() || s.doc.configs.columns.is_empty() && s.doc.configs.rules.is_empty() {
        return None;
    }
    s.doc_mut().remove_configuration_inputs(&lost)
}

/// Carry names to the same inputs through a timeline edit or redefine. Empty slots need fresh names.
pub(super) fn matching_input_names(s: &Session, old: &Feature, new: &Feature) -> Vec<String> {
    // Older designs can have reference picks without stored edge names. Resolve the missing
    // names against the same model as the edit so both sides identify the edge the same way.
    let edge_names = |f: &solidcraft_doc::Feature| -> Vec<String> {
        let missing = |refs: &[solidcraft_doc::HoleReference]| (0..refs.len()).any(|i| f.edge_names.get(i).is_none_or(String::is_empty));
        let mut resolved = match &f.kind {
            FeatureKind::SheetFlange { edges, body, .. } if f.edge_names.is_empty() => {
                let points: Vec<_> = edges.iter().map(|e| e.point.0).collect();
                return solidcraft_doc::sheet::flange_edge_names_for(&s.doc, &s.model.state_before(old.id), body, f.component, &points);
            }
            FeatureKind::Hole { references, position, .. } if missing(references) => {
                let points: Vec<_> = references.iter().map(|reference| reference.edge.0).collect();
                solidcraft_doc::hole_reference::reference_edge_names(&s.model.state_before(old.id), position.0, &points)
            }
            FeatureKind::Cylinder { references, base, .. } | FeatureKind::Cone { references, base, .. } if missing(references) => {
                solidcraft_doc::hole_reference::cylinder_edge_names(&s.model.state_before(old.id), base, references)
            }
            _ => return f.edge_names.clone(),
        };
        resolved.resize_with(resolved.len().max(f.edge_names.len()), String::new);
        for (slot, stored) in resolved.iter_mut().zip(&f.edge_names) {
            if !stored.is_empty() {
                slot.clone_from(stored);
            }
        }
        resolved
    };
    let old_sections = connector_section_names(&old.kind);
    let new_sections = connector_section_names(&new.kind);
    // A section whose sketch is replaced by one that is new to the loft stands for the one before it.
    let sections: Vec<String> = new_sections
        .iter()
        .enumerate()
        .map(|(i, section)| match old_sections.get(i) {
            Some(before) if !old_sections.contains(section) && !new_sections.contains(before) => before.clone(),
            _ => section.clone(),
        })
        .collect();
    let old_keys = input_keys(&old.kind, &edge_names(old), &old_sections);
    let keys = input_keys(&new.kind, &edge_names(new), &sections);
    // Connectors on the same curves can change places in the list with the same keys.
    let connectors_changed = keys
        .iter()
        .zip(old.kind.inputs().iter().zip(new.kind.inputs().iter()))
        .any(|((key, _), (was, now))| connector_section(key).is_some() && was.1 != now.1);
    if old_keys == keys && !connectors_changed {
        let mut names = old.param_names.clone();
        names.resize(keys.len(), String::new());
        return names;
    }
    let new_inputs = new.kind.inputs();
    let mut old_inputs: Vec<_> = old_keys
        .into_iter()
        .zip(old.kind.inputs())
        .zip(&old.param_names)
        .map(|(((key, kind), (label, expression, _)), name)| (key, label, kind, name.clone(), expression))
        .collect();
    // Legacy flat edits have one rotation, even when their line selection or path sketch changes.
    // Grouped edits keep each rotation on its own lines, without a label-only fallback.
    let flat_rotation = matches!((&old.kind, &new.kind),
        (FeatureKind::FrameMember { groups: a, .. },
         FeatureKind::FrameMember { groups: b, .. }) if a.is_empty() && b.is_empty());
    // A pick that moved along its edge names the same edge, so the names on the edge and on its
    // stretches, and the expressions that read them, stay (#5927, #5928): the keys name the edge,
    // not where it was picked.
    let mut param_names: Vec<String> = vec![String::new(); keys.len()];
    // A connector's place that still has its expression keeps its name, wherever its connector is
    // in the list now: first at the same key, then on the same curves, then on the same section.
    let mut placed = vec![false; keys.len()];
    for pass in 0..3 {
        for (i, (key, _)) in keys.iter().enumerate() {
            let Some(section) = connector_section(key).filter(|_| !placed[i]) else { continue };
            let found = old_inputs.iter().position(|(old_key, _, _, _, expression)| {
                *expression == new_inputs[i].1
                    && match pass {
                        0 => old_key == key,
                        1 => connector_section(old_key) == Some(section) && connector_curves(old_key) == connector_curves(key),
                        _ => connector_section(old_key) == Some(section),
                    }
            });
            if let Some(k) = found {
                param_names[i] = old_inputs.remove(k).3.clone();
                placed[i] = true;
            }
        }
    }
    for (i, (key, kind)) in keys.iter().enumerate() {
        if placed[i] {
            continue;
        }
        if let Some(k) = old_inputs.iter().position(|(old_key, _, old_kind, _, _)| old_kind == kind && old_key == key) {
            param_names[i] = old_inputs.remove(k).3.clone();
        }
    }
    let requires_exact_key = |key: &str| {
        edge_of_key(key).is_some()
            || connector_section(key).is_some()
            || key.starts_with("capture_position.")
            || key.starts_with("reference.edge")
            || key.starts_with("frame.member.corner.")
            || key.starts_with("joint_plate.")
    };
    // A name follows the material it was given to, not the order of the list. When a segment input's
    // key misses (a stretch deleted or merged, so the survivor's fractions are new), it is matched to
    // the old input of the same label and kind that carries the same expression first: the survivor
    // still has the value it had. Only then does the greatest span overlap on the same edge carry a
    // name. A deleted stretch's name never lands on a stretch whose value came from elsewhere
    // (#5927, #5928). An edge's own angle or height is keyed by its edge, so an edge deleted and
    // another inserted in one redefine move no name across.
    for (i, (key, kind)) in keys.iter().enumerate() {
        if !param_names[i].is_empty() {
            continue;
        }
        if let Some((edge, from, to)) = segment_span(key) {
            let mut best: Option<(usize, bool, f64)> = None;
            for (k, (old_key, old_label, old_kind, _, old_expression)) in old_inputs.iter().enumerate() {
                if *old_label != new_inputs[i].0 || old_kind != kind {
                    continue;
                }
                let Some((old_edge, old_from, old_to)) = segment_span(old_key) else { continue };
                // On the same edge only.
                if old_edge != edge {
                    continue;
                }
                let same_value = *old_expression == new_inputs[i].1;
                let overlap = (old_to.min(to) - old_from.max(from)).max(0.0);
                if !same_value && overlap <= 1e-9 {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((_, best_value, best_overlap)) => (same_value && !best_value) || (same_value == best_value && overlap > best_overlap),
                };
                if better {
                    best = Some((k, same_value, overlap));
                }
            }
            if let Some((k, _, _)) = best {
                param_names[i] = old_inputs.remove(k).3.clone();
            }
            // No old input of this edge carries the stretch's value or overlaps it: the
            // constructor's own name stays, rather than another stretch's.
            continue;
        }
        // A Joint Plate member's own reach whose joint gained or lost a member is still that
        // member's: the joints that kept their members have taken theirs by now.
        if let Some((member, _)) = key.split_once(JOINT_OF_REACH)
            && let Some(k) = old_inputs.iter().position(|(old_key, ..)| old_key.split_once(JOINT_OF_REACH).is_some_and(|(m, _)| m == member))
        {
            param_names[i] = old_inputs.remove(k).3.clone();
            continue;
        }
        // An edge's own angle or height whose key missed is on an edge the old feature did not
        // have: it keeps the constructor's name, and a deleted edge's name never lands on it
        // (#5927, #5928).
        if requires_exact_key(key) {
            continue;
        }
        if key.starts_with("frame.member.rotation.") && !flat_rotation {
            continue;
        }
        // Only inputs whose key names no edge are left: a label and a kind are all they carry, so
        // one of them is matched by those alone.
        if let Some(k) = old_inputs.iter().position(|(old_key, old_label, old_kind, _, _)| {
            *old_label == new_inputs[i].0
                && old_kind == kind
                && segment_span(old_key).is_none()
                && !requires_exact_key(old_key)
                && (flat_rotation || !old_key.starts_with("frame.member.rotation."))
        }) {
            param_names[i] = old_inputs.remove(k).3.clone();
        }
    }
    param_names
}

/// Whether `old` is a revolve whose To reference no longer finds what it names, such as a
/// construction plane deleted after the revolve was made.
fn revolve_reference_gone(s: &Session, old: &Feature) -> bool {
    let FeatureKind::Revolve { to_ref: Some(r), .. } = &old.kind else { return false };
    let (vals, _) = s.doc.param_values();
    solidcraft_doc::construct::object_at_in(&s.doc, &vals, &s.model.state(), old.component, r).is_err()
}

/// An extrude's To, From and second side's To references, and a revolve's or a hole's To
/// reference (#8527), through an edit. The Extrude, Revolve and Hole dialogs reopen a reference as
/// the point stored with it and send that point back unchanged: the same point keeps the
/// reference, so the feature still follows it. Another point replaces it. An edit that gives a
/// reference itself, or clears it, says what it is: `given` holds that for To, From and the second
/// side's To. A point that keeps its reference names no face, so the name made for it goes.
/// `new`'s names must already follow `new`'s picks as they are before the references come back.
fn keep_object_refs(old: &Feature, new: &mut Feature, given: [bool; 3]) {
    let same =
        |x: Option<solidcraft_doc::FacePick>, y: Option<solidcraft_doc::FacePick>| matches!((x, y), (Some(x), Some(y)) if x.0.dist(y.0) < 1e-6);
    match (&old.kind, &mut new.kind) {
        (FeatureKind::Extrude { extent: a, .. }, FeatureKind::Extrude { extent: b, .. })
        | (FeatureKind::SurfaceExtrude { extent: a, .. }, FeatureKind::SurfaceExtrude { extent: b, .. }) => {
            let named = b.named_picks();
            if !given[0] {
                b.to_ref = if same(a.to, b.to) { a.to_ref.clone() } else { None };
            }
            if !given[1] {
                b.from_ref = if same(a.from, b.from) { a.from_ref.clone() } else { None };
            }
            if !given[2] {
                b.to2_ref = if same(a.to2, b.to2) { a.to2_ref.clone() } else { None };
            }
            let now = b.named_picks();
            // The names follow the picks: To, From, then the second side's To. The last slot first,
            // so the slots before it stay put.
            let from_at = usize::from(named[0]);
            let to2_at = from_at + usize::from(named[1]);
            if named[2] && !now[2] && to2_at < new.face_names.len() {
                new.face_names.remove(to2_at);
            }
            if named[1] && !now[1] && from_at < new.face_names.len() {
                new.face_names.remove(from_at);
            }
            if named[0] && !now[0] && !new.face_names.is_empty() {
                new.face_names.remove(0);
            }
        }
        (FeatureKind::Revolve { to: a, to_ref: was, .. }, FeatureKind::Revolve { to: b, to_ref: is, .. }) if !given[0] => {
            let named = b.is_some() && is.is_none();
            *is = if same(*a, *b) { was.clone() } else { None };
            // A revolve's only face pick is `to`, so its name is the first.
            if named && is.is_some() && !new.face_names.is_empty() {
                new.face_names.remove(0);
            }
        }
        (FeatureKind::Hole { to: a, to_ref: was, .. }, FeatureKind::Hole { to: b, to_ref: is, points, .. }) if !given[0] => {
            let named = is.is_none() && b.is_some();
            *is = if same(*a, *b) { was.clone() } else { None };
            // The names follow the picks: the position, when it is one, then To.
            let to_at = usize::from(points.is_none());
            if named && is.is_some() && to_at < new.face_names.len() {
                new.face_names.remove(to_at);
            }
        }
        _ => {}
    }
}

/// An old design's From Object keeps starting at the face's level (`from_level`) through an edit
/// that keeps its From face: the same pick, or a pick of a face on the same plane, found as the
/// build finds it in the model before the feature. A From picked on another plane is a new
/// choice, so it starts on that face, as a new extrude does. So does an edit that takes To Object
/// off: a design saved with From and To since format 58 is marked only because To used to keep
/// its From at the face's level (#18825), and without To a new extrude starts on the face.
/// `after`'s face names and picked placements must already be its own.
fn keep_from_level_on_the_same_face(s: &Session, before: &Feature, after: &mut Feature) {
    let FeatureKind::Extrude { extent: was, .. } = &before.kind else {
        return;
    };
    let to_removed = was.to.is_some() && matches!(&after.kind, FeatureKind::Extrude { extent, .. } if extent.to.is_none());
    let keep = was.from_level && !to_removed && solidcraft_doc::same_extrude_from_face(&s.doc, &s.model.state_before(before.id), before, after);
    if let FeatureKind::Extrude { extent, .. } = &mut after.kind {
        extent.from_level = keep;
    }
}

/// Keep an older design's extended To on the face its pick snapped to through edits that keep the
/// same To pick; a new pick takes the face that ends the cut.
fn keep_to_snapped_face_on_the_same_pick(before: &Feature, after: &mut Feature) {
    let FeatureKind::Extrude { extent: was, .. } = &before.kind else { return };
    if let FeatureKind::Extrude { extent, .. } = &mut after.kind {
        extent.to_snapped_face = was.to_snapped_face && was.to == extent.to;
    }
}

/// Keep an older design's To Object without a name for its end through edits that leave it To Object:
/// the features after it hold the names that gave the body's faces.
fn keep_to_guessed_end(before: &Feature, after: &mut Feature) {
    let FeatureKind::Extrude { extent: was, .. } = &before.kind else { return };
    if let FeatureKind::Extrude { extent, .. } = &mut after.kind {
        extent.to_guessed_end = was.to_guessed_end && extent.to.is_some();
    }
}

/// Keep an older curved start through edits that keep the same From face.
fn keep_from_curved_level_on_the_same_face(s: &Session, before: &Feature, after: &mut Feature) {
    let FeatureKind::Extrude { extent: was, .. } = &before.kind else { return };
    let keep = was.from_curved_level && solidcraft_doc::same_extrude_from_face(&s.doc, &s.model.state_before(before.id), before, after);
    if let FeatureKind::Extrude { extent, .. } = &mut after.kind {
        extent.from_curved_level = keep;
    }
}

/// A Morph edited to another base or target body, with its face points as they were: the saved name
/// is of a face of the body it had, so the face at the point on the new body is named instead. It is
/// left to its point where the model before the Morph isn't built, and where it had no name.
fn name_morph_references_on_their_new_bodies(s: &mut Session, before: &Feature, after: &mut Feature, unbuilt: bool) -> Result<()> {
    if !matches!(after.kind, FeatureKind::SurfaceMorph { .. }) {
        return Ok(());
    }
    let moved: Vec<usize> = (0..after.face_names.len())
        .filter(|&slot| {
            let named = after.face_names.get(slot).is_some_and(|name| !name.is_empty());
            named && after.kind.face_slot_body(slot) != before.kind.face_slot_body(slot)
        })
        .collect();
    if moved.is_empty() {
        return Ok(());
    }
    let names = if unbuilt {
        Vec::new()
    } else {
        s.flush_deferred_edits_checked()?;
        let state = s.model.state_before(after.id);
        solidcraft_doc::face_point_names(&s.doc, &state, &after.kind, after.component)?
    };
    for slot in moved {
        if let Some(name) = after.face_names.get_mut(slot) {
            *name = names.get(slot).cloned().unwrap_or_default();
        }
    }
    Ok(())
}

/// A Scale keeps its thread-record marker through an edit or a redefine, in both directions: the
/// format step sets it on a Scale saved before scaled bodies dropped their thread records, and no
/// command sets or clears it.
fn keep_scale_thread_records(before: &Feature, after: &mut Feature) {
    if let (FeatureKind::Scale { keeps_thread_records: was, .. }, FeatureKind::Scale { keeps_thread_records, .. }) = (&before.kind, &mut after.kind) {
        *keeps_thread_records = *was;
    }
}

/// An old design's To, From and To2 picks keep their older reading (`pick_clamped`: moved clear of the
/// face's edges) through an edit or a redefine that keeps every one of them as it was; a pick made again
/// is a new pick, kept exactly where it was made, as a new extrude's is.
fn keep_pick_clamped_for_the_same_picks(before: &Feature, after: &mut Feature) {
    let FeatureKind::Extrude { extent: was, .. } = &before.kind else { return };
    if let FeatureKind::Extrude { extent, .. } = &mut after.kind {
        extent.pick_clamped = was.pick_clamped && extent.to == was.to && extent.from == was.from && extent.to2 == was.to2;
    }
}

/// A loft's saved connectors taken at the nearest place of a section (`nearest`) stay so through an
/// edit or a redefine that leaves them and the sections as they were, so the loft keeps its shape;
/// one given anew, or on other sections, is on the curve it names.
pub(super) fn keep_connectors_nearest_for_the_same_points(before: &FeatureKind, after: &mut FeatureKind) {
    let (same, was, now) = match (before, after) {
        (FeatureKind::Loft { sections: s0, connectors: c0, .. }, FeatureKind::Loft { sections, connectors, .. }) => (s0 == sections, c0, connectors),
        (FeatureKind::SurfaceLoft { sections: s0, connectors: c0, .. }, FeatureKind::SurfaceLoft { sections, connectors, .. }) => {
            (s0 == sections, c0, connectors)
        }
        _ => return,
    };
    // `timeline.edit` carries the old connectors over with their marks, so other sections clear them.
    for c in now {
        c.nearest = same && was.iter().any(|w| w.nearest && w.points == c.points);
    }
}

/// A reduced fillet that keeps the radii another version saved it with (`saved_radii`) keeps them
/// through an edit or a redefine that leaves its radius, its fit and how many edges are picked as
/// they were. Which edges the picks take is not compared here, since a window sends another point
/// of the same edge: the rebuild uses the radii only where it rounds edges of the shape they were
/// saved for ([`solidcraft_doc::SavedRadii`]). True where they were dropped.
fn keep_saved_radii_for_the_same_round(s: &Session, before: &Feature, after: &mut Feature) -> bool {
    let FeatureKind::Fillet { faces: f0, edges: e0, radius: r0, style: s0, fit: t0, turn: u0, tangent_chain: c0, saved_radii: saved, .. } =
        &before.kind
    else {
        return false;
    };
    if saved.is_empty() {
        return false;
    }
    let FeatureKind::Fillet { faces, edges, radius, style, fit, turn, tangent_chain, saved_radii, .. } = &mut after.kind else { return true };
    // The radius by its value: `5` and `5 mm` ask for the same round.
    let length = |e: &str| super::features::built_length(s, e).ok();
    let same = faces.len() == f0.len()
        && edges.len() == e0.len()
        && (radius == r0 || length(radius).is_some_and(|r| length(r0) == Some(r)))
        && (&*style, &*fit, &*turn, &*tangent_chain) == (s0, t0, u0, c0);
    *saved_radii = if same { saved.clone() } else { Vec::new() };
    !same
}

/// What an edit that dropped a fillet's saved radii says.
fn saved_radii_dropped_note(name: &str) -> String {
    format!("{name} had kept the smaller radius it was saved with; this edit changes it, so it now gets the size this version builds")
}

/// A loft saved leaning off its three or more rails (`rails_leaning`) keeps that shape through an
/// edit or a redefine that leaves everything its shape is made from as it was: a new name, body
/// name or operation moves none of its walls. One that changes an input makes it on its rails.
/// The sections are compared by the outlines they come to, since a window sends a whole sketch
/// back as its profile. True where the mark was dropped.
fn keep_rails_leaning_for_the_same_loft(s: &Session, before: &Feature, after: &mut Feature) -> bool {
    if !matches!(before.kind, FeatureKind::Loft { rails_leaning: true, .. } | FeatureKind::SurfaceLoft { rails_leaning: true, .. }) {
        return false;
    }
    let same_sections = solidcraft_doc::same_loft_sections(&s.doc, &s.model.state_before(before.id), before.component, &before.kind, &after.kind);
    match (&before.kind, &mut after.kind) {
        (
            FeatureKind::Loft { rails: r0, rail_fit: f0, centerline: l0, connectors: c0, leave: e0, continuity: g0, rails_leaning: true, .. },
            FeatureKind::Loft { rails, rail_fit, centerline, connectors, leave, continuity, rails_leaning, .. },
        ) => {
            *rails_leaning =
                same_sections && rails == r0 && rail_fit == f0 && centerline == l0 && connectors == c0 && leave == e0 && continuity == g0;
            !*rails_leaning
        }
        (
            FeatureKind::SurfaceLoft { rails: r0, rail_fit: f0, connectors: c0, leave: e0, continuity: g0, crown: w0, rails_leaning: true, .. },
            FeatureKind::SurfaceLoft { rails, rail_fit, connectors, leave, continuity, crown, rails_leaning, .. },
        ) => {
            *rails_leaning = same_sections && rails == r0 && rail_fit == f0 && connectors == c0 && leave == e0 && continuity == g0 && crown == w0;
            !*rails_leaning
        }
        _ => false,
    }
}

/// A loft saved before its sections were spaced by points on them (`measured_spacing`, #33625)
/// keeps the spacing it was made with, whatever a redefine changes, its sections and rails too, so
/// an edit moves only what it changes. Making the loft again gives it the new spacing.
/// The speeds its ends above g0 leave circles at (`measured_ends`, #38055) are kept the same way.
/// So is which of two equally long curves it cuts (`steady_halves`, #38790).
pub(super) fn keep_loft_spacing(before: &FeatureKind, after: &mut FeatureKind) {
    match (before, after) {
        (FeatureKind::Loft { measured_spacing: spacing, measured_ends: ends, .. }, FeatureKind::Loft { measured_spacing, measured_ends, .. }) => {
            *measured_spacing = *spacing;
            *measured_ends = *ends;
        }
        (
            FeatureKind::SurfaceLoft { measured_spacing: spacing, measured_ends: ends, steady_halves: steady, .. },
            FeatureKind::SurfaceLoft { measured_spacing, measured_ends, steady_halves, .. },
        ) => {
            *measured_spacing = *spacing;
            *measured_ends = *ends;
            *steady_halves = *steady;
        }
        _ => {}
    }
}

/// A Rebuild Surface saved before it kept its face's u, v, and sense (`keeps_directions`, #36719)
/// goes on handing the face back as it did, whatever a redefine changes: the steps after it were
/// made on that face. Making it again keeps the directions.
fn keep_rebuild_directions(before: &FeatureKind, after: &mut FeatureKind) {
    if let (FeatureKind::SurfaceRebuild { keeps_directions: was, .. }, FeatureKind::SurfaceRebuild { keeps_directions, .. }) = (before, after) {
        *keeps_directions = *was;
    }
}

/// A Match Surface saved before it took the side of a turned target (`turned_side`, #42459) goes
/// on facing as it did, whatever a redefine changes: the steps after it were made on that side.
fn keep_match_side(before: &FeatureKind, after: &mut FeatureKind) {
    if let (FeatureKind::SurfaceMatch { turned_side: was, .. }, FeatureKind::SurfaceMatch { turned_side, .. }) = (before, after) {
        *turned_side = *was;
    }
}

/// A surface loft keeps whether it builds construction curves while its editing handles are drawn,
/// when `params` leave that choice out. An explicit true or false wins. A new loft has no stored
/// feature, so it keeps the default, which leaves construction curves out.
pub(super) fn keep_edited_omit_construction(before: &FeatureKind, params: &Value, after: &mut FeatureKind) {
    if params.get("omit_construction").is_some_and(|v| !v.is_null()) {
        return;
    }
    let FeatureKind::SurfaceLoft { omit_construction: was, .. } = before else { return };
    if let FeatureKind::SurfaceLoft { omit_construction, .. } = after {
        *omit_construction = *was;
    }
}

/// What an edit that `dropped` that mark says of the loft `id`: its walls follow the rails now.
/// Nothing where its rails were taken away: with fewer than three it never leant.
fn moved_onto_its_rails(s: &Session, id: u64, dropped: bool) -> Option<String> {
    let loft = s.doc.feature(id).filter(|_| dropped)?;
    let (FeatureKind::Loft { rails, .. } | FeatureKind::SurfaceLoft { rails, .. }) = &loft.kind else { return None };
    (rails.len() > 2).then(|| {
        format!("{} was made by an older version, a little off its guide rails: it now follows them, so its shape may move slightly", loft.name)
    })
}

/// Is `id` a pair id Frame Member `old` gave and has since taken out (below its `next_pair`, and
/// none of its pairs' now)? Stored references to that tube must not find another one.
fn removed_pair_id(old: &FeatureKind, id: &str) -> bool {
    let FeatureKind::FrameMember { next_pair, pairs, .. } = old else { return false };
    solidcraft_doc::frame::parse_pair_id(id).is_some_and(|n| n < *next_pair) && !pairs.iter().any(|p| p.id == id)
}

fn removed_pair_message(id: &str) -> String {
    format!("pair id `{id}` was removed: a removed pair's id is never given again (leave `id` out for a new pair)")
}

/// `corners`' members named by the frame's own name (`own`) saved without it; one of another frame refused.
fn own_corner_members(corners: &mut [solidcraft_doc::frame::CornerOverride], own: &str) -> std::result::Result<(), &'static str> {
    for m in corners.iter_mut().flat_map(|c| &mut c.members) {
        match &m.feature {
            Some(n) if *n == own => m.feature = None,
            Some(_) => return Err("`corners`: not supported yet: a corner with a member of another frame"),
            None => {}
        }
    }
    Ok(())
}

/// The name a frame member feature gives the member on `line` (its group's `body_name`); none:
/// named after the profile.
fn member_group_name(kind: &FeatureKind, line: &str) -> Option<String> {
    // A continuous tube is one physical member; `$path` is not one of its sketch curves.
    if let FeatureKind::FrameMember { continuous: true, body_name, .. } = kind
        && line == "$path"
    {
        return body_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    }
    let groups = solidcraft_doc::frame::member_groups(kind);
    let group = groups.iter().find(|g| g.lines.is_empty() || g.lines.iter().any(|l| l == line))?;
    group.body_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)
}

/// The name `frame.member` parameters give the member on `line`, as [`member_group_name`].
fn given_group_name(p: &serde_json::Map<String, Value>, line: &str) -> Option<String> {
    let named = match p.get("groups").and_then(Value::as_array) {
        Some(groups) => groups
            .iter()
            .find(|g| g.get("lines").and_then(Value::as_array).is_some_and(|ls| ls.iter().any(|l| l.as_str() == Some(line))))?
            .get("body_name"),
        None => p.get("body_name"),
    };
    named.and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)
}

/// The names `params` ask a feature's bodies to have, in the order it makes them: `body_name`, then
/// `body_names`. A blank one asks for none.
fn asked_body_names(params: &Value) -> Vec<String> {
    let first = params.get("body_name").and_then(Value::as_str).map(str::to_string);
    first.into_iter().chain(string_list_or_default(params, "body_names")).map(|n| n.trim().to_string()).collect()
}

/// The bodies a feature makes in `s`, by name, in the order it makes them; not the material a cut keeps.
fn made_bodies_of(s: &Session, id: u64) -> Vec<String> {
    let built = s.model.result(id).filter(|r| r.error.is_none() && !r.skipped);
    built.map(|r| r.state.bodies.iter().filter(|b| b.feature == id && !b.kept_removed).map(|b| b.name.clone()).collect()).unwrap_or_default()
}

/// Whether another body is called `name` in feature `id` or after it, as one can be once a step between took
/// away the one of `id`: what is kept under the name, and the steps after it, are that body's (#43075). What a
/// feature built says so. The names stored in one only count while it isn't built: a cut can store a name and
/// make no body.
fn a_later_body_has(s: &Session, id: u64, name: &str) -> bool {
    let Some(at) = s.doc.feature_index(id) else { return false };
    s.doc.features.iter().skip(at).any(|f| match s.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped) {
        Some(built) => built.state.body(name).is_some_and(|b| b.feature != id),
        None => f.id != id && super::clipboard::stored_body_names(f).any(|stored| stored == name),
    })
}

/// Bodies a feature is redefined with new names for are renamed first, as `body.rename` does it, so
/// what names one (a sketch on its face, a later cut's target, its material) follows it (#31602), and
/// so do the selection and whether it is hidden (#42755). A rename `body.rename` refuses is left to
/// the redefinition as before. Several bodies, a frame's members and a pattern's copies take the
/// names the edit gives them on a copy of the design rolled back to the feature. Returns the bodies
/// left out: the edit doesn't tell which of its bodies is which, or another body has one of the names.
fn rename_the_bodies_first(s: &mut Session, p: &Value) -> Result<NotFollowed> {
    let cmd = "timeline.redefine";
    // What is wrong with the edit is the redefinition's to say.
    let (Ok(id), Some(params)) = (feature_id(s, p.get("feature"), cmd), p.get("params").filter(|v| v.is_object())) else {
        return Ok(NotFollowed::default());
    };
    let Some(f) = s.doc.feature(id).filter(|f| !f.keep_removed).cloned() else { return Ok(NotFollowed::default()) };
    let asked = asked_body_names(params);
    let frame = matches!(f.kind, FeatureKind::FrameMember { .. });
    if !frame {
        // Behind a body kept as it was saved, the body shown is renamed, not the one it hides; also
        // where the history is rolled back to before the feature, which then makes none here.
        let names: Vec<&str> = asked.iter().map(String::as_str).collect();
        if names.iter().all(|n| n.is_empty()) || super::kept_body::name_kept_instead(s, cmd, id, &names)? {
            return Ok(NotFollowed::default());
        }
    }
    let made = made_bodies_of(s, id);
    // Profiles picked again may be others, or in another order, under the names it had (#42775), and so
    // may those of an edit that gives none, which takes the sketch's own.
    let others = match params.get("profiles") {
        Some(Value::Array(picks)) => made.len().max(picks.len()) > 1,
        Some(_) => true,
        None => f.kind.profile_sels().iter().any(|(_, sel)| picks_profiles(sel)),
    };
    let repicked = others && !f.kind.profile_sels().is_empty() && bodies_are_profiles(s, &f);
    let several = made.len() > 1 || repicked || matches!(f.kind, FeatureKind::Pattern { .. });
    let renames = match (&f.kind, params.as_object()) {
        (FeatureKind::FrameMember { names, .. }, Some(params)) => {
            params.get("names").is_some_and(|given| *given != json!(names))
                || super::browser::member_pins(s, id)
                    .is_some_and(|pins| pins.keys().any(|line| member_group_name(&f.kind, line) != given_group_name(params, line)))
        }
        _ if several => repicked || Feature::requests(&asked) != f.requested_body_names,
        _ => true,
    };
    if made.is_empty() || !renames {
        return Ok(NotFollowed::default());
    }
    // A single body that a later feature takes away is not there for `body.rename`.
    let shown = made.iter().all(|n| s.model.state().body(n).is_some_and(|b| b.feature == id));
    if several || frame || !shown {
        return Ok(rename_as_the_edit_does(s, p, id, &made));
    }
    if let ([body], Some(name)) = (made.as_slice(), asked.first().filter(|n| !n.is_empty()))
        && body != name
    {
        if a_later_body_has(s, id, body) {
            return Ok(NotFollowed { left: made, ..Default::default() });
        }
        // A refused rename may have changed some names already: the document goes back as it was.
        let before = s.doc.clone();
        if super::browser::rename_one(s, cmd, body, name, false).is_err() {
            s.doc = before;
            return Ok(NotFollowed { left: made, ..Default::default() });
        } else if super::features::copy_sources_of(s, Some(id), &f.kind).is_some() {
            // What was set on a copy stays where the model shows the copy the design names.
            s.refresh_from(&before, false);
        } else {
            let renamed = BTreeMap::from([(body.clone(), name.clone())]);
            s.follow_body_renames_batch(&before, &s.model.state(), &renamed);
        }
    }
    Ok(NotFollowed::default())
}

/// What [`rename_the_bodies_first`] leaves to say in the edit's reply, by body name.
#[derive(Default)]
struct NotFollowed {
    /// Bodies whose material, colour and later steps stay with the name.
    left: Vec<String>,
    /// Names of bodies that are gone which another body takes, while later steps still name them.
    reused: Vec<String>,
}

/// Whether `sel` picks profiles out, not whatever the sketch has.
fn picks_profiles(sel: &solidcraft_doc::ProfileSel) -> bool {
    use solidcraft_doc::ProfileSel;
    !matches!(sel, ProfileSel::All | ProfileSel::DrawnMaterial | ProfileSel::DrawnMaterialFilled)
}

/// Whether the bodies `f` makes in `s` are those of its profiles, not pieces of a body it works on: a
/// cut's pieces come in an order of their own, whichever way its profiles are picked.
fn bodies_are_profiles(s: &Session, f: &Feature) -> bool {
    let piece = |b: &solidcraft_doc::ModelBody| b.feature == f.id && b.split_from.is_some();
    !matches!(solidcraft_doc::feature_operation(f), Some(Operation::Cut | Operation::Intersect))
        && !s.model.result(f.id).is_some_and(|r| r.state.bodies.iter().any(piece))
}

/// Rename the bodies `made` of feature `id` to the names edit `p` gives them, all at once, so two of
/// them can trade names. Returns what [`rename_the_bodies_first`] does.
fn rename_as_the_edit_does(s: &mut Session, p: &Value, id: u64, made: &[String]) -> NotFollowed {
    let mut edited = s.scratch();
    super::browser::set_marker(&mut edited, s.doc.feature_index(id).map(|at| at + 1));
    // The redefinition itself says why it is refused.
    if redefine(&mut edited, p, None).is_err() {
        return NotFollowed::default();
    }
    let found = same_bodies(s, &edited, id);
    // Profiles tell which bodies are new and which are gone; a new one that takes the name of one that is
    // gone starts without what was set on that one (#42775).
    let told = found.is_some() && s.doc.feature(id).is_some_and(|f| !f.kind.profile_sels().is_empty());
    let found = found.unwrap_or_default();
    let now = made_bodies_of(&edited, id);
    let is_new = |n: &String| !found.iter().any(|(_, new)| new == n);
    let unknown = !told && now.iter().any(is_new);
    let not_found = made.iter().filter(|n| !found.iter().any(|(old, _)| old == *n)).cloned();
    // The bodies the edit takes away give up their names, and what is kept under them.
    let (mut left, gone): (Vec<String>, std::collections::BTreeSet<String>) =
        if unknown { (not_found.collect(), Default::default()) } else { (Vec::new(), not_found.collect()) };
    // A later step goes by the name, so it acts on the body that has it now: the reply says so.
    let again = now.iter().filter(|n| gone.contains(*n) && !a_later_body_has(s, id, n));
    let used = if told { super::browser::names_later_steps_use(s, id) } else { Default::default() };
    let reused = again.clone().filter(|n| used.contains(*n)).cloned().collect();
    let taken = again.filter(|n| is_new(n)).cloned().collect();
    super::browser::forget_gone_bodies(s, &taken);
    let mut pairs: Vec<(String, String)> = found.into_iter().filter(|(old, new)| old != new).collect();
    // A body goes by its name through the later features, also to one that takes it away. So neither
    // name may be another body's there; the new one may be that of a body which takes another here.
    let anothers = |name: &String| a_later_body_has(s, id, name);
    let removed =
        |name: &str| s.doc.features.iter().any(|f| matches!(&f.kind, FeatureKind::Remove { bodies, .. } if bodies.iter().any(|b| b == name)));
    let free = |name: &String| !anothers(name) && (gone.contains(name) || !made.contains(name) && !removed(name));
    while let Some(at) = pairs.iter().position(|(old, new)| anothers(old) || !free(new) && !pairs.iter().any(|(other, _)| other == new)) {
        left.push(pairs.remove(at).0);
    }
    if !super::browser::rename_made_bodies(s, id, &pairs, &gone) {
        // One that can't be renamed holds up only itself and those that wait for its name.
        for pair in &pairs {
            let waits = pairs.iter().any(|(other, _)| *other == pair.1);
            if waits || !super::browser::rename_made_bodies(s, id, std::slice::from_ref(pair), &gone) {
                left.push(pair.0.clone());
            }
        }
    }
    NotFollowed { left, reused }
}

/// Which body of feature `id` in `s` is which in `edited`, by name. A frame's members are the same
/// along the same line. The bodies of profiles are the same in order while the profiles are, and else
/// where each is one profile's, by the profile. Others are the same in order when the edit
/// changed names alone. A single body stays the same one.
fn same_bodies(s: &Session, edited: &Session, id: u64) -> Option<Vec<(String, String)>> {
    let (old_feature, new_feature) = (s.doc.feature(id)?, edited.doc.feature(id)?);
    let (was, now) = (&old_feature.kind, &new_feature.kind);
    if let (FeatureKind::FrameMember { path_sketch: before, .. }, FeatureKind::FrameMember { path_sketch: after, .. }) = (was, now) {
        let names = super::browser::member_pins(edited, id).filter(|_| before == after)?;
        return Some(super::browser::member_pins(s, id)?.into_iter().filter_map(|(line, name)| Some((name, names.get(&line)?.clone()))).collect());
    }
    let (old, new) = (made_bodies_of(s, id), made_bodies_of(edited, id));
    let (before, after) = (was.profile_sels(), now.profile_sels());
    if old.len() == new.len() && (old.len() == 1 || was == now || !before.is_empty() && before == after) {
        return Some(old.into_iter().zip(new).collect());
    }
    if !bodies_are_profiles(s, old_feature) || !bodies_are_profiles(edited, new_feature) {
        return None;
    }
    let (before, after) = picked_profiles(&edited.model.state(), was, now)?;
    (before.len() == old.len() && after.len() == new.len()).then(|| {
        let now = |pick: &usize| new.get(after.iter().position(|p| p == pick)?).cloned();
        old.into_iter().zip(&before).filter_map(|(name, pick)| Some((name, now(pick)?))).collect()
    })
}

/// The profiles `was` and `now` take of one sketch, as the sketch in `state` numbers them, each in the
/// order the feature builds them: those it takes, which for every profile of a sketch on a face are the
/// drawn ones, not the face's outline too. `None` for profiles of another sketch or of several, and
/// where one can't be told.
fn picked_profiles(state: &solidcraft_doc::ModelState, was: &FeatureKind, now: &FeatureKind) -> Option<(Vec<usize>, Vec<usize>)> {
    let (before, after) = (was.profile_sels(), now.profile_sels());
    let ([(sketch, before)], [(same, after)]) = (before.as_slice(), after.as_slice()) else { return None };
    let solved = state.sketch(*sketch).filter(|_| sketch == same)?;
    let each = |sel: &solidcraft_doc::ProfileSel| {
        let built = solidcraft_doc::select_profiles(solved, sel).ok()?;
        let at = |region: &cad_values::Region2| solidcraft_sketch::profile_at_point(&solved.profiles, region.interior_point());
        let picks = built.iter().map(at).collect::<Option<Vec<usize>>>()?;
        let different = picks.iter().collect::<std::collections::BTreeSet<_>>().len() == picks.len();
        different.then_some(picks)
    };
    Some((each(before)?, each(after)?))
}

/// What an edit of the picked profiles does to the names of a feature's bodies.
enum NamesByProfile {
    /// Each body keeps the place its name is stored at.
    Stay,
    /// The names and the requested ones in the new order, and the names of the bodies that are gone.
    Move { names: Vec<String>, requests: Vec<String>, gone: Vec<String> },
    /// The edit doesn't tell which of these bodies became which.
    Unknown(Vec<String>),
}

/// The names of `old`'s bodies after an edit to `new` that picks other profiles, or the same in another
/// order, and gives no names (#42775). Names are stored in the order of the profiles, so each goes along
/// with its profile: what goes by the name (material, colour, later steps) stays with the body. A
/// profile picked anew gets a name no body has or had. `built` is how many bodies the edit makes, `None`
/// when it fails, and `before` the model it is made in.
fn names_by_profile(s: &Session, before: &solidcraft_doc::ModelState, old: &Feature, new: &Feature, built: Option<usize>) -> NamesByProfile {
    // An edit that makes no bodies of its own (a join to another body) has none to tell apart.
    if built == Some(0) || old.kind.profile_sels() == new.kind.profile_sels() || [old, new].iter().any(|f| !bodies_are_profiles(s, f)) {
        return NamesByProfile::Stay;
    }
    // Where the history is rolled back to before the feature it has made none: its stored names tell.
    let mut made = made_bodies_of(s, old.id);
    if made.is_empty() {
        made = old.body_names.iter().filter(|n| !n.trim().is_empty()).cloned().collect();
    }
    // The names stored for the bodies there are, without those of picks that make none (#42077).
    let slots = old.body_name_slots_left_out(made.len(), &names_and_empty_slots(s, old.id).1);
    let of_made = |names: &[String]| -> Vec<String> { slots.iter().map(|slot| names.get(*slot).cloned().unwrap_or_default()).collect() };
    let (had, had_asked) = (of_made(&old.body_names), of_made(&old.requested_body_names));
    let picked = picked_profiles(before, &old.kind, &new.kind).filter(|(was, now)| {
        let stored = had.get(..was.len()).is_some_and(|names| names.iter().all(|n| !n.trim().is_empty()));
        stored && made.len() == was.len() && built.is_none_or(|built| built == now.len())
    });
    let Some((was, now)) = picked else {
        return if made.len() > 1 { NamesByProfile::Unknown(made) } else { NamesByProfile::Stay };
    };
    let places: Vec<Option<usize>> = now.iter().map(|profile| was.iter().position(|p| p == profile)).collect();
    // One body stays the same one when its profile is picked anew.
    let one = was.len() == 1 && now.len() == 1;
    if one || places.iter().take(was.len()).enumerate().all(|(at, place)| *place == Some(at)) {
        return NamesByProfile::Stay;
    }
    let first = old.body_names.first().map(|n| n.trim()).unwrap_or_default();
    let mut fresh = fresh_body_names(s, before, old.id, solidcraft_doc::disambiguated_body_name_base(first).unwrap_or(first));
    let names = places.iter().map(|place| place.and_then(|at| had.get(at)).cloned().unwrap_or_else(&mut fresh)).collect();
    let asked: Vec<String> = places.iter().map(|place| place.and_then(|at| had_asked.get(at)).cloned().unwrap_or_default()).collect();
    let gone = had.iter().take(was.len()).enumerate().filter(|(at, _)| !places.contains(&Some(*at))).map(|(_, n)| n.clone());
    NamesByProfile::Move { names, requests: Feature::requests(&asked), gone: gone.collect() }
}

/// Names for the bodies an edit of feature `id` makes anew, numbered on from `base`, each time another:
/// none that a body has or had, nor one a later step names though no body has it, since the step would
/// act on the new body. `before` is the model the feature is made in.
fn fresh_body_names(s: &Session, before: &solidcraft_doc::ModelState, id: u64, base: &str) -> impl FnMut() -> String {
    let mut taken = super::clipboard::body_names_from(s, 0);
    taken.extend(s.doc.reserved_body_names.iter().cloned());
    taken.extend(s.doc.recorded_body_names().into_iter().map(str::to_string));
    taken.extend(before.bodies.iter().chain(&s.model.state().bodies).map(|b| b.name.clone()));
    taken.extend(super::browser::names_later_steps_use(s, id));
    let base = base.to_string();
    move || {
        let name = if solidcraft_doc::is_counted_body_name(&base) {
            (1..=taken.len().saturating_add(1)).map(|n| format!("Body{n}")).find(|n| !taken.contains(n)).unwrap_or_default()
        } else {
            solidcraft_doc::copy_name(&base, |n| taken.contains(n))
        };
        taken.insert(name.clone());
        name
    }
}

/// The names of the pieces cut `old` keeps of the material it removes, after an edit that picks other
/// profiles (#45569). They are stored in the order the cut makes the pieces, which is neither that of the
/// picks nor the same with other picks, and a profile can give several pieces or share one with its
/// neighbour. So a piece is known by its material: the one that holds some of what a piece held before is
/// that piece and keeps its name, with all that goes by it. A piece of other material gets a name no body
/// has or had. `trial` holds the edited cut, built up to it, and `now` its pieces, `None` where it fails;
/// `before` is the model it is made in. The names an edit gives (`names_given`) stay as given: then this only
/// says whether they leave something behind.
fn kept_names_by_material(
    s: &Session,
    trial: &Session,
    before: &solidcraft_doc::ModelState,
    old: &Feature,
    now: Option<Vec<solidcraft_doc::ModelBody>>,
    names_given: bool,
) -> NamesByProfile {
    let was = kept_pieces(s, old.id).or_else(|| {
        // The history is rolled back to before the cut, as for an edit in its window, or it is suppressed.
        let mut built = s.scratch();
        build_past(&mut built, old.id);
        kept_pieces(&built, old.id)
    });
    let (Some(was), Some(now)) = (was.filter(|p| !p.is_empty()), now.filter(|p| !p.is_empty())) else {
        // Failing or clear of every body: there is nothing to compare.
        let stored: Vec<String> = old.kept_names.iter().filter(|n| !n.trim().is_empty()).cloned().collect();
        return if stored.len() > 1 { NamesByProfile::Unknown(stored) } else { NamesByProfile::Stay };
    };
    // One piece stays the same one when its profile is picked anew.
    if was.len() == 1 && now.len() == 1 {
        return NamesByProfile::Stay;
    }
    // Without a profile in common every piece is new. Else none found again says that the cut moved off
    // its old material, not that the pieces are others.
    let picked = || picked_profiles(before, &old.kind, &trial.doc.feature(old.id)?.kind);
    let all_others = || picked().is_some_and(|(was, now)| !now.iter().any(|profile| was.contains(profile)));
    let places = same_material(&was, &now).filter(|places| places.iter().any(Option::is_some) || all_others());
    let names = || was.iter().map(|piece| piece.name.clone());
    let Some(places) = places else { return NamesByProfile::Unknown(names().collect()) };
    let in_place = places.iter().zip(0..was.len()).all(|(place, at)| *place == Some(at));
    if names_given {
        return if in_place { NamesByProfile::Stay } else { NamesByProfile::Unknown(names().collect()) };
    }
    // (one that lost its name to a piece the cut leaves of a target gets it back below)
    if in_place && was.iter().map(|piece| &piece.name).eq(now.iter().map(|piece| &piece.name)) {
        return NamesByProfile::Stay;
    }
    // The pieces of one body are numbered from 1: `Plug`, `Plug (1)`.
    let first = was.first().map(|piece| piece.name.trim()).unwrap_or_default();
    let numbered = first.strip_suffix(')').and_then(|name| name.rsplit_once(" ("));
    let base = numbered.filter(|(base, number)| !base.trim().is_empty() && number.parse::<usize>().is_ok()).map_or(first, |(base, _)| base);
    let mut free = fresh_body_names(s, before, old.id, base);
    // Nor a name the edited cut gives a piece it leaves of its target: that one takes the target's material.
    let state = trial.model.state();
    let mut others = trial.doc.recorded_body_names();
    others.extend(state.bodies.iter().filter(|b| b.feature != old.id || !b.kept_removed).map(|b| b.name.as_str()));
    let tries = others.len().saturating_add(1);
    let mut fresh = || std::iter::repeat_with(&mut free).take(tries).find(|name| !others.contains(name.as_str())).unwrap_or_default();
    let kept = places.iter().map(|place| place.and_then(|at| was.get(at)).map_or_else(&mut fresh, |piece| piece.name.clone())).collect();
    let asked: Vec<String> = places.iter().map(|place| place.and_then(|at| old.requested_kept_names.get(at)).cloned().unwrap_or_default()).collect();
    // Also those stored for pieces an earlier edit took away: the list no longer has a place for them.
    let past = old.kept_names.iter().skip(was.len()).filter(|n| !n.trim().is_empty()).cloned();
    let gone = names().enumerate().filter(|(at, _)| !places.contains(&Some(*at))).map(|(_, name)| name).chain(past).collect();
    NamesByProfile::Move { names: kept, requests: Feature::requests(&asked), gone }
}

/// The names for the pieces cut `id` leaves of its targets, past the first of each, as `trial` built them
/// and in that order: the ones they have there, but none of `kept`, the names its kept pieces are to have.
/// The cut names what it leaves of one target before what it keeps of the next, which would find its name gone.
fn names_left_beside(trial: &Session, id: u64, kept: &[String]) -> Vec<String> {
    let state = trial.model.state();
    let (left, others): (Vec<_>, Vec<_>) = state.bodies.iter().filter(|b| b.feature != id || !b.kept_removed).partition(|b| b.feature == id);
    let mut taken: std::collections::BTreeSet<String> = left.iter().chain(&others).map(|b| b.name.clone()).chain(kept.iter().cloned()).collect();
    taken.extend(trial.doc.reserved_body_names.iter().cloned());
    taken.extend(trial.doc.recorded_body_names().into_iter().map(str::to_string));
    let name = |piece: &solidcraft_doc::ModelBody| {
        if !kept.contains(&piece.name) {
            return piece.name.clone();
        }
        let free = solidcraft_doc::copy_name(piece.split_from.as_deref().unwrap_or(&piece.name), |n| taken.contains(n));
        taken.insert(free.clone());
        free
    };
    left.into_iter().map(name).collect()
}

/// Build `s` with the history marker just past feature `id`, and that feature on.
fn build_past(s: &mut Session, id: u64) {
    let past = s.doc.feature_index(id).map(|at| at.saturating_add(1));
    let doc = s.doc_mut();
    doc.marker = past;
    if let Some(f) = doc.feature_mut(id) {
        f.suppressed = false;
    }
    s.refresh();
}

/// The pieces that cut `id` keeps in `s` of the material it removes, in the order of their stored names.
/// `None` where it is not built.
fn kept_pieces(s: &Session, id: u64) -> Option<Vec<solidcraft_doc::ModelBody>> {
    let built = s.model.result(id).filter(|r| r.error.is_none() && !r.skipped)?;
    Some(built.state.bodies.iter().filter(|b| b.feature == id && b.kept_removed).cloned().collect())
}

/// For each piece of `now` the place in `was` of the one it holds material of, `None` for a piece of other
/// material. `None` for all of them when two became one, one became two, or the kernel can't tell.
fn same_material(was: &[solidcraft_doc::ModelBody], now: &[solidcraft_doc::ModelBody]) -> Option<Vec<Option<usize>>> {
    // Those the edit left as they were first: where two bodies that overlap are cut, a piece of one holds
    // material of a piece of the other.
    let unchanged = |piece: &solidcraft_doc::ModelBody| {
        let same = |old: &solidcraft_doc::ModelBody| in_one_frame(old, piece) && super::open_saved_model::difference(old, Some(piece)).is_none();
        let mut found = was.iter().enumerate().filter(|(_, old)| same(old)).map(|(at, _)| at);
        found.next().filter(|_| found.next().is_none())
    };
    let mut places: Vec<Option<usize>> = now.iter().map(unchanged).collect();
    let found: Vec<usize> = places.iter().flatten().copied().collect();
    for (piece, place) in now.iter().zip(&mut places).filter(|(_, place)| place.is_none()) {
        for (at, old) in was.iter().enumerate().filter(|(at, _)| !found.contains(at)) {
            if holds_material_of(piece, old)? && place.replace(at).is_some() {
                return None;
            }
        }
    }
    let mut used = std::collections::BTreeSet::new();
    let one_each = places.iter().flatten().all(|at| used.insert(*at));
    one_each.then_some(places)
}

/// Whether the coordinates of `a` and `b` are of one frame: those of bodies of two components, or of one
/// kept in two frames, don't say where they lie.
fn in_one_frame(a: &solidcraft_doc::ModelBody, b: &solidcraft_doc::ModelBody) -> bool {
    a.component == b.component && a.support_frame() == b.support_frame()
}

/// Whether bodies `a` and `b` have some of their material in common. `None`: the kernel can't tell.
fn holds_material_of(a: &solidcraft_doc::ModelBody, b: &solidcraft_doc::ModelBody) -> Option<bool> {
    use super::open_saved_model::lies_in;
    if !in_one_frame(a, b) {
        return Some(false);
    }
    let (a, b) = (&a.body, &b.body);
    if solidcraft_kernel::apart(a, b).ok()? {
        return Some(false);
    }
    // One cut deeper holds the other; only pieces that cross need their common part made. A body that fills
    // a hollow of the other lies in it too, by its boundary alone.
    if (lies_in(a, b) || lies_in(b, a)) && solidcraft_kernel::interiors_disjoint(a, b) != Some(true) {
        return Some(true);
    }
    super::sweep_clearance::shares_volume(a, b).ok()
}

/// Said of bodies an edit doesn't tell apart: what goes by their names stays with the names.
fn stays_with_the_names(left: &[String]) -> String {
    let names = left.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    format!(
        "what was set on {names} (material, colour) and what names them stay with those names: the edit doesn't tell which body each became, or another body has one of its names"
    )
}

/// The copies of a pattern of components edited by the placements picked (#34928), listing by
/// listing in the edit's order: the old block of copies of the same component copied from the same
/// placement, with its ids and joints, or for a placement the pattern did not copy before the block
/// `placed` for it, the copies the edit's own constructor placed. `None` when the edit both adds a
/// placement and changes how many copies each has, so that the blocks differ in length: every copy
/// is then the constructor's, as when the pattern's components change.
fn edited_pattern_copies(
    doc: &solidcraft_doc::Document,
    (before, was_seeded, copies): (&[u64], &[u64], &[u64]),
    (after, seeds, placed): (&[u64], &[u64], &[u64]),
) -> Option<Vec<u64>> {
    let per = copies.len().checked_div(before.len())?;
    let placed_per = placed.len().checked_div(after.len())?;
    let source = |components: &[u64], seeds: &[u64], listing: usize| doc.pattern_seed_at(components, seeds, listing).map(|o| o.id);
    let block = |of: &[u64], listing: usize, per: usize| {
        let start = listing.saturating_mul(per);
        of.get(start..start.saturating_add(per)).map(<[u64]>::to_vec)
    };
    let mut used = vec![false; before.len()];
    let mut edited = Vec::with_capacity(after.len().saturating_mul(per));
    for (listing, component) in after.iter().enumerate() {
        let old = source(after, seeds, listing).and_then(|seed| {
            (0..before.len())
                .find(|old| used.get(*old) == Some(&false) && before.get(*old) == Some(component) && source(before, was_seeded, *old) == Some(seed))
        });
        match old {
            Some(old) => {
                if let Some(slot) = used.get_mut(old) {
                    *slot = true;
                }
                edited.extend(block(copies, old, per)?);
            }
            None if placed_per == per => edited.extend(block(placed, listing, per)?),
            None => return None,
        }
    }
    Some(edited)
}

/// A Pattern on Path's window shows each edge where its name finds it now and sends that back.
/// The path starts at the end nearest the first saved point, so those picks, sent back as shown,
/// keep the saved points: the copies stay where they are.
fn keep_pattern_path_start_for_the_same_picks(s: &mut Session, old: &Feature, new: &mut Feature) {
    use solidcraft_doc::PatternKind;
    let (
        FeatureKind::Pattern { pattern: PatternKind::Path { path_body: was, path_edges: saved, .. }, .. },
        FeatureKind::Pattern { pattern: PatternKind::Path { path_body: body, path_edges: sent, .. }, .. },
    ) = (&old.kind, &mut new.kind)
    else {
        return;
    };
    if was != body || old.edge_names.is_empty() || old.edge_names != new.edge_names {
        return;
    }
    s.flush_deferred_edits();
    let shown = solidcraft_doc::edge_path_points(&s.doc, &s.model.state_before(old.id), old);
    if shown.len() == sent.len() && shown.iter().zip(sent.iter()).all(|(a, b)| a.dist(b.0) < 1e-6) {
        sent.clone_from(saved);
    }
}

/// Give `new` the values of `old` at the places `kept` names (JSON pointers into the definition):
/// what was sent back as `timeline.inspect` printed it stays exactly as saved, expressions too.
fn keep_saved_values(old: &FeatureKind, new: &mut FeatureKind, kept: &Value) -> std::result::Result<(), String> {
    let why = |e: serde_json::Error| e.to_string();
    let before = serde_json::to_value(old).map_err(why)?;
    let mut after = serde_json::to_value(&*new).map_err(why)?;
    for at in kept.get("at").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if let (Some(saved), Some(slot)) = (before.pointer(at), after.pointer_mut(at)) {
            *slot = saved.clone();
        }
    }
    *new = serde_json::from_value(after).map_err(why)?;
    Ok(())
}

/// `timeline.redefine`: [`redefine`], with what is kept under the names of the feature's bodies.
fn redefine_keeping_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    // The selection follows a renamed body, and goes back when the edit is refused: the session
    // puts back the rest.
    let selection = s.selection.clone();
    // The names the edit was made with, before the bodies are renamed.
    let named = feature_id(s, p.get("feature"), "timeline.redefine").ok().and_then(|id| s.doc.feature(id).cloned());
    let done = rename_the_bodies_first(s, p).and_then(|told| Ok((told, redefine(s, p, named.as_ref())?)));
    let (NotFollowed { left, reused }, mut reply) = done.inspect_err(|_| s.selection = selection)?;
    let left = (!left.is_empty()).then(|| stays_with_the_names(&left));
    let reused = (!reused.is_empty()).then(|| {
        let names = reused.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        format!("later steps that name {names} act on the body that has the name now: the one they were made for is gone")
    });
    let said = reply.get("note").and_then(Value::as_str).map(str::to_string);
    if left.is_some() || reused.is_some() {
        reply["note"] = json!([said, left, reused].into_iter().flatten().collect::<Vec<_>>().join(". "));
    }
    Ok(reply)
}

/// Rebuild a feature in its original timeline slot and authoring context before accepting the edit.
/// `named` is the feature before its bodies were renamed for the edit, `None` where none were.
fn redefine(s: &mut Session, p: &Value, named: Option<&Feature>) -> Result<Value> {
    let cmd = "timeline.redefine";
    let id = feature_id(s, p.get("feature"), cmd)?;
    let cid = str_(p, "command").ok_or_else(|| bad(cmd, "`command` must name the feature's command"))?;
    let spec = super::find_command(cid).ok_or_else(|| bad(cmd, format!("no command `{cid}`")))?;
    // Only modeling constructors may run here. In particular, a scratch session does not
    // isolate filesystem writes performed by export commands.
    let constructor = super::features::COMMANDS
        .iter()
        .chain(super::features_more::COMMANDS)
        .chain(super::dogbone::COMMANDS)
        .chain(super::parting_draft::COMMANDS)
        .chain(super::cell_grid::COMMANDS)
        .chain(super::living_hinge::COMMANDS)
        .chain(super::solid_sweep::COMMANDS)
        .chain(super::tab_slot::COMMANDS)
        .chain(super::shaft_spline::COMMANDS)
        .chain(super::vertex_chamfer::COMMANDS)
        .chain(super::construct::COMMANDS)
        .chain(super::surface::COMMANDS)
        .chain(super::surface_boundary::COMMANDS)
        .chain(super::surface_morph::COMMANDS)
        .chain(super::surface_match::COMMANDS)
        .chain(super::net_edits::COMMANDS)
        .any(|candidate| candidate.id == spec.id)
        || matches!(
            spec.id,
            "sheet.flange"
                | "sheet.hem"
                | "sheet.perforate"
                | "sheet.hardware"
                | "sheet.fold"
                | "sheet.path_flange"
                | "sheet.jog"
                | "sheet.tab"
                | "sheet.bead"
                | "sheet.unfold"
                | "sheet.refold"
                | "sheet.convert"
                | "sheet.recognize"
                | "sheet.corner_join"
                | "plastic.boss"
                | "plastic.lip"
                | "plastic.snap_fit"
                | "plastic.rest"
                | "frame.end_cap"
                | "frame.end_plate"
                | "frame.rotate_member"
                | "frame.gusset"
                | "frame.joint_plate"
                | "frame.member"
                | "frame.trim"
                | "frame.cope"
                | "frame.plate"
                | "component.capture_position"
        );
    if !constructor {
        return Err(bad(cmd, format!("`{cid}` does not make a feature")));
    }
    // The features that work now: a later one that fails after the edit is reported (#42977). Why the
    // edited one itself fails, where that is kept, is the reply's `error`.
    let mut worked = super::working_features(s);
    worked.remove(&id);
    let mut params = p.get("params").cloned().unwrap_or_else(|| json!({}));
    let kept_vectors = params.as_object_mut().and_then(|o| o.remove(crate::frames::KEPT_VECTORS));
    let idx = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "feature"))?;
    let old = s.doc.feature(id).cloned().ok_or_else(|| bad(cmd, "feature"))?;
    // What the edit does to the component an extrude belongs to (New Component).
    let ownership = if matches!(
        (cid, &old.kind),
        ("solid.extrude", FeatureKind::Extrude { .. })
            | ("solid.revolve", FeatureKind::Revolve { .. })
            | ("solid.sweep", FeatureKind::Sweep { .. })
            | ("solid.loft", FeatureKind::Loft { .. })
            | ("solid.box", FeatureKind::Box { .. })
            | ("solid.cylinder", FeatureKind::Cylinder { .. })
            | ("solid.sphere", FeatureKind::Sphere { .. })
            | ("solid.torus", FeatureKind::Torus { .. })
            | ("solid.cone", FeatureKind::Cone { .. })
            | ("solid.wedge", FeatureKind::Wedge { .. })
            | ("solid.pipe", FeatureKind::Pipe { .. })
            | ("solid.solid_sweep", FeatureKind::SolidSweep { .. })
            | ("solid.boundary_fill", FeatureKind::BoundaryFill { .. })
            | ("surface.thicken", FeatureKind::Thicken { .. })
            | ("solid.coil", FeatureKind::Coil { .. })
    ) {
        super::extrude_component::plan(&s.doc, id, &mut params, cmd)?
    } else {
        super::extrude_component::Change::Stay(None)
    };
    if matches!(old.kind, FeatureKind::Stitch { form_seam: Some(_), .. }) {
        return Err(bad(cmd, "remove the refined Weld and create a new seam to change its source rims"));
    }
    if let FeatureKind::Extrude { extent, .. } | FeatureKind::SurfaceExtrude { extent, .. } = &old.kind
        && matches!(cid, "solid.extrude" | "surface.extrude")
        && let Some(parameters) = params.as_object_mut()
    {
        let convention = if extent.direction == solidcraft_doc::Direction::Symmetric {
            extent.convention
        } else {
            solidcraft_doc::ExtrudeConvention::TotalDistance
        };
        parameters.entry("convention").or_insert_with(|| json!(convention));
    }
    // The Stitch dialog does not send this script option. Preserve it unless explicitly changed.
    if let FeatureKind::Stitch { allow_open: true, .. } = &old.kind
        && cid == "surface.stitch"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("allow_open").or_insert_with(|| json!(true));
    }
    // Which way sheets are sewn is not in either window: an edit keeps it, with what later
    // features picked on the sewn body.
    if let FeatureKind::Stitch { faces_one_way, .. } | FeatureKind::SurfaceMidsurface { faces_one_way, .. } = &old.kind
        && matches!(cid, "surface.stitch" | "surface.midsurface")
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("faces_one_way").or_insert_with(|| json!(faces_one_way));
    }
    // Nor `stays_surface`: a redefine keeps a closed result the surface body it was.
    if let FeatureKind::Stitch { stays_surface: true, .. } = &old.kind
        && cid == "surface.stitch"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("stays_surface").or_insert_with(|| json!(true));
    }
    // A stored length is sent through the command again, which reads a bare number in the
    // design's units; a stored bare number is millimetres, so say so.
    let millimetres = s.doc.units.trim() != "mm";
    let stored_length = |e: &solidcraft_doc::Expr| {
        if millimetres && solidcraft_doc::expr::is_bare_number(e) { json!(format!("{} mm", e.trim())) } else { json!(e) }
    };
    // An edit of a Surface Extrude that names no start offset (a script's; the window sends an
    // empty one for none) keeps the stored one instead of
    // moving the walls back to the sketch plane. An edit
    // that names one still replaces it.
    if let FeatureKind::SurfaceExtrude { extent, .. } = &old.kind
        && cid == "surface.extrude"
        && let Some(start) = &extent.start_offset
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("start_offset").or_insert_with(|| stored_length(start));
    }
    // The Thicken window has one thickness box, which shows a varying thickness's first size
    // (#34045): an edit that leaves it at that (`is_stored_length`) keeps the thickness varying,
    // as Surface Extend's does; one that changes it makes that the thickness everywhere.
    // The stored places are in the frame of the sheet they are on: they go in as they are, and say so.
    let mut places_left_on = None;
    if let FeatureKind::Thicken { thickness, varying: Some(places), .. } = &old.kind
        && cid == "surface.thicken"
        && let Some(parameters) = params.as_object_mut()
        && super::varying_size::is_stored_length(s, parameters.get("thickness"), thickness)
    {
        parameters.insert("thickness".into(), crate::schema::sizes::given_back_as_saved(thickness, places, &stored_length));
        places_left_on = solidcraft_doc::sheet_of_places(&old.kind);
    }
    // The Extrude windows have no control for how a taper closes sharp corners, and the Surface
    // Extrude window none for a second side: an edit that names neither keeps the stored ones,
    // while it still tapers, or still goes the same way by a length.
    if let FeatureKind::Extrude { extent, .. } | FeatureKind::SurfaceExtrude { extent, .. } = &old.kind
        && matches!((cid, &old.kind), ("solid.extrude", FeatureKind::Extrude { .. }) | ("surface.extrude", FeatureKind::SurfaceExtrude { .. }))
        && let Some(parameters) = params.as_object_mut()
    {
        if let Some(corner) = &extent.corner
            && parameters.get("taper").is_some_and(|t| !t.is_null())
        {
            parameters.entry("corner").or_insert_with(|| json!(corner));
        }
        // The other names the command takes for a direction count as that direction.
        let same_way = parameters.get("direction").and_then(Value::as_str).is_none_or(|d| {
            let named = match d.to_ascii_lowercase().as_str() {
                "one_side" => "positive".to_string(),
                "reverse" | "flip" => "negative".to_string(),
                other => other.to_string(),
            };
            json!(extent.direction).as_str().is_some_and(|stored| stored.eq_ignore_ascii_case(&named))
        });
        if cid == "surface.extrude"
            && same_way
            && let Some(distance2) = &extent.distance2
            && !["to", "to_next", "through_all", "distance2"].iter().any(|key| parameters.contains_key(*key))
        {
            parameters.insert("distance2".into(), stored_length(distance2));
            if let Some(taper2) = &extent.taper2 {
                parameters.entry("taper2").or_insert_with(|| json!(taper2));
            }
        }
    }
    if let FeatureKind::Extrude { thin: Some(thin), .. } = &old.kind
        && cid == "solid.extrude"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("whole_curves").or_insert_with(|| json!(thin.whole_curves));
        parameters.entry("close_ends").or_insert_with(|| json!(thin.close_ends));
    }
    if let FeatureKind::Sweep { whole_curves, .. } = &old.kind
        && cid == "solid.sweep"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("whole_curves").or_insert_with(|| json!(whole_curves));
    }
    if let FeatureKind::Rib { whole_curves, copies_keep_side, .. } = &old.kind
        && (cid == "solid.rib" || cid == "solid.web")
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("whole_curves").or_insert_with(|| json!(whole_curves));
        parameters.entry("copies_keep_side").or_insert_with(|| json!(copies_keep_side));
    }
    if let FeatureKind::SurfaceExtrude { whole_curves, omit_construction, .. } = &old.kind
        && cid == "surface.extrude"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("whole_curves").or_insert_with(|| json!(whole_curves));
        parameters.entry("omit_construction").or_insert_with(|| json!(omit_construction));
    }
    // A match saved before a sheet's other faces were kept (#36287) leaves the rebuilt face alone
    // also when it is edited, as its window's OK does: what was made on that face still fits.
    if let FeatureKind::SurfaceMatch { keep_other_faces, .. } = &old.kind
        && cid == "surface.match"
        && params.get("keep_other_faces").is_none_or(Value::is_null)
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.insert("keep_other_faces".into(), json!(keep_other_faces));
    }
    if let FeatureKind::Split { whole_curves, sketch: Some(_), .. } = &old.kind
        && cid == "solid.split_body"
        && params.get("trim_planes").is_none_or(Value::is_null)
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("whole_curves").or_insert_with(|| json!(whole_curves));
    }
    // Split Body's dialog omits the script's body-local name selector. Keep it when the split
    // still targets the same body and keeps all pieces. An explicit point or null takes precedence.
    if let FeatureKind::Split { body, keep_name_at: Some(point), .. } = &old.kind
        && cid == "solid.split_body"
        && params.get("trim_piece").is_none_or(Value::is_null)
        && str_(&params, "body") == Some(body.as_ref())
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("keep_name_at").or_insert_with(|| json!(point));
    }
    if let FeatureKind::Revolve { convention, join_profile_arcs, join_profile_curves, .. } = &old.kind
        && cid == "solid.revolve"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("convention").or_insert_with(|| json!(convention));
        parameters.entry("join_profile_arcs").or_insert_with(|| json!(join_profile_arcs));
        parameters.entry("join_profile_curves").or_insert_with(|| json!(join_profile_curves));
    }
    let mut swapped_revolve_to = false;
    // The Revolve dialog reopens a To reference as the point stored with it and sends that point
    // back (#8527; the frames step has already put a component's point back as stored). The
    // trial turns to the reference itself, as the revolve will. As a plain point the stored point
    // would be refused when the redefine moves the axis through it, though the plane still holds
    // the axis.
    if let FeatureKind::Revolve { to: Some(stored), to_ref: Some(r), .. } = &old.kind
        && cid == "solid.revolve"
        && params.get("to").and_then(crate::params::vec3).is_some_and(|to| to.dist(stored.0) < 1e-6)
        && !revolve_reference_gone(s, &old)
        && let Some(parameters) = params.as_object_mut()
    {
        // A redefine in a component runs with its frame already applied to the picks (`frames`), so
        // the stored reference, which is in that frame, goes in as it is. The trial only checks
        // that the revolve builds; the stored reference itself is put back after it, so it keeps
        // exactly what it was (a plane of a moved component is never mapped again).
        if let Ok(reference) = serde_json::to_value(&r.0) {
            parameters.insert("to".into(), reference);
            swapped_revolve_to = true;
        }
    }
    if let FeatureKind::SurfaceRevolve { faced, stays_surface, whole_curves, omit_construction, .. } = &old.kind
        && cid == "surface.revolve"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("faced").or_insert_with(|| json!(faced));
        parameters.entry("stays_surface").or_insert_with(|| json!(stays_surface));
        parameters.entry("whole_curves").or_insert_with(|| json!(whole_curves));
        parameters.entry("omit_construction").or_insert_with(|| json!(omit_construction));
    }
    // A midsurface keeps how it treats its root fillets: the steps made from its sheets rely on it.
    if let FeatureKind::SurfaceMidsurface { bridge_root_fillets, .. } = &old.kind
        && cid == "surface.midsurface"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("bridge_root_fillets").or_insert_with(|| json!(bridge_root_fillets));
    }
    if let FeatureKind::SurfaceSweep { whole_curves, omit_construction, .. } = &old.kind
        && cid == "surface.sweep"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("whole_curves").or_insert_with(|| json!(whole_curves));
        parameters.entry("omit_construction").or_insert_with(|| json!(omit_construction));
    }
    if let FeatureKind::SurfaceLoft { faced, omit_construction, .. } = &old.kind
        && cid == "surface.loft"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("faced").or_insert_with(|| json!(faced));
        parameters.entry("omit_construction").or_insert_with(|| json!(omit_construction));
    }
    if let FeatureKind::SurfaceBoundary { omit_construction, .. } | FeatureKind::SurfaceNetwork { omit_construction, .. } = &old.kind
        && cid == "surface.boundary"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("omit_construction").or_insert_with(|| json!(omit_construction));
    }
    // A redefine that names no end continuity keeps the stored one (#20545): it does not depend on
    // the sections, so it carries over whatever they become.
    let stored_continuity = match &old.kind {
        FeatureKind::Loft { continuity, .. } if cid == "solid.loft" => Some(*continuity),
        FeatureKind::SurfaceLoft { continuity, .. } if cid == "surface.loft" => Some(*continuity),
        _ => None,
    };
    if let Some(continuity) = stored_continuity
        && continuity != [solidcraft_kernel::Continuity::G0; 2]
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("continuity").or_insert_with(|| json!(continuity));
    }
    // A redefine that does not name keep_circle_starts keeps the stored choice: like continuity it
    // does not depend on the sections.
    if let FeatureKind::Loft { keep_circle_starts: true, .. } = &old.kind
        && cid == "solid.loft"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("keep_circle_starts").or_insert_with(|| json!(true));
    }
    // A surface loft saved with sampled ends (before #20545's square ends) keeps them while its
    // continuity stays as it was, so its result does not move; one that picks other continuity
    // gets square ends, as a new one does.
    if let FeatureKind::SurfaceLoft { continuity, sampled_ends: true, .. } = &old.kind
        && cid == "surface.loft"
        && super::features::loft_continuity_param(&params, cid).is_ok_and(|asked| asked == *continuity)
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("sampled_ends").or_insert(json!(true));
    }
    // A redefine that names no connectors or end leaves keeps the stored ones (#16528), only
    // where the loft's sections stay as they were, in order: a connector's points name the curves
    // of each section by its place. A redefine that changes the sections and names none is
    // refused, so stored points are never put on other sections, and never dropped.
    let stored = match &old.kind {
        FeatureKind::Loft { connectors, leave, .. } if cid == "solid.loft" => Some((connectors.clone(), *leave)),
        FeatureKind::SurfaceLoft { connectors, leave, .. } if cid == "surface.loft" => Some((connectors.clone(), *leave)),
        _ => None,
    };
    if let Some((connectors, leave)) = stored {
        let keep_connectors = !connectors.is_empty() && params.get("connectors").is_none();
        let keep_leave = solidcraft_doc::LoftEndLeave::any_set(&leave) && params.get("leave").is_none();
        if keep_connectors || keep_leave {
            // The sections the redefine gives, read as the command reads them (on a copy: a face
            // section adds its sketch).
            let mut probe = s.scratch();
            let made = if cid == "solid.loft" {
                super::features::loft_kind(&mut probe, &params)?
            } else {
                super::surface::surface_loft_kind(&mut probe, &params)?
            };
            let same = match (&old.kind, &made) {
                (FeatureKind::Loft { sections: was, .. }, FeatureKind::Loft { sections: is, .. }) => was == is,
                (FeatureKind::SurfaceLoft { sections: was, .. }, FeatureKind::SurfaceLoft { sections: is, .. }) => was == is,
                _ => false,
            };
            if !same && keep_connectors {
                return Err(bad(
                    cmd,
                    format!(
                        "{} has connectors on its old sections, and the sections changed: give `connectors` for the new sections, or `[]` to remove them",
                        old.name
                    ),
                ));
            }
            if !same {
                return Err(bad(
                    cmd,
                    format!(
                        "{} has an end angle or strength on its old sections, and the sections changed: give `leave` for the new first and last sections, or `[null, null]` to remove it",
                        old.name
                    ),
                ));
            }
            if let Some(parameters) = params.as_object_mut() {
                if keep_connectors {
                    let points: Vec<&Vec<solidcraft_doc::LoftConnectorPoint>> = connectors.iter().map(|c| &c.points).collect();
                    parameters.insert("connectors".into(), json!(points));
                }
                if keep_leave {
                    parameters.insert("leave".into(), json!(leave));
                }
            }
        }
    }
    // A redefine keeps what the feature's result was (#21969): a surface body where it closes,
    // or a solid there in a feature saved before `stays_surface`. A null setting is none.
    let names_stays = params.get("stays_surface").is_some_and(|v| !v.is_null());
    let stays = match &old.kind {
        FeatureKind::SurfaceSweep { stays_surface, .. } if cid == "surface.sweep" => Some(*stays_surface),
        FeatureKind::SurfaceLoft { stays_surface, .. } if cid == "surface.loft" => Some(*stays_surface),
        FeatureKind::SurfaceOffset { stays_surface, .. } if cid == "surface.offset" => Some(*stays_surface),
        FeatureKind::SurfaceRuled { stays_surface, .. } if cid == "surface.ruled" => Some(*stays_surface),
        FeatureKind::SurfaceExtend { stays_surface, .. } if cid == "surface.extend" => Some(*stays_surface),
        _ => None,
    };
    if let Some(stays) = stays
        && !names_stays
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.insert("stays_surface".into(), json!(stays));
    }
    // The Extend window has no box for growing the target (#31077): an edit that names none keeps
    // it while the extension still goes up to a whole body (a face, a plane or a distance can't
    // take it).
    if let FeatureKind::SurfaceExtend { extend_target: true, .. } = &old.kind
        && cid == "surface.extend"
        && let Some(parameters) = params.as_object_mut()
        && parameters.get("up_to").is_some_and(|u| u.get("body").is_some() && u.get("point").is_none_or(Value::is_null))
    {
        parameters.entry("extend_target").or_insert_with(|| json!(true));
    }
    // The Surface Offset window has no choice of corners (#32027): an edit that names none keeps
    // the feature's, and one saved before it keeps moving each face on its own.
    if let FeatureKind::SurfaceOffset { corners, .. } = &old.kind
        && cid == "surface.offset"
        && let Some(parameters) = params.as_object_mut()
    {
        let kept = corners.unwrap_or(solidcraft_kernel::OffsetCorners::Apart);
        parameters.entry("corners").or_insert_with(|| json!(kept));
    }
    // The Surface Offset window has no box for the tolerance: an edit that names none keeps it.
    if let FeatureKind::SurfaceOffset { tolerance: Some(tolerance), .. } = &old.kind
        && cid == "surface.offset"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("tolerance").or_insert_with(|| json!(tolerance));
    }
    // The Unfold window has no input for the fixed point: an edit that names none keeps it while
    // the body is the same. `fixed: null` takes it away.
    if let FeatureKind::SheetUnfold { body, refold: false, fixed: Some(fixed) } = &old.kind
        && cid == "sheet.unfold"
        && let Some(parameters) = params.as_object_mut()
        && {
            let named = parameters.get("body").and_then(Value::as_str);
            // An unfold that named no body works on the only one there is. With the marker before
            // the unfold, the model lacks what the unfold saw, so nothing is assumed.
            let built = s.doc.marker.is_none_or(|marker| idx < marker);
            named == body.as_ref().map(|b| b.0.as_str())
                || (body.is_none() && built && matches!(s.model.state().bodies.as_slice(), [only] if Some(only.name.as_str()) == named))
        }
    {
        parameters.entry("fixed").or_insert_with(|| json!(fixed));
    }
    // An edit keeps the stored `grow`.
    if let FeatureKind::DeleteFace { grow, .. } = &old.kind
        && cid == "face.delete"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("grow").or_insert_with(|| json!(grow));
    }
    if let FeatureKind::Thread { continuous_flanks, cone_tip, start_on_face, .. } = &old.kind
        && cid == "solid.thread"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("continuous_flanks").or_insert_with(|| json!(continuous_flanks));
        // An older thread keeps its ends' ring cut, and so the names saved on its faces.
        parameters.entry("cone_tip").or_insert_with(|| json!(cone_tip));
        // An older thread keeps its groove started on the world axes (#16875).
        parameters.entry("start_on_face").or_insert_with(|| json!(start_on_face));
    }
    // A thread saved before holes were sized by their nominal diameter keeps the size it had
    // when it is edited without naming one. Its face kept as drawn (`face_as_drawn`, a Thread's
    // or a tapped Hole's) is not carried over: the edited thread sets its face to the thread's size.
    // Nor is a Thread's series taken from its designation's words (`series_from_designation`): the
    // edited thread saves the series `solid.thread` gives it.
    if let FeatureKind::Thread { old_auto_size: true, .. } = &old.kind
        && cid == "solid.thread"
        && let Some(parameters) = params.as_object_mut()
        && parameters.get("designation").is_none_or(|d| d.is_null() || d.as_str().is_some_and(|d| d.trim().is_empty()))
    {
        parameters.entry("old_auto_size").or_insert_with(|| json!(true));
    }
    // A redefine never lowers Tab and Slot's key floor: a removed plate's key is not handed out
    // again, whether or not the new parameters name `next_plate_key`.
    if let FeatureKind::TabSlot { next_plate_key: floor, .. } = &old.kind
        && cid == "solid.tab_slot"
        && let Some(parameters) = params.as_object_mut()
    {
        let given = parameters.get("next_plate_key").and_then(Value::as_u64).unwrap_or(0);
        parameters.insert("next_plate_key".into(), json!(given.max(u64::from(*floor))));
    }
    // Press-in hardware's hole is redefined by the command that made it: the Hole command would
    // drop the hardware it names and leave a plain hole of its size (#17752).
    if let FeatureKind::Hole { hardware: Some(h), .. } = &old.kind
        && cid == "solid.hole"
    {
        return Err(bad(cmd, format!("this hole is the mounting hole of an {} {}: redefine it with `sheet.hardware`", h.thread, h.kind.label())));
    }
    // A hole saved before a sketch on a derived plane started its holes at that plane keeps
    // starting at the surface when it is edited (#11538).
    if let FeatureKind::Hole { old_surface_start: true, .. } = &old.kind
        && cid == "solid.hole"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("old_surface_start").or_insert_with(|| json!(true));
    }
    if let FeatureKind::Hole { from_position: true, .. } = &old.kind
        && cid == "solid.hole"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("from_position").or_insert_with(|| json!(true));
    }
    // The Hole dialog reopens a To reference as the point stored with it and sends that point
    // back (#8527). The trial drills to the reference itself: a plane's stored point is its
    // origin, which can lie behind the hole, so as a plain point it would be refused. A hole kept
    // in its component's frame is shown where the component puts it; the point sent is read in
    // that frame, as `hole_with` reads it.
    let sent_to = |to: cad_values::Vec3, in_component: bool| {
        if in_component && crate::frames::mapped() {
            solidcraft_doc::mat_inverse(&s.active_component_frame()).map(|inverse| solidcraft_doc::apply_point(&inverse, to))
        } else {
            Some(to)
        }
    };
    if let FeatureKind::Hole { to: Some(stored), to_ref: Some(r), position_in_component, .. } = &old.kind
        && cid == "solid.hole"
        && params
            .get("to")
            .and_then(crate::params::vec3)
            .and_then(|to| sent_to(to, *position_in_component))
            .is_some_and(|to| to.dist(stored.0) < 1e-6)
        && let Ok(reference) = serde_json::to_value(&r.0)
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.insert("to".into(), reference);
    }
    // A hole saved before an explicit direction was kept still mirrors one that leaves its face.
    // A redefine that gives a different direction is the user's explicit direction: it is kept as
    // given, so the flag is not carried over. The same direction (the Hole window sends the
    // stored one back whatever else it changes), or none, keeps the hole as drilled.
    if let FeatureKind::Hole { mirror_outward: true, direction: stored, .. } = &old.kind
        && cid == "solid.hole"
        && !super::features::hole_direction_changed(s, stored, params.get("direction"))
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("mirror_outward").or_insert_with(|| json!(true));
        // An edit that names no direction keeps the stored one, so a start in the air still finds
        // the face its axis leaves (the command snaps a start only along a direction it is given).
        if parameters.get("direction").is_none_or(Value::is_null)
            && let Ok((_, dir)) = super::features::dir_expr_now(s, stored.clone(), "direction", "solid.hole")
        {
            parameters.insert("direction".into(), json!([dir.x, dir.y, dir.z]));
        }
    }
    // The Hole window has no depth origin yet: an edit that gives none keeps a hole measured from
    // its position (#21556).
    if let FeatureKind::Hole { measure_from: solidcraft_doc::HoleMeasure::Position, .. } = &old.kind
        && cid == "solid.hole"
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("measure_from").or_insert_with(|| json!("position"));
    }
    // An edit that sends no tolerance class keeps the hole's while its new thread takes it (one of
    // the internal classes the thread service gives it), and drops it with a size that doesn't
    // (#16336). The thread is the size it comes to, as `solid.hole` reads it: a text parameter or
    // expression evaluated, a designation as written. A class the edit sends, an empty one
    // included, is the hole's.
    if let FeatureKind::Hole { thread_class: Some(class), .. } = &old.kind
        && cid == "solid.hole"
        && let Some(parameters) = params.as_object_mut()
        && !parameters.contains_key("thread_class")
        && let Some(thread) = parameters.get("thread").and_then(Value::as_str)
        && let Ok(tapped) = super::threads::tapped_thread(&s.doc.eval_thread_designation(thread.trim(), &s.doc.param_values().0))
        && tapped.check_class(class, true).is_ok()
    {
        parameters.insert("thread_class".into(), json!(class));
    }
    // A tapped hole of an older design keeps the drill it was saved with (`saved_drill_for`: an
    // older release's, which the thread service's range may not hold) through an edit that keeps
    // its size and gives that drill, as its window sends it: the command is run without the drill,
    // and the hole is given it back below with its mark and, while its thread is written as it
    // was, whether its drill follows the thread. An edit that picks another size, or gives another
    // drill or none, is the command's to drill and check, and drops the mark.
    let saved_drill = match &old.kind {
        FeatureKind::Hole { saved_drill_for: Some(size), diameter, thread, auto_thread_diameter, .. } if cid == "solid.hole" => {
            let vals = s.doc.param_values().0;
            let read = |t: &str| super::threads::tapped_thread(&s.doc.eval_thread_designation(t, &vals)).ok();
            let length = solidcraft_doc::expr::Kind::Length;
            let mm = |e: &str| s.doc.eval(&s.doc.with_design_unit(e, length), length).ok();
            let given = params.get("thread").and_then(Value::as_str).map(str::trim);
            let same_size = given.and_then(read).is_some_and(|t| t.designation == *size);
            let given_mm = crate::params::expr(&params, "diameter").and_then(|e| mm(e.as_str()));
            let same_drill = given_mm.zip(mm(diameter.as_str())).is_some_and(|(a, b)| (a - b).abs() <= 1e-9);
            let clearance = params.get("clearance").is_some_and(|c| !c.is_null());
            let follows = given == thread.as_deref().map(str::trim) && *auto_thread_diameter;
            (same_size && same_drill && !clearance).then(|| (diameter.clone(), size.clone(), follows))
        }
        _ => None,
    };
    if saved_drill.is_some()
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.remove("diameter");
    }
    // Members keep their names through an edit, unless it gives them another name. A copy names
    // its members by position: they are pinned to their members first, so a member taken out
    // doesn't hand its name to the next. Pair ids are never reused, so `next_pair` never goes
    // below the feature's own, nor to an id it has, whatever the edit says, and a removed pair's
    // id is never named again.
    if let FeatureKind::FrameMember { names, next_pair, pairs, .. } = &old.kind
        && cid == "frame.member"
        && let Some(parameters) = params.as_object_mut()
    {
        // A corner's member named by this frame's own name is its own: `frame.member` takes it without the name.
        for m in
            parameters.get_mut("corners").and_then(Value::as_array_mut).into_iter().flatten().filter_map(|c| c.get_mut("members")?.as_array_mut())
        {
            for m in m.iter_mut().filter_map(Value::as_object_mut) {
                if m.get("feature").and_then(Value::as_str) == Some(old.name.as_str()) {
                    m.remove("feature");
                }
            }
        }
        let mut named = parameters.get("pairs").and_then(Value::as_array).into_iter().flatten().filter_map(|p| p.get("id")?.as_str());
        if let Some(id) = named.find(|id| removed_pair_id(&old.kind, id)) {
            return Err(bad(cmd, removed_pair_message(id)));
        }
        let past_ids = pairs.iter().filter_map(|p| solidcraft_doc::frame::parse_pair_id(&p.id)).max().map_or(0, |n| n.saturating_add(1));
        let given = match parameters.get("next_pair") {
            None | Some(Value::Null) => Some(0),
            // Anything else is `frame.member`'s to refuse.
            Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()),
        };
        if let Some(given) = given {
            parameters.insert("next_pair".into(), json!(given.max(*next_pair).max(past_ids)));
        }
        let names = (!old.body_names.is_empty()).then(|| super::browser::member_pins(s, id)).flatten().unwrap_or_else(|| names.clone());
        let kept: BTreeMap<&String, &String> =
            names.iter().filter(|(line, _)| member_group_name(&old.kind, line) == given_group_name(parameters, line)).collect();
        if !kept.is_empty() {
            parameters.entry("names").or_insert_with(|| json!(kept));
        }
    }
    // A fold keeps the side that stays, decided when it was made, through an edit that names
    // neither a side nor a fixed point: the side is never decided again.
    if let FeatureKind::SheetFold { stays: Some(side), .. } = &old.kind
        && cid == "sheet.fold"
        && let Some(parameters) = params.as_object_mut()
        && parameters.get("stays").is_none_or(Value::is_null)
        && parameters.get("fixed").is_none_or(Value::is_null)
    {
        parameters.insert("stays".into(), json!(side));
    }
    // A hole's and a primitive's `targets` are the bodies it takes part in: an edit that names
    // them changes them (#17623), rather than the old participants overriding them. An explicitly
    // empty `targets: []` on a Hole clears stored participants back to automatic scoping (#25466).
    let explicit_participants = params.get("participants").is_some();
    let has_target_features_param = params.get("target_features").is_some_and(|v| match v {
        Value::Array(a) => !a.is_empty(),
        Value::Number(_) => true,
        Value::String(s) => !s.trim().is_empty(),
        _ => false,
    });
    // A hole's `body` given alone is the one body drilled, as `solid.hole` reads it (#36994).
    let hole_body = matches!(old.kind, FeatureKind::Hole { .. })
        && !explicit_participants
        && params.get("body").and_then(Value::as_str).is_some_and(|b| !b.trim().is_empty());
    let targets_are_participants = hole_body
        || matches!(
            old.kind,
            FeatureKind::Hole { .. }
                | FeatureKind::Box { .. }
                | FeatureKind::Cylinder { .. }
                | FeatureKind::Sphere { .. }
                | FeatureKind::Torus { .. }
                | FeatureKind::Cone { .. }
                | FeatureKind::Wedge { .. }
        ) && !explicit_participants
            && (has_target_features_param
                || params.get("targets").and_then(Value::as_array).is_some_and(|t| !t.is_empty() || matches!(old.kind, FeatureKind::Hole { .. })));
    // An extrude's explicit All (`all_bodies_touched` with no targets) takes every body it
    // touches: the old participants are no scope of its, and none are kept.
    let all_touched = params.get("all_bodies_touched").and_then(Value::as_bool) == Some(true)
        && params.get("targets").and_then(Value::as_array).is_none_or(|t| t.is_empty())
        && !has_target_features_param;
    if !old.participants.is_empty()
        && !targets_are_participants
        && let Some(parameters) = params.as_object_mut()
    {
        let kept = if all_touched { json!([]) } else { json!(old.participants) };
        parameters.entry("participants").or_insert(kept);
    }
    if !old.participant_features.is_empty()
        && !targets_are_participants
        && !all_touched
        && !explicit_participants
        && let Some(parameters) = params.as_object_mut()
    {
        parameters.entry("target_features").or_insert_with(|| json!(old.participant_features));
    }
    let flange_corners = if matches!(old.kind, FeatureKind::SheetFlange { .. })
        && cid == "sheet.flange"
        && params.get("type").and_then(Value::as_str).map_or_else(|| params.get("edges").is_some(), |t| t.eq_ignore_ascii_case("edge"))
    {
        let corners = super::sheet::flange_corners(s, &params, cmd)?;
        if let Some(parameters) = params.as_object_mut() {
            parameters.remove("corners");
        }
        Some(corners)
    } else {
        None
    };
    // Run the constructor on a scratch session: failed edits must not disturb sketch mode,
    // selections, component authoring state or the original feature's definition.
    let mut trial = s.scratch();
    // What the trial computes is kept for the session's own evaluation at the end: the cache may
    // hold only the last few states of a large design, which would be computed twice.
    let kept = s.model.kept();
    let shared = kept.clone().unwrap_or_default();
    trial.model.keep(Some(shared.clone()));
    trial.active_component = old.component;
    // An extrude leaving the component it started is rebuilt where it goes.
    if let super::extrude_component::Change::Leave { to, .. } = &ownership {
        trial.active_component = *to;
        trial.active_occurrence_path = None;
    }
    let first_end = match &old.kind {
        FeatureKind::FrameEndCap { ends, .. } => ends.first().map(|e| &e.plane),
        FeatureKind::FrameEndPlate { ends, .. } => ends.first().map(|e| &e.plane),
        _ => None,
    };
    if let Some(anchor) = first_end.and_then(super::sketch::face::anchor) {
        trial.active_occurrence_path = (!anchor.author_path.is_empty()).then(|| anchor.author_path.clone());
    }
    if let FeatureKind::FrameGusset { supports, .. } = &old.kind
        && let Some(anchor) = supports.first().and_then(|s| super::sketch::face::anchor(&s.plane))
    {
        trial.active_occurrence_path = (!anchor.author_path.is_empty()).then(|| anchor.author_path.clone());
    }
    if let FeatureKind::FrameJointPlate { joints, .. } = &old.kind
        && let Some(anchor) = joints.first().and_then(|j| super::sketch::face::anchor(&j.plane))
    {
        trial.active_occurrence_path = (!anchor.author_path.is_empty()).then(|| anchor.author_path.clone());
    }
    if let FeatureKind::Emboss { face: Some(face), .. } = &old.kind {
        trial.active_occurrence_path = (!face.author_path.is_empty()).then(|| face.author_path.clone());
    }
    if let FeatureKind::FramePlate { plane, .. } = &old.kind
        && let Some(anchor) = solidcraft_doc::face_anchor::plane_face_anchor(plane)
    {
        trial.active_occurrence_path = (!anchor.author_path.is_empty()).then(|| anchor.author_path.clone());
    }
    trial.active_sketch = None;
    trial.sketching_view = None;
    trial.selection = s.selection.clone();
    // Keep the original identity as a suppressed placeholder. The constructor and
    // any ownership boundary it adds go AFTER this slot, so discarding its temporary
    // feature leaves auxiliary history after the rewritten original.
    if let Some(slot) = trial.doc_mut().feature_mut(id) {
        slot.suppressed = true;
        // An Endplate Connector lets go of its ends and mark here, so its constructor doesn't
        // take them for another's; [`keep_end_plate_ends`] gives them back.
        if let FeatureKind::FrameEndPlate { ends, mark, .. } = &mut slot.kind {
            ends.clear();
            mark.clear();
        }
    }
    // Combine may need independent copies of its inputs. Insert them before the slot
    // that consumes them. The constructor continues after the slot once it has its inputs.
    trial.doc_mut().marker = Some(if cid == "solid.combine" { idx } else { idx + 1 });
    trial.refresh();
    // The model the edited feature drills into: where a hole's entry is found again below.
    let model_before = trial.model.state();
    // Places left as they are saved are where their sheet is shown. With it suppressed or deleted that
    // is nowhere, and another sheet can't take them: refused as the feature is, until it is given again.
    if let Some(sheet) = places_left_on
        && super::surface::sheet_now(&model_before, sheet).is_none()
    {
        return Err(bad(cmd, solidcraft_doc::sheet_of_places_gone(sheet)));
    }
    // An Edge Flange's window sends back the points its edges were picked at. A change before
    // the flange may have moved those edges (a sketch dimension): the rebuild finds them by their
    // names, and so does an edit that sends the same points (#31498). A point the edit moved is
    // the edit's own pick, and so is every point of an edit that names another body.
    if let FeatureKind::SheetFlange { edges: stored, body, .. } = &old.kind
        && cid == "sheet.flange"
        && let named = params.get("body").and_then(Value::as_str).map(str::to_owned)
        && named.as_deref().is_none_or(|named| body.as_ref().is_none_or(|b| b.0 == named))
        && let Some(sent) = params.get_mut("edges").and_then(Value::as_array_mut)
    {
        let within = named.as_deref().or(body.as_ref().map(|b| b.0.as_str()));
        let bodies: Vec<&solidcraft_doc::ModelBody> = model_before.bodies.iter().filter(|b| within.is_none_or(|n| n == b.name)).collect();
        for ((item, e), name) in sent.iter_mut().zip(stored).zip(&old.edge_names) {
            // A bare point, [x, y, z] or {x, y, z}, or an edge's {point, …}: an object with any
            // of an edge's keys is an edge, as `sheet::flange_edge` reads it, and one without its
            // `point` is left for the constructor to refuse.
            let edge = item.as_object().is_some_and(|o| ["point", "angle", "height", "segments"].iter().any(|k| o.contains_key(*k)));
            let point = if edge { item.get_mut("point") } else { Some(&mut *item) };
            let Some(point) = point.filter(|p| crate::params::vec3(p).is_some_and(|p| p.dist(e.point.0) < 1e-9)) else { continue };
            if name.is_empty() {
                continue;
            }
            if let Some(now) = bodies.iter().find_map(|b| solidcraft_doc::naming::find_edge(b, name, e.point.0).ok()) {
                *point = json!([now.x, now.y, now.z]);
            }
        }
    }
    // The edited feature keeps its name. Its temporary replacement needs a fresh one while
    // the original remains in the trial as a placeholder (including construction planes).
    if let Some(parameters) = params.as_object_mut() {
        parameters.remove("name");
    }
    // An edit of a pattern of components that sends the placements picked (as the Pattern window
    // does for one that copies from placements it names) copies from those alone (#34928).
    let picked_placements = params.get("occurrences").and_then(Value::as_array).is_some_and(|paths| !paths.is_empty());
    trial.redefining = Some(id);
    // A fillet or chamfer is built once, in place, by the trial's evaluation below: its
    // constructor only makes the feature (its picks are read from the model before it), instead
    // of also building a temporary copy that is thrown away (the round built twice per edit).
    let blend = matches!(spec.id, "solid.fillet" | "solid.chamfer");
    trial.construct_only = blend;
    let r = {
        // Offset Plane and Trim have no parameter mapping in `frames::map_local`: their constructors
        // map a world plane themselves, or capture a face directly in the authoring frame. Surface
        // from Net neither: a `world` net is taken into the component's frame by its constructor,
        // as a new one is (a `component` net is kept as given).
        // The commands of `picks_stay_world` take their picks in the world, as a new one does, and no
        // table row maps them: their constructors take them into the component's frame.
        let _world = (matches!(spec.id, "construct.plane.offset" | "frame.trim" | "surface.from_net") || crate::frames::picks_stay_world(spec.id))
            .then(crate::frames::world_geometry);
        // A dialog sends every value of the feature, also those it was saved with and nobody
        // touched (#38118). The ones it changes are checked against them below.
        let _saved = super::features::SavedValues::keep(&s.doc, old.kind.values().into_iter().map(|(_, value)| value));
        spec.run_nested_continuing(&mut trial, &params)
    };
    trial.construct_only = false;
    trial.redefining = None;
    // The plane being edited is not built in the trial: asking for it as its own base fails there
    // before the check below is reached (#3567).
    let r = r.map_err(|e| {
        // Geometry built on the edited plane has nothing to stand on in the trial, and each kind
        // says so in its own words: name it instead.
        if is_construction(&old.kind)
            && let Some(used) = named_built_on(&s.doc, &params, id)
        {
            return built_on_itself(cmd, &old.name, &used);
        }
        if matches!(old.kind, FeatureKind::ConstructionPlane { .. })
            && e.to_string().contains(&format!("construction plane `{}` is on a face", old.name))
        {
            return bad(cmd, format!("{} can't be built on itself: pick another plane or face", old.name));
        }
        e
    })?;
    let made = r.get("feature").and_then(Value::as_u64).ok_or_else(|| match r.get("occurrences") {
        // A pattern of picked placements adds them again once and keeps no feature (#22942).
        Some(_) => bad(
            cmd,
            format!(
                "a pattern of picked placements adds new placements once and is not kept in the timeline, so `{}` can't be changed into one: make it as a new pattern instead",
                old.name
            ),
        ),
        None => bad(cmd, format!("`{cid}` did not make a feature")),
    })?;
    let mut new = trial.doc.feature(made).cloned().ok_or_else(|| bad(cmd, format!("`{cid}` did not make a feature")))?;
    refuse_later_face_plane(&s.doc, &old, &new.kind, cmd)?;
    // A session can keep an edit that fails: how many bodies it makes isn't known then.
    let failed = trial.model.result(made).is_some_and(|r| r.error.is_some());
    let built = (!failed).then(|| made_bodies_of(&trial, made).len());
    // A support edit keeps the local frame unless the caller explicitly replaces or clears it.
    if params.get("attachment").is_none()
        && let (
            FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Attached { attachment, .. } },
            FeatureKind::ConstructionPlane { plane },
        ) = (&old.kind, &mut new.kind)
    {
        *plane = solidcraft_doc::PlaneRef::Attached { base: Box::new(plane.clone()), attachment: attachment.clone() };
    }
    if let Some(kept) = &kept_vectors {
        keep_saved_values(&old.kind, &mut new.kind, kept).map_err(|why| bad(cmd, why))?;
    }
    super::features::check_changed_values(&s.doc, &old.kind, &new.kind, cmd)?;
    let shown_by_join = newly_shown_by_join(s, &trial, &model_before, idx);
    // A pattern of components redefined by component name (as scripts and older windows send it)
    // keeps each old seed whose component stays in the new list. A component it copied from two of
    // its placements (#34451) is named once, and stays listed once for each of them. One redefined
    // by the placements picked copies from those.
    if let (FeatureKind::Pattern { seeds, components: before, .. }, FeatureKind::Pattern { components: after, seeds: copied_from, .. }) =
        (&old.kind, &mut new.kind)
        && !picked_placements
        && copied_from.is_empty()
        && !seeds.is_empty()
        && trial.doc.is_component_pattern(made)
    {
        copied_from.extend(seeds.iter().copied().filter(|seed| trial.doc.occurrences.iter().any(|o| o.id == *seed && after.contains(&o.component))));
        if solidcraft_doc::Document::lists_a_component_twice(before) {
            // How many times each named component is listed: as often as before for one named once
            // that was listed more than once (each of its placements still copied), else as named.
            let listings = |component: u64| {
                let times = before.iter().filter(|c| **c == component).count();
                let named = after.iter().filter(|c| **c == component).count();
                let placed =
                    copied_from.iter().filter(|seed| trial.doc.occurrences.iter().any(|o| o.id == **seed && o.component == component)).count();
                if named == 1 && times > 1 { times.min(placed).max(1) } else { named }
            };
            // The listings kept stay in their old order, so the copies of each keep their block
            // (and their ids and joints) through an edit of the spacing or count; a component newly
            // named follows them.
            let mut listed: Vec<u64> = Vec::with_capacity(before.len().max(after.len()));
            for &component in before.iter().chain(after.iter()) {
                if after.contains(&component) && listed.iter().filter(|c| **c == component).count() < listings(component) {
                    listed.push(component);
                }
            }
            *after = listed;
        }
    }
    // Saved before a sweep along a body's edges followed `stays_surface` (#36288): redefined along
    // edges without naming the setting, it keeps both the solid it made and the setting it saved,
    // which it follows once it is moved onto a sketch's curves.
    if !names_stays
        && let (
            FeatureKind::SurfaceSweep { path_body: Some(_), edge_path_stays: false, .. },
            FeatureKind::SurfaceSweep { path_body: Some(_), edge_path_stays, .. },
        ) = (&old.kind, &mut new.kind)
    {
        *edge_path_stays = false;
    }
    // A conversion keeps how its bends end through an edit: a design saved before they ended by
    // their panels is not reshaped by changing something else.
    if let FeatureKind::SheetConvert { panel_clearance: was, .. } | FeatureKind::SheetSurfaceConvert { panel_clearance: was, .. } = &old.kind
        && let FeatureKind::SheetConvert { panel_clearance, .. } | FeatureKind::SheetSurfaceConvert { panel_clearance, .. } = &mut new.kind
    {
        *panel_clearance = *was;
    }
    // The trial turned to the reference to see that the revolve builds. The feature keeps the
    // reference as it is stored, and its point.
    if swapped_revolve_to
        && let (FeatureKind::Revolve { to: was, to_ref: was_ref, .. }, FeatureKind::Revolve { to, to_ref, .. }) = (&old.kind, &mut new.kind)
    {
        *to = *was;
        *to_ref = was_ref.clone();
    }
    if let FeatureKind::Pattern { components, occurrences, seeds: was_seeded, .. } = &old.kind
        && !occurrences.is_empty()
    {
        let made_is_comp_pattern = trial.doc.is_component_pattern(made);
        let removed = match &mut new.kind {
            FeatureKind::Pattern { components: after, occurrences: copies, seeds, .. } if made_is_comp_pattern => {
                // The constructor built a temporary pattern. Rebuild the edited feature with its
                // original placements so a spacing or count edit keeps its surviving ids. Given
                // the placements picked, each listing still copied from the same placement keeps
                // its copies, one newly picked takes the constructor's, and one no longer picked
                // loses its own (#34928).
                let edited = if picked_placements {
                    edited_pattern_copies(
                        &trial.doc,
                        (components.as_slice(), was_seeded.as_slice(), occurrences.as_slice()),
                        (after.as_slice(), seeds.as_slice(), copies.as_slice()),
                    )
                } else {
                    (*after == *components).then(|| occurrences.clone())
                };
                match edited {
                    Some(edited) => {
                        let stay: std::collections::HashSet<u64> = edited.iter().copied().collect();
                        let temporary = std::mem::replace(copies, edited);
                        temporary.into_iter().chain(occurrences.iter().copied()).filter(|copy| !stay.contains(copy)).collect::<Vec<u64>>()
                    }
                    None => occurrences.clone(),
                }
            }
            _ => occurrences.clone(),
        };
        trial.doc_mut().remove_occurrences(&removed.into_iter().collect());
    }
    // A box or wedge moved or pasted into a turned component keeps its turn through an edit of its
    // size: the edit rebuilds it square to the component, which would swing it (and its holes) back.
    if let (FeatureKind::Box { turn: before, .. }, FeatureKind::Box { turn: after, .. })
    | (FeatureKind::Wedge { turn: before, .. }, FeatureKind::Wedge { turn: after, .. }) = (&old.kind, &mut new.kind)
    {
        *after = *before;
    }
    // So does a scale by different factors: they stay along the directions it was made with.
    if let (FeatureKind::Scale { turn: before, .. }, FeatureKind::Scale { factors: Some(_), turn: after, .. }) = (&old.kind, &mut new.kind) {
        *after = *before;
    }
    // A reversed plane stays turned over the way it was saved (#30164): one seen from behind
    // about its y axis (written by hand or by a script) keeps that, so its x axis does not swing.
    if let (
        FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Flipped { about_y: before, .. } },
        FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Flipped { about_y: after, .. } },
    ) = (&old.kind, &mut new.kind)
    {
        *after = *before;
    }
    if let (FeatureKind::Hole { points: Some(before), .. }, FeatureKind::Hole { points: Some(after), .. }) = (&old.kind, &mut new.kind) {
        after.legacy_face_roles = before.legacy_face_roles && before.sketch == after.sketch && before.ids == after.ids;
    }
    // A recess, near and far each, that comes back at the text it had under the same bolt and head
    // keeps whether the head sized it (#36051): the Hole window sends a recess sized to the head
    // with another `head_gap` as its numbers, and leaves out one typed to the head's own size, and
    // neither turns into the other by an OK. A recess given another size, or a new bolt or head,
    // is as the command recorded it; so is one of a hole that had no allowance and no record of
    // it, an older design's, which takes its first allowance by the window. The window sends the
    // far seat as its sizes: such a hole's far recess as wide as its near one is the head's too.
    let recess = |f: &Feature, far: bool| {
        // A bare number is millimetres, which the window writes out.
        let written = |d: &str| if solidcraft_doc::expr::is_bare_number(d) { format!("{} mm", d.trim()) } else { d.to_string() };
        solidcraft_doc::hole_recess_text(f, far).map(|(countersink, d)| (countersink, written(d)))
    };
    let keep = |far: bool| {
        let (FeatureKind::Hole { clearance: Some(was), allowance, .. }, FeatureKind::Hole { clearance: Some(bolt), .. }) = (&old.kind, &new.kind)
        else {
            return None;
        };
        if (&was.size, &was.head) != (&bolt.size, &bolt.head) || recess(&old, far) != recess(&new, far) {
            return None;
        }
        let record = if far { &was.far_head_diameter } else { &was.head_diameter };
        if record.is_some() || allowance.is_some() {
            return Some(record.clone());
        }
        (far && was.head_diameter.is_none() && recess(&old, true) == recess(&old, false)).then(|| bolt.head_diameter.clone())
    };
    let (near, far) = (keep(false), keep(true));
    // A tapped hole's record of the head that sized its recess stays while it comes back tapped,
    // with no bolt and the recess at the text it had: the Hole window shows a tapped hole's recess
    // as its numbers, and sends them back.
    let tapped_record = match (&old.kind, &new.kind) {
        (FeatureKind::Hole { thread: Some(_), clearance: Some(was), .. }, FeatureKind::Hole { thread: Some(_), clearance: None, .. })
            if recess(&old, false) == recess(&new, false) && recess(&old, true) == recess(&new, true) =>
        {
            Some(was.clone())
        }
        _ => None,
    };
    if let (Some(was), FeatureKind::Hole { clearance, .. }) = (tapped_record, &mut new.kind) {
        *clearance = Some(was);
    }
    if let FeatureKind::Hole { clearance: Some(bolt), .. } = &mut new.kind {
        if let Some(record) = near {
            bolt.head_diameter = record;
        }
        if let Some(record) = far {
            bolt.far_head_diameter = record;
        }
    }
    // A tapped hole's half-turn flank faces stay through a redefine, and so does an older one's drill
    // before its wall is set to the thread's size.
    if let (
        FeatureKind::Hole { half_turn_flanks: before, drilled_then_sized: drilled_before, .. },
        FeatureKind::Hole { half_turn_flanks: after, drilled_then_sized: drilled_after, .. },
    ) = (&old.kind, &mut new.kind)
    {
        *after = *before;
        *drilled_after = *drilled_before;
    }
    // The older design's drill the edit keeps (above), with its mark.
    if let Some((drill, size, follows)) = saved_drill
        && let FeatureKind::Hole { diameter, saved_drill_for, auto_thread_diameter, .. } = &mut new.kind
    {
        *diameter = drill;
        *saved_drill_for = Some(size);
        *auto_thread_diameter = follows;
    }
    // The Hole window's Face pick is the entry a hole was snapped to, and OK sends it back as the
    // position. A hole measured from its position (#21556) would then be measured from its entry
    // and change depth: a position that is the entry of the old one, in the model now or the one
    // before the hole, stays the old position (and its expressions).
    if let (
        FeatureKind::Hole {
            position: was, at: was_at, direction: was_dir, measure_from: solidcraft_doc::HoleMeasure::Position, points: None, ..
        },
        FeatureKind::Hole { position, at, measure_from: solidcraft_doc::HoleMeasure::Position, points: None, references, .. },
    ) = (&old.kind, &mut new.kind)
        && references.is_empty()
        && let Some(dir) = solidcraft_doc::literal_dir(was_dir)
    {
        let now = s.model.state();
        let is_entry = [&model_before, &now].into_iter().any(|st| {
            let (a, b) = (solidcraft_doc::hole_start(st, &old, was.0, dir), position.0);
            (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4
        });
        if is_entry {
            *position = *was;
            *at = was_at.clone();
            // The entry face's name the snapped point took would move the position back onto
            // the face at every rebuild: the position keeps the name it had (its slot is first).
            if let Some(name) = new.face_names.get_mut(0) {
                *name = old.face_names.first().cloned().unwrap_or_default();
            }
        }
    }
    if matches!(new.kind, FeatureKind::CapturePosition { .. }) {
        trial.last_capture_state = trial.doc.replay_occurrence_transforms().ok();
    }
    if let (FeatureKind::Emboss { face: Some(before), .. }, FeatureKind::Emboss { face: Some(after), .. }) = (&old.kind, &mut new.kind)
        && before.body == after.body
        && before.path == after.path
        && before.author_path == after.author_path
        && before.at.dist(after.at.0) < 1e-8
    {
        *after = before.clone();
    }
    // A thickness edit keeps the saved construction when its source list stays the same.
    if let (
        FeatureKind::Thicken { bodies: previous, symmetric: true, form_half_walls: Some(saved), form_planar_walls: before, .. },
        FeatureKind::Thicken { bodies: current, symmetric: true, form_half_walls, form_planar_walls: after, .. },
    ) = (&old.kind, &mut new.kind)
        && previous == current
        && before == after
    {
        *form_half_walls = Some(saved.clone());
    }
    // A perforation keeps its outline through an edit that names no sketch (the Perforate dialog has no outline).
    if let (FeatureKind::SheetPerforate { sketch: Some(before), profiles: picked, .. }, FeatureKind::SheetPerforate { sketch, profiles, .. }) =
        (&old.kind, &mut new.kind)
        && sketch.is_none()
        && params.get("sketch").is_none()
    {
        *sketch = Some(*before);
        *profiles = picked.clone();
    }
    // A Join To Object keeps its rule for the bodies it runs to through an edit that doesn't
    // say: an older design's still joins them whatever its targets say (#6424), and one from
    // before #6424 still leaves them apart (#8151). Either side can run to one: `to`, or the
    // second side's `to2` (#24929).
    if let (
        FeatureKind::Extrude { extent: before, operation: Operation::Join, .. },
        FeatureKind::Extrude { extent: after, operation: Operation::Join, .. },
    ) = (&old.kind, &mut new.kind)
        && (before.to.is_some() || before.to2.is_some())
        && (after.to.is_some() || after.to2.is_some())
        && params.get("to_body_apart").is_none()
    {
        after.to_body_apart = before.to_body_apart;
    }
    keep_from_level_on_the_same_face(s, &old, &mut new);
    keep_from_curved_level_on_the_same_face(s, &old, &mut new);
    keep_scale_thread_records(&old, &mut new);
    keep_connectors_nearest_for_the_same_points(&old.kind, &mut new.kind);
    keep_pattern_path_start_for_the_same_picks(s, &old, &mut new);
    let on_its_rails = keep_rails_leaning_for_the_same_loft(s, &old, &mut new);
    keep_loft_spacing(&old.kind, &mut new.kind);
    keep_rebuild_directions(&old.kind, &mut new.kind);
    keep_match_side(&old.kind, &mut new.kind);
    keep_pick_clamped_for_the_same_picks(&old, &mut new);
    let resized = keep_saved_radii_for_the_same_round(s, &old, &mut new);
    keep_to_snapped_face_on_the_same_pick(&old, &mut new);
    keep_to_guessed_end(&old, &mut new);
    solidcraft_doc::keep_one_sided_direction(&s.model, &old, &mut new);
    solidcraft_doc::keep_ruled_chain_side(&s.doc, &s.model.state_before(old.id), &old, &mut new);
    // An old design's Through All keeps the side Direction names through an edit that stays
    // Through All, so the window's preview and arrow show the material that was there (#13198).
    if let (FeatureKind::Extrude { extent: before, .. }, FeatureKind::Extrude { extent: after, .. }) = (&old.kind, &mut new.kind) {
        after.through_all_by_direction = before.through_all_by_direction && after.through_all && after.to.is_none();
    }
    let given = match &new.kind {
        FeatureKind::Extrude { extent, .. } | FeatureKind::SurfaceExtrude { extent, .. } => {
            [extent.to_ref.is_some(), extent.from_ref.is_some(), extent.to2_ref.is_some()]
        }
        // A revolve's reference that is gone (its construction plane was deleted) is not brought
        // back: the stored point it was shown as stays what the revolve turns to.
        FeatureKind::Revolve { to_ref, .. } => [to_ref.is_some() || revolve_reference_gone(s, &old), false, false],
        FeatureKind::Hole { to_ref, .. } => [to_ref.is_some(), false, false],
        _ => [false; 3],
    };
    keep_object_refs(&old, &mut new, given);
    // A boundary surface's loop of sketch curves and its curve network are one command's two
    // forms: an edit may turn one into the other.
    let boundary = |k: &FeatureKind| matches!(k, FeatureKind::SurfaceBoundary { .. } | FeatureKind::SurfaceNetwork { .. });
    // `sheet.flange` is one command and one dialog with three forms (base, contour and edge):
    // an edit may turn one into another (#25340).
    let sheet_flange =
        |k: &FeatureKind| matches!(k, FeatureKind::SheetBase { .. } | FeatureKind::SheetContour { .. } | FeatureKind::SheetFlange { .. });
    if std::mem::discriminant(&new.kind) != std::mem::discriminant(&old.kind)
        && !(boundary(&new.kind) && boundary(&old.kind))
        && !(sheet_flange(&new.kind) && sheet_flange(&old.kind))
    {
        return Err(bad(cmd, format!("{} is not a {} feature", old.name, cid)));
    }
    keeps_source(&old.kind, &new.kind, cmd)?;
    // The trial still holds the old feature, so a plane offset from its own name was made there,
    // and once swapped in it would be built on itself (#3567).
    if new.kind.names_feature(old.id, &old.name) {
        return Err(bad(cmd, format!("{} can't be built on itself: pick another plane or face", old.name)));
    }
    refuse_construction_loop(&s.doc, &old, &new.kind, cmd)?;
    if let (FeatureKind::SheetFlange { corners, .. }, Some(mut saved)) = (&mut new.kind, flange_corners) {
        if s.doc.units.trim() != "mm" {
            for corner in &mut saved {
                if corner.kind == solidcraft_doc::CornerJoinKind::PartialOverlap
                    && let Some(overlap) = &mut corner.overlap
                {
                    *overlap = s.doc.with_design_unit(overlap, solidcraft_doc::expr::Kind::Length).into();
                }
                if let Some(gap) = &mut corner.gap {
                    *gap = s.doc.with_design_unit(gap, solidcraft_doc::expr::Kind::Length).into();
                }
            }
        }
        *corners = saved;
    }
    let mut param_names = matching_input_names(s, &old, &new);
    for (i, name) in param_names.iter_mut().enumerate() {
        if name.is_empty() {
            *name = new.param_names.get(i).cloned().unwrap_or_default();
        }
    }
    trial.doc_mut().features.retain(|f| f.id != made);
    // Made right after the edited feature, the trial joined the timeline folder holding both:
    // it leaves it too, or its id stays there, and is given out again below (#9373).
    for group in &mut trial.doc_mut().timeline_groups {
        group.features.retain(|f| *f != made);
    }
    let added = trial.doc.features.len().saturating_sub(s.doc.features.len());
    trial.doc_mut().marker = s.doc.marker.map(|marker| if marker > idx { marker.saturating_add(added) } else { marker });
    if made == s.doc.next_id && trial.doc.next_id == made.saturating_add(1) {
        trial.doc_mut().next_id = s.doc.next_id;
    }
    // A cap's stored names go by end: each end kept keeps its own (the same member line and the
    // same face), a new end has none yet, and a removed end's name is kept back as a renamed
    // body's is (#4957), so no other cap is given it and what was set on it stays behind.
    let cap_names = match (&old.kind, &new.kind) {
        (FeatureKind::FrameEndCap { ends: before, .. }, FeatureKind::FrameEndCap { ends: after, .. }) => {
            let key = |e: &solidcraft_doc::end_cap::End| (e.member.clone(), super::sketch::face::anchor(&e.plane).map(|a| a.target.key()));
            let names = after
                .iter()
                .map(|e| before.iter().position(|b| key(b) == key(e)).and_then(|i| old.body_names.get(i)).cloned().unwrap_or_default())
                .collect::<Vec<_>>();
            let removed = before
                .iter()
                .zip(&old.body_names)
                .filter(|(b, n)| !n.is_empty() && !after.iter().any(|e| key(e) == key(b)))
                .map(|(_, n)| n.clone())
                .collect::<Vec<_>>();
            Some((names, removed))
        }
        // A joint plate's names go by joint and member the same way (`joint_plate::names_for_joints`).
        (FeatureKind::FrameJointPlate { joints: before, .. }, FeatureKind::FrameJointPlate { joints: after, .. }) => {
            Some(solidcraft_doc::joint_plate::names_for_joints(before, after, &old.body_names))
        }
        _ => keep_end_plate_ends(&old, &mut new, &params, &r, &trial.doc.reserved_body_names).map_err(|e| bad(cmd, e))?,
    };
    if let Some((_, removed)) = &cap_names {
        trial.doc_mut().reserved_body_names.extend(removed.iter().cloned());
    }
    let left_frame = new.profile_frame;
    let new_cuts = solidcraft_doc::keeps_removed_material(&new.kind);
    let copy_sources = super::features::copy_sources_of(s, Some(id), &new.kind);
    let previous_copy_sources: std::collections::HashMap<String, String> = if copy_sources.is_some() {
        super::features::copy_sources_of(s, Some(id), &old.kind)
            .and_then(|old_sources| super::features::copy_pairs_for(s, id, &old_sources))
            .map(|pairs| pairs.into_iter().collect())
            .unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };
    let names_given = params.get("body_name").is_some() || params.get("body_names").is_some();
    // A ruled joint plate keeps what its command can't be told (design 6.6): edited with the same
    // set, company set and bolt, it keeps the snapshot it stores, so a later edition of a built-in
    // set doesn't change it, and under Warn only a bolt's hole set through `timeline.edit` (Enforce
    // takes the bolt's own). A rivet's or plug weld's hole, which has no bolt, is the command's.
    if let (
        FeatureKind::FrameJointPlate { rules: Some(was), hole_diameter: was_hole, .. },
        FeatureKind::FrameJointPlate { rules: Some(now), hole_diameter, .. },
    ) = (&old.kind, &mut new.kind)
        && (was.snapshot.set, &was.snapshot.company, &was.bolt) == (now.snapshot.set, &now.snapshot.company, &now.bolt)
    {
        now.snapshot = was.snapshot.clone();
        if !was.bolt.is_empty() && now.mode == solidcraft_doc::joint_rules::Mode::Warn {
            hole_diameter.clone_from(was_hole);
        }
    }
    let by_profile = if !names_given {
        names_by_profile(s, &model_before, &old, &new, built)
    } else if made_bodies_of(s, id).is_empty() {
        // Not built here, its bodies couldn't be renamed first: what goes by their names stays with those.
        match names_by_profile(s, &model_before, &old, &new, built) {
            NamesByProfile::Move { .. } => NamesByProfile::Unknown(old.body_names.clone()),
            other => other,
        }
    } else {
        NamesByProfile::Stay
    };
    if let NamesByProfile::Move { gone, .. } = &by_profile {
        // Kept back as a renamed body's is (#4957): no later body starts with what was set on it.
        trial.doc_mut().reserved_body_names.extend(gone.iter().cloned());
    }
    // An edit that leaves `keep_removed` out keeps the feature's own, while it still cuts.
    let keep_removed = if params.get("keep_removed").is_some_and(|v| !v.is_null()) { new.keep_removed } else { old.keep_removed && new_cuts };
    if let Some(slot) = trial.doc_mut().feature_mut(id) {
        slot.suppressed = old.suppressed;
        if names_given {
            if keep_removed {
                // A cut that keeps what it removes names the kept bodies (#29393), in their own
                // list: the pieces it splits a body into keep their names. An edit that leaves
                // `keep_removed` out made its trial without it, whose `body_names` also hold the
                // names it gave the pieces: only the names the edit asked for are the kept ones.
                (slot.kept_names, slot.requested_kept_names) = if new.keep_removed {
                    (new.kept_names.clone(), new.requested_kept_names.clone())
                } else {
                    (new.requested_body_names.clone(), new.requested_body_names.clone())
                };
            } else {
                slot.body_names = new.body_names.clone();
                slot.requested_body_names = new.requested_body_names.clone();
                super::kept_body::pin_hidden_names(&s.doc, &old, slot);
            }
        }
        if let Some((names, _)) = cap_names {
            slot.body_names = names;
        }
        if let NamesByProfile::Move { names, requests, .. } = &by_profile {
            slot.body_names.clone_from(names);
            slot.requested_body_names.clone_from(requests);
        }
        if !old.kind.same_frame_inputs(&new.kind) {
            slot.profile_frame =
                solidcraft_doc::fill_frame_after_edit(&s.placed_document(), &s.model.state_before(id), &old, &new.kind).unwrap_or(new.profile_frame);
        }
        // A frame member names its members by their lines and pairs from now on (pinned above).
        if matches!(new.kind, FeatureKind::FrameMember { .. }) {
            slot.body_names.clear();
        }
        let mut kind = new.kind;
        // A Parting Draft names its two sides by the plane's normal when it was made: an edit
        // that keeps the plane keeps that normal, so a plane reversed upstream since doesn't swap
        // the sides when only the angle or method changes.
        if let (FeatureKind::PartingDraft { plane: was, normal: kept, .. }, FeatureKind::PartingDraft { plane, normal, .. }) = (&old.kind, &mut kind)
            && was == &*plane
        {
            *normal = *kept;
        }
        // A cut by sketch curves keeps how it cuts a spline through an edit: one saved with an
        // edge per span keeps them, and so what is built on them.
        if let (FeatureKind::SplitFace { sketch: Some(_), whole_curves: was, .. }, FeatureKind::SplitFace { whole_curves, .. }) =
            (&old.kind, &mut kind)
        {
            *whole_curves = *was;
        }
        if let (FeatureKind::SurfaceTrim { curves: Some(was), .. }, FeatureKind::SurfaceTrim { curves: Some(now), .. }) = (&old.kind, &mut kind) {
            now.whole_curves = was.whole_curves;
        }
        // A split by a sketch saved before a closed 3D curve cut only where it lies keeps its
        // whole sweep, and so the pieces built on, until an edit gives it a direction.
        if let (FeatureKind::SplitFace { swept_through: true, .. }, FeatureKind::SplitFace { sketch: Some(_), direction: None, swept_through, .. }) =
            (&old.kind, &mut kind)
        {
            *swept_through = true;
        }
        slot.require_sheet_faces = old.require_sheet_faces || (matches!(kind, FeatureKind::SheetRecognize { .. }) && kind != old.kind);
        // Its bodies are the user's choice from now on: one that is gone is an error.
        if slot.kind != kind {
            slot.added_by_open = None;
        }
        slot.kind = kind;
        super::split_picks::after_edit(s, &old, slot);
        edit_pattern_names(s, &old, slot, names_given);
        if let FeatureKind::Mirror { bodies: old_bodies, combine: false, .. } = &old.kind
            && !names_given
            && slot.body_names.len() == old_bodies.len()
        {
            slot.keep_pattern_names_with_sources(old_bodies);
        }
        if names_given || old.kind != slot.kind {
            slot.pieces_by_face.clear();
        }
        if matches!(by_profile, NamesByProfile::Move { .. }) {
            // The names are those of the bodies there are, one after another.
            slot.names_by_pick = false;
        } else if old.names_by_pick {
            let given = params.get("body_name").is_some() || params.get("body_names").is_some();
            let (made, left_out) = names_and_empty_slots(s, id);
            slot.close_empty_pick_slots(named.unwrap_or(&old), &made, &left_out, given);
        }
        slot.edge_refs = new.edge_refs;
        slot.edge_names = new.edge_names;
        slot.face_names = new.face_names;
        slot.sheet_walls = new.sheet_walls;
        slot.plain_face_names = new.plain_face_names;
        slot.piece_face_names = new.piece_face_names;
        slot.sheet_by_order = new.sheet_by_order;
        // Every edit made this way sends the picks: the same ones keep a saved feature on its body.
        slot.exact_box_pick = old.exact_box_pick && old.kind.finds_body_as(&slot.kind);
        if slot.exact_box_pick {
            let before = s.model.state_before(id);
            let (refs, names) = solidcraft_doc::surface_edge_picks(&s.doc, &before, slot.component, &slot.kind, true, Some(&old));
            if !names.is_empty() {
                (slot.edge_refs, slot.edge_names) = (refs, names);
            }
        }
        slot.settle_extension_names(Some(&old), s.model.lacks_rim_anchors());
        slot.param_names = param_names;
        if params.get("participants").is_some() || params.get("target_features").is_some() || targets_are_participants || all_touched {
            slot.participants = new.participants;
            slot.participant_features = new.participant_features;
        }
        slot.keep_removed = keep_removed;
        // An edit that leaves the material out keeps the step's own, not set as well as set.
        if params.get("material").is_some() || params.get("entry").is_some_and(|v| !v.is_null()) {
            slot.material = new.material;
        }
        // A join that names how it treats pieces that share no face takes it; one that doesn't keeps its own.
        if params.get("touching").is_some_and(|v| !v.is_null()) {
            slot.touching = new.touching;
        }
    }
    if matches!(old.kind, FeatureKind::BoundaryFill { .. })
        && let Some(cells) = super::features_more::picked_fill_cells(s, &trial.doc, &model_before, id, Some(&old))
    {
        super::features_more::keep_fill_cells(trial.doc_mut().feature_mut(id), cells);
    }
    super::piece_names::touching_chosen(trial.doc_mut(), &old);
    if let (FeatureKind::CapturePosition { joints: old_joints, .. }, Some(FeatureKind::CapturePosition { joints: new_joints, .. })) =
        (&old.kind, trial.doc.feature(id).map(|f| &f.kind))
    {
        let keep: std::collections::BTreeSet<u64> = new_joints.iter().map(|cj| cj.joint).collect();
        let removed_joints: std::collections::BTreeSet<u64> = old_joints.iter().map(|cj| cj.joint).filter(|j| !keep.contains(j)).collect();
        for jid in cleanup_capture_position_bases(trial.doc_mut(), &removed_joints) {
            trial.pending_joint_bases.remove(&jid);
        }
    }
    // A face given as the profile made its sketch after the slot, and faces given to Thicken their
    // sheet (#15322): the feature reads it, so it goes before (#29619).
    let made_for_it: Vec<u64> = trial
        .doc
        .feature(id)
        .map(|f| f.kind.input_sketches())
        .unwrap_or_default()
        .into_iter()
        .filter(|sketch| s.doc.feature(*sketch).is_none())
        .chain(super::thicken_faces::sheets_made(&trial.doc, id, |made| s.doc.feature(made).is_none()))
        .collect();
    if !made_for_it.is_empty()
        && let Some(at) = trial.doc.feature_index(id)
    {
        super::component_link::move_features_to(trial.doc_mut(), &made_for_it, at);
    }
    // New optional inputs need model parameter names, while existing dimensions keep theirs.
    trial.doc_mut().name_feature_inputs(id);
    super::extrude_component::apply(&mut trial, id, &ownership, left_frame, cmd)?;
    // What the blend's own build alone computed, reported with the rest (#5694).
    let mut built_alone = 0;
    let mut blend_warning = None;
    if blend {
        // The blend first, alone, with the marker just past it, as its constructor's build was:
        // the edit's check, also where the history marker is before the feature (a window's edit
        // rolls back to it), and a refused edit returns before the features after it are built
        // for nothing. Its result is kept (the shared cache), so the evaluation that shows the
        // edit takes it instead of building the round again.
        let marker = trial.doc.marker;
        if let Some(place) = trial.doc.feature_index(id).map(|index| index.saturating_add(1)) {
            trial.doc_mut().marker = Some(place);
            trial.refresh();
            built_alone = trial.model.last_recomputed;
            trial.doc_mut().marker = marker;
            if let Some(res) = trial.model.result(id) {
                if let Some(e) = res.error.clone()
                    && !s.keep_failed_features
                {
                    return Err(EngineError::of_feature(res, e));
                }
                blend_warning = res.warning.clone();
            }
        }
    }
    let mut kept_by_material = NamesByProfile::Stay;
    let repicked = trial.doc.feature(id).is_some_and(|f| f.kind.profile_sels() != old.kind.profile_sels());
    if keep_removed && old.keep_removed && repicked {
        // The cut first, alone, as a blend above: only its pieces tell which name each of them keeps.
        let marker = trial.doc.marker;
        build_past(&mut trial, id);
        let alone = trial.model.last_recomputed;
        let now = kept_pieces(&trial, id);
        kept_by_material = kept_names_by_material(s, &trial, &model_before, &old, now, names_given);
        let shown = !old.suppressed && marker.is_none_or(|marker| trial.doc.marker.is_some_and(|past| marker >= past));
        let left = if let NamesByProfile::Move { names, .. } = &kept_by_material { names_left_beside(&trial, id, names) } else { Vec::new() };
        let doc = trial.doc_mut();
        doc.marker = marker;
        if let Some(slot) = doc.feature_mut(id) {
            slot.suppressed = old.suppressed;
            if let NamesByProfile::Move { names, requests, .. } = &kept_by_material {
                slot.kept_names.clone_from(names);
                slot.requested_kept_names.clone_from(requests);
                // Names past these are of pieces an earlier edit took away.
                let past = slot.body_names.split_off(left.len().min(slot.body_names.len()));
                slot.body_names = left.into_iter().chain(past).collect();
            }
        }
        if let NamesByProfile::Move { gone, .. } = &kept_by_material {
            // As for the bodies of profiles above.
            doc.reserved_body_names.extend(gone.iter().cloned());
        } else if shown {
            // Its names stay, so the evaluation below takes this result instead of building it.
            built_alone += alone;
        }
    }
    trial.refresh();
    // A session that keeps failed features (#34504) keeps the edit that makes this one fail.
    if let Some(res) = trial.model.result(id)
        && let Some(e) = res.error.clone()
        && !s.keep_failed_features
    {
        // A blend's only build is this one: its failure is the constructor's, with its code.
        // Preserve `unretried` for any feature so a live preview can retry certified (#29568), and
        // `size_unsearched` so that it can search at rest.
        return Err(if blend || res.unretried || res.size_unsearched { EngineError::of_feature(res, e) } else { EngineError::Other(e) });
    }
    // The pieces of a joined Pattern keep their names, for the checks below. The names given with the
    // edit are kept as they are.
    s.note_pattern_pieces();
    if !names_given {
        trial.take_noted_patterns(s);
        if trial.follow_pattern_names(id) {
            built_alone += trial.model.last_recomputed;
            trial.refresh();
        }
    }
    s.forget_noted_pattern(id);
    // What this edit rebuilt: the trial computed the edited feature and the features after it. The
    // session's evaluation below only takes those results from what the trial kept, so its own
    // counters read as "nothing was rebuilt" (#5694).
    let rebuilt = built_alone + trial.model.last_recomputed;
    let reused = trial.model.last_restored;
    let original_ids: std::collections::BTreeSet<u64> = s.doc.features.iter().map(|feature| feature.id).collect();
    let added_ids: std::collections::BTreeSet<u64> =
        trial.doc.features.iter().filter(|feature| !original_ids.contains(&feature.id)).map(|feature| feature.id).collect();
    let adds_transfer =
        trial.doc.features.iter().any(|feature| added_ids.contains(&feature.id) && matches!(feature.kind, FeatureKind::BodyTransfer { .. }));
    let baseline = if adds_transfer && s.doc.marker.is_some() {
        let mut baseline = s.scratch();
        baseline.doc_mut().marker = None;
        baseline.refresh();
        Some(baseline)
    } else {
        None
    };
    let proof = if (adds_transfer && trial.doc.marker.is_some()) || added_ids.iter().any(|id| trial.model.result(*id).is_none()) {
        let mut proof = trial.scratch();
        proof.doc_mut().marker = None;
        proof.refresh();
        Some(proof)
    } else {
        None
    };
    let validated = proof.as_ref().map(|proof| &proof.model).unwrap_or(&trial.model);
    let original_model = baseline.as_ref().map(|baseline| &baseline.model).unwrap_or(&s.model);
    for feature in &trial.doc.features {
        let auxiliary = added_ids.contains(&feature.id);
        let protected_bodies = match &feature.kind {
            FeatureKind::BodyTransfer { bodies, .. } if original_model.result(feature.id).is_some_and(|r| !r.skipped && r.error.is_none()) => {
                Some(bodies)
            }
            _ => None,
        };
        if (auxiliary || protected_bodies.is_some())
            && let Some(result) = validated.result(feature.id)
            && let Some(error) = &result.error
        {
            // A failed transfer leaves the bodies as they were just before it ran.
            if let Some(body) = protected_bodies.and_then(|bodies| bodies.iter().find(|name| result.state.body(name).is_none())) {
                let message = solidcraft_ui_text::format_with_shared_english(
                    "timeline.redefine_missing_transfer_body",
                    &[("feature", &old.name), ("body", body), ("transfer", &feature.name)],
                );
                return Err(bad(cmd, message));
            }
            return Err(bad(cmd, format!("{}: {error}", feature.name)));
        }
    }
    // A copy constructor (`solid.pattern.*`, `solid.mirror`, `solid.move` copy) runs on the rolled-back
    // trial with no knowledge of previous copy sources; restore pre-edit per-body maps before swapping
    // so `copy_keeps_appearance_for` below preserves overrides on unchanged copies and propagates
    // re-seeded appearance changes through the full timeline.
    if copy_sources.is_some() {
        let doc = trial.doc_mut();
        doc.materials = s.doc.materials.clone();
        doc.appearances.bodies = s.doc.appearances.bodies.clone();
        doc.identification.bodies = s.doc.identification.bodies.clone();
        doc.body_visual_styles = s.doc.body_visual_styles.clone();
        doc.edgeless_bodies = s.doc.edgeless_bodies.clone();
        doc.triangle_edge_bodies = s.doc.triangle_edge_bodies.clone();
        doc.collision_shapes = s.doc.collision_shapes.clone();
        doc.plastic.assigned = s.doc.plastic.assigned.clone();
        doc.massless_bodies = s.doc.massless_bodies.clone();
        doc.body_masses = s.doc.body_masses.clone();
    } else {
        // Any other constructor sees the pieces it splits off as new there, and gives them their
        // body's settings: the bodies the design had keep their own (#41593). A feature that is not
        // built now, as after the history marker of a window's edit, has the names stored in it.
        let built = s.model.result(id).filter(|r| !r.skipped && r.error.is_none());
        let stored = old.body_names.iter().chain(&old.split_names).filter(|_| built.is_none());
        let state = s.model.state();
        let had = state.bodies.iter().chain(built.iter().flat_map(|r| &r.state.bodies)).map(|b| &b.name).chain(stored);
        let doc = trial.doc_mut();
        for name in had {
            for (set, was) in [
                (&mut doc.massless_bodies, &s.doc.massless_bodies),
                (&mut doc.edgeless_bodies, &s.doc.edgeless_bodies),
                (&mut doc.triangle_edge_bodies, &s.doc.triangle_edge_bodies),
            ] {
                if was.contains(name) {
                    set.insert(name.clone());
                } else {
                    set.remove(name);
                }
            }
            match s.doc.collision_shapes.get(name) {
                Some(shape) => doc.collision_shapes.insert(name.clone(), *shape),
                None => doc.collision_shapes.remove(name),
            };
        }
    }
    s.pending_moves = trial.pending_moves;
    // The trial's joint solve moves a shown view's placements with the parts (`joints.rs`).
    s.exploded = trial.exploded;
    s.pending_move_records = trial.pending_move_records;
    s.pending_joint_bases = trial.pending_joint_bases;
    s.last_capture_state = trial.last_capture_state;
    // The sheets made for faces given to Thicken lie on them: hidden, as a new Thicken hides them.
    // Taken from the feature, which names them also where the history marker is before it.
    let on_faces: Vec<String> = match trial.doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Thicken { bodies, .. }) => {
            bodies.iter().filter(|b| model_before.body(b.as_ref()).is_none()).map(|b| b.as_ref().to_string()).collect()
        }
        _ => Vec::new(),
    };
    s.doc = trial.doc;
    if !on_faces.is_empty() {
        s.visibility.hidden_bodies.extend(on_faces);
        s.refresh_display();
    }
    let table = drop_columns_of_lost_inputs(s, &old);
    if !shown_by_join.is_empty() {
        s.visibility.hidden_bodies.retain(|n| !shown_by_join.contains(n));
        s.refresh_display();
    }
    // The component left behind may have been the active one, and gone with the edit.
    if let super::extrude_component::Change::Leave { from, to } = &ownership
        && s.active_component == *from
        && !s.doc.components.iter().any(|c| c.id == *from)
    {
        s.active_component = *to;
        s.active_occurrence_path = None;
    }
    s.model.keep(Some(shared));
    s.refresh();
    s.model.keep(kept);
    let failure = s.model.result(id).and_then(|r| r.error.clone());
    if let Some(e) = failure.clone().filter(|_| !s.keep_failed_features) {
        return Err(EngineError::Other(e));
    }
    // A feature behind the history marker is not built, so the edit changes nothing in the model
    // yet: the reply says so, or the edit would look as if it had silently failed (#8100). Its
    // warning is the one the constructor met building it in the trial, at its place.
    let rolled_back = s.doc.marker.is_some_and(|marker| s.doc.feature_index(id).is_some_and(|index| index >= marker));
    super::features::unbuilt_copies_take_plastic_rules(s, &old);
    if !rolled_back && let Some(sources) = copy_sources {
        let _ = super::features::copy_keeps_appearance_for(s, id, &sources, Some(&previous_copy_sources), &old.body_names, cmd);
    }
    // A legacy Scale keeps its thread records, but the trial built it with the marker off and
    // its warning says they were dropped; the warning comes from a build with the marker back on.
    let legacy_scale = rolled_back && matches!(s.doc.feature(id).map(|f| &f.kind), Some(FeatureKind::Scale { keeps_thread_records: true, .. }));
    let warning = if legacy_scale {
        let mut built = s.scratch();
        built.doc_mut().marker = None;
        built.refresh();
        built.model.result(id).and_then(|r| r.warning.clone())
    } else if rolled_back && blend {
        // (its constructor built nothing: the warning its own build met at its place)
        blend_warning
    } else if rolled_back {
        r.get("warning").and_then(Value::as_str).map(str::to_string)
    } else {
        s.model.result(id).and_then(|r| r.warning.clone())
    };
    // And what became of a value that reads two ways in a moved component.
    let vectors = kept_vectors.as_ref().and_then(|k| k.get("warning")).and_then(Value::as_str).map(str::to_string);
    let warning = [warning, vectors].into_iter().flatten().reduce(|a, b| format!("{a}. {b}"));
    // Report the trial's rebuild, plus anything the session still had to compute itself (a kept
    // result its budget dropped); `s.model`'s own counters would only report the reuse (#5694).
    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let unbuilt = rolled_back.then(|| format!("{name} is after the history marker, so it is not built: move the marker past it to build it"));
    let resized = resized.then(|| saved_radii_dropped_note(&name));
    let moved = moved_onto_its_rails(s, id, on_its_rails);
    let untold = [&by_profile, &kept_by_material].into_iter().find_map(|names| match names {
        NamesByProfile::Unknown(left) => Some(stays_with_the_names(left)),
        _ => None,
    });
    let note = [unbuilt, resized, moved, table, untold].into_iter().flatten().reduce(|a, b| format!("{a}. {b}"));
    let out = TimelineRedefined {
        feature: id,
        recomputed: rebuilt + s.model.last_recomputed,
        restored: reused,
        rolled_back,
        failing: super::newly_failing_features(s, &worked),
        warning,
        note,
        notice: if rolled_back { None } else { super::features::kept_separate_notice(s, id) },
        // The ends an Endplate Connector's constructor left out, and why.
        left_out: r.get("left_out").and_then(|l| serde_json::from_value(l.clone()).ok()).unwrap_or_default(),
        failing_joints: Vec::new(),
        param_warnings: Vec::new(),
        error: failure,
        material: s.doc.feature(id).and_then(super::step_material::text),
        entry: params.get("entry").and_then(Value::as_str).filter(|_| s.doc.feature(id).is_some_and(|f| f.material.is_some())).map(str::to_string),
    };
    let mut result = reply(cmd, out)?;
    // Behind the marker the constructor's warning is already in the reply.
    if !rolled_back && spec.id == "solid.extrude" {
        super::features::append_extrude_advice(s, &params, &mut result);
    }
    if !rolled_back && spec.id == "solid.thread" {
        super::features::append_thread_advice(s, &mut result);
    }
    if !rolled_back && spec.id == "solid.pattern.circular" {
        super::features::append_circular_pattern_advice(s, &params, &mut result);
    }
    Ok(result)
}

/// The hidden bodies the edited Join shows, as a new one does: the ones its constructor just
/// showed in `trial` because they took in a shown body (#28150). Each only when it holds a body
/// that was shown and that the feature at `idx` did not take in before the edit: a joined body
/// hidden since then stays hidden, even where the edit takes in another hidden body.
fn newly_shown_by_join(s: &Session, trial: &Session, before: &solidcraft_doc::ModelState, idx: usize) -> Vec<String> {
    let shown: Vec<String> = s.visibility.hidden_bodies.iter().filter(|n| !trial.visibility.hidden_bodies.contains(n)).cloned().collect();
    if shown.is_empty() {
        return shown;
    }
    // The feature as it was, at its place: the history may be rolled back to before it.
    let mut old = s.scratch();
    old.doc_mut().marker = Some(idx.saturating_add(1));
    old.refresh();
    let (was, now) = (old.model.state(), trial.model.state());
    let newly_taken: Vec<_> =
        before.bodies.iter().filter(|b| s.body_visible(&b.name) && now.body(&b.name).is_none() && was.body(&b.name).is_some()).collect();
    if newly_taken.is_empty() {
        return Vec::new();
    }
    let holds = |h: &String| now.body(h).is_some_and(|hb| newly_taken.iter().any(|b| hb.body.meets(&b.body).unwrap_or(true)));
    shown.into_iter().filter(holds).collect()
}

/// An Endplate Connector keeps its type through a redefine: its variant, its mark unless one is
/// given, each kept end (the same member line and face) its number unless one is given, and its
/// stored names in that end's slots (2·i for its plate, 2·i + 1 for its face plate). A new end is
/// numbered past every number the type has. The stored names and the removed ends' names, as a
/// cap's (`None` for another feature), or why the numbers clash.
fn keep_end_plate_ends(
    old: &Feature,
    new: &mut Feature,
    params: &Value,
    made: &Value,
    reserved: &std::collections::BTreeSet<String>,
) -> std::result::Result<Option<(Vec<String>, Vec<String>)>, String> {
    let (FeatureKind::FrameEndPlate { mark: was, ends: before, .. }, FeatureKind::FrameEndPlate { mark, ends: after, .. }) =
        (&old.kind, &mut new.kind)
    else {
        return Ok(None);
    };
    if params.get("mark").is_none() {
        mark.clone_from(was);
    }
    // The picks the constructor kept, in order: whether each was given a number.
    let left_out: Vec<u64> =
        made.get("left_out").and_then(Value::as_array).into_iter().flatten().filter_map(|l| l.get("index").and_then(Value::as_u64)).collect();
    let picks = params.get("faces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let given: Vec<bool> = picks
        .iter()
        .enumerate()
        .filter(|(i, _)| !left_out.contains(&(*i as u64)))
        .map(|(_, p)| p.get("number").is_some_and(|n| !n.is_null()))
        .collect();
    let given = |k: usize| given.get(k).copied().unwrap_or(false);
    let key = |e: &solidcraft_doc::end_plate::End| (e.member.clone(), super::sketch::face::anchor(&e.plane).map(|a| a.target.key()));
    let matched: Vec<Option<usize>> = after.iter().map(|e| before.iter().position(|b| key(b) == key(e))).collect();
    // Past the numbers of removed ends too, whose names are kept back.
    let prefix = format!("{mark}.");
    let removed_numbers =
        reserved.iter().filter_map(|n| n.strip_prefix(&prefix)).filter_map(|n| n.strip_suffix(" FP").unwrap_or(n).parse::<u32>().ok());
    let mut top = before
        .iter()
        .map(|e| e.number)
        .chain(after.iter().enumerate().filter(|(k, _)| given(*k)).map(|(_, e)| e.number))
        .chain(removed_numbers)
        .max()
        .unwrap_or(0);
    for (k, (e, m)) in after.iter_mut().zip(&matched).enumerate() {
        if given(k) {
            continue;
        }
        match m.and_then(|j| before.get(j)) {
            Some(b) => e.number = b.number,
            None => {
                top = top.saturating_add(1);
                e.number = top;
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    if let Some(e) = after.iter().find(|e| !seen.insert(e.number)) {
        return Err(format!("two ends are numbered {}", e.number));
    }
    let slot = |k: usize| old.body_names.get(k).cloned().unwrap_or_default();
    let mut names = Vec::with_capacity(2 * after.len());
    for (e, m) in after.iter().zip(&matched) {
        for side in 0..2 {
            let name = match m.and_then(|j| before.get(j).map(|b| (j, b))) {
                // A name the mark and number made is made again from the new ones.
                Some((j, b)) => {
                    let name = slot(2 * j + side);
                    let made = name == format!("{was}.{}", b.number) || name == format!("{was}.{} FP", b.number);
                    if made && (*mark != *was || e.number != b.number) { String::new() } else { name }
                }
                None => String::new(),
            };
            names.push(name);
        }
    }
    while names.last().is_some_and(String::is_empty) {
        names.pop();
    }
    let removed =
        (0..before.len()).filter(|j| !matched.contains(&Some(*j))).flat_map(|j| [slot(2 * j), slot(2 * j + 1)]).filter(|n| !n.is_empty()).collect();
    Ok(Some((names, removed)))
}

fn dependents(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.dependents";
    let keys = name_or_id_values(cmd, p, "features")?;
    if keys.is_empty() && p.get("feature").is_none() {
        // The refusal a missing `feature` has always had.
        feature_id(s, None, cmd)?;
    }
    let ids = keys.iter().chain(p.get("feature")).map(|v| feature_id(s, Some(v), cmd)).collect::<Result<Vec<_>>>()?;
    let mut next = (*s.doc).clone();
    let mut gone = Vec::new();
    for id in &ids {
        // One may have gone with another already.
        if next.feature(*id).is_some() {
            gone.extend(next.delete_feature(*id)?);
        }
    }
    // On a copy of the session's model, which shares its evaluation cache (#2678): the features
    // before this one are reused rather than recomputed, and the delete that usually follows
    // finds the ones after it already computed.
    let mut after = s.model.clone();
    after.evaluate(&next);
    let names =
        |all: &[u64]| -> Vec<String> { all.iter().filter(|x| !ids.contains(x)).filter_map(|x| s.doc.feature(*x).map(|f| f.name.clone())).collect() };
    let (broken, unchecked) = newly_broken_as_asked(p, &s.doc, &s.model, &next, &after);
    let broken: Vec<String> = broken.into_iter().map(|(n, _)| n).collect();
    let lost_canvases = s.doc.canvases_losing_sketch(&next);
    reply(cmd, TimelineDependentsResult { deleted_with_it: names(&gone), would_fail: broken, unchecked, lost_canvases, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
