//! Contact Sets, Motion Study and Exploded views.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
#[cfg(any(test, feature = "test-support"))]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::joints::{self, JointKind};
use solidcraft_doc::motion::{ContactSet, ExplodedView, MotionStudy, StudyKey};
use solidcraft_doc::{Mat, ModelState};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::api::body_values::Penetration;
use solidcraft_kernel::{Body, KernelError};

use super::CommandSpec;
use super::joints::{
    apply_solution, apply_solution_in_place, cam_rounds, cam_seats, cams_left_behind, cannot_move, drive_solution, drive_solution_on,
    effective_values, joint_id, link_sets, occurrence_id, set_recoupled, value,
};
use crate::params::{bad, bool_, move3, str_, unique_reference, vec3};
use crate::schema::motion::{
    ContactCheck, ContactCollision, ContactCreateParams, ContactEditParams, ContactEnableParams, ContactNoParams, ContactSetChange,
    ContactSetCreated, ContactSetEdited, ContactSetInfo, ContactSets, ContactSwitch, ContactUnchecked, ExplodeCreateParams, ExplodeCreated,
    ExplodeDeleteParams, ExplodeDeleted, ExplodeListParams, ExplodeMoveInfo, ExplodeShowParams, ExplodeShown, ExplodeViews, ExplodedViewInfo,
    FindLimitsParams, FindLimitsResult, MotionListParams, MotionStudies, MotionStudyDeleteParams, MotionStudyDeleted, MotionStudyInfo,
    MotionStudyKeyInfo, MotionStudyParams, MotionStudySaved, StudyConfigKeyInfo, StudyParamKeyInfo, parse_study_configs, parse_study_params,
    parse_study_segments,
};
use crate::schema::motion_animation::{AnimationExported, ExportAnimationParams};
use crate::schema::motion_play::{
    DriveReport, ExportParams, PartPose, PlayParams, Pose, StudyExport, StudyExported, StudyPlayed, StudySample, UnmovedJoint,
};
use crate::schema::motion_trace::{EditTraceParams, KeepTraceParams, MotionTraceEdited, MotionTraceKept, MotionTraced, TraceParams, TraceRun};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const FIND_LIMITS_CONTRACT: TypedContract<FindLimitsParams> = TypedContract::new();
const TRACE_CONTRACT: TypedContract<TraceParams> = TypedContract::new();
const KEEP_TRACE_CONTRACT: TypedContract<KeepTraceParams> = TypedContract::new();
const EDIT_TRACE_CONTRACT: TypedContract<EditTraceParams> = TypedContract::new();

#[path = "motion_analysis.rs"]
pub(in crate::cmd) mod analysis;
pub(crate) use analysis::part_place;
#[path = "motion_animation.rs"]
mod animation;
#[path = "motion_trace.rs"]
pub(crate) mod associative;
#[path = "contact_sweep.rs"]
pub(crate) mod contact_sweep;
#[path = "harness.rs"]
mod harness;
#[path = "ports.rs"]
mod ports;
#[path = "route_check.rs"]
mod route_check;
#[path = "routes.rs"]
mod routes;
pub(crate) use routes::{CableJunctions, route_id};
#[path = "motion_sweep.rs"]
mod sweep;

macro_rules! trace_doc {
    () => {
        "occurrence: id|name, or an occurrence path [ids] (an instance inside sub-assemblies); point: [x,y,z] world point on it, where it is placed now; study: id|name, or joint: id|name with from and \
         to (degrees for angles, mm for distances, or expressions) and index? (which value, default 0); samples? (2…500, default \
         the study's steps + 1, or 100) - the point's path as the study plays or the joint is driven, closed loops following"
    };
}

const CONTACT_ENABLE_CONTRACT: TypedContract<ContactEnableParams> = TypedContract::new();
const CONTACT_NONE_CONTRACT: TypedContract<ContactNoParams> = TypedContract::new();
const CONTACT_CREATE_CONTRACT: TypedContract<ContactCreateParams> = TypedContract::new();
const CONTACT_EDIT_CONTRACT: TypedContract<ContactEditParams> = TypedContract::new();
const STUDY_CONTRACT: TypedContract<MotionStudyParams> = TypedContract::new();
const STUDY_DELETE_CONTRACT: TypedContract<MotionStudyDeleteParams> = TypedContract::new();
const STUDY_LIST_CONTRACT: TypedContract<MotionListParams> = TypedContract::new();
const EXPLODE_CREATE_CONTRACT: TypedContract<ExplodeCreateParams> = TypedContract::new();
const EXPLODE_SHOW_CONTRACT: TypedContract<ExplodeShowParams> = TypedContract::new();
const EXPLODE_LIST_CONTRACT: TypedContract<ExplodeListParams> = TypedContract::new();
const EXPLODE_DELETE_CONTRACT: TypedContract<ExplodeDeleteParams> = TypedContract::new();
const PLAY_CONTRACT: TypedContract<PlayParams> = TypedContract::new();
const EXPORT_CONTRACT: TypedContract<ExportParams> = TypedContract::new();
const EXPORT_ANIMATION_CONTRACT: TypedContract<ExportAnimationParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("contact.enable_sets", "Enable Contact Sets", crate::checked!("contact.enable_sets", enable_sets))
        .at("SOLID", "ASSEMBLE")
        .icon("contact_sets")
        .contract(&CONTACT_ENABLE_CONTRACT)
        .output(output_schema_for::<ContactSwitch>)
        .params(
            "enabled?: bool (default true) — driving joints and motion studies stop where bodies in one contact set would pass through each other",
        ),
    CommandSpec::new("contact.enable_all", "Enable All Contact", crate::checked!("contact.enable_all", enable_all))
        .at("SOLID", "ASSEMBLE")
        .icon("contact_all")
        .contract(&CONTACT_NONE_CONTRACT)
        .output(output_schema_for::<ContactSwitch>)
        .params("every occurrence takes part in contact (one set of all)"),
    CommandSpec::new("contact.disable_all", "Disable Contact", crate::checked!("contact.disable_all", disable_all))
        .at("SOLID", "ASSEMBLE")
        .icon("contact_off")
        .contract(&CONTACT_NONE_CONTRACT)
        .output(output_schema_for::<ContactSwitch>)
        .params("contact off"),
    CommandSpec::new("contact.create", "New Contact Set", crate::checked!("contact.create", new_set))
        .at("SOLID", "ASSEMBLE")
        .icon("contact_new")
        .contract(&CONTACT_CREATE_CONTRACT)
        .output(output_schema_for::<ContactSetCreated>)
        .params("occurrences: [ids or names] (two or more); name?"),
    CommandSpec::new("contact.edit", "Edit Contact Set", crate::checked!("contact.edit", edit_set))
        .icon("edit")
        .contract(&CONTACT_EDIT_CONTRACT)
        .output(output_schema_for::<ContactSetEdited>)
        .params("set: id|name; occurrences?; name?; suppressed?: bool; delete?: bool"),
    CommandSpec::new("contact.list", "List Contact Sets", crate::checked!("contact.list", list_sets))
        .icon("list")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&CONTACT_NONE_CONTRACT)
        .output(output_schema_for::<ContactSets>)
        .params("→ sets, enabled, all"),
    CommandSpec::new("contact.check", "Check Contact", crate::checked!("contact.check", check))
        .icon("interference")
        .noundo()
        .contract(&CONTACT_NONE_CONTRACT)
        .output(output_schema_for::<ContactCheck>)
        .params(
            "→ collisions: [{a, b, depth_mm}], one for each pair of bodies whose boundary penetrates the other body beyond the contact tolerance, in two occurrences of one unsuppressed contact set (under Enable All Contact, in any two occurrences). Coincident boundaries have zero penetration. A pair the depth search gives no bound for (a body with an offset or other procedural face, or the command's depth work ran out) is decided by the volume the bodies share: any shared volume, coincident copies included, is a collision. Each set lists its own pairs. a and b name the occurrences. depth_mm is the measured depth or its lower bound if the pair could not be measured completely (0 for a pair decided by shared volume). unchecked?: [{occurrence, body, code, reason}], bodies checked only partly or skipped. The code is mesh (a mesh body), placement (invalid placement), overlap (incomplete overlap measurement) or not_in_component (a body in no component under Enable All Contact; occurrence is empty). reason explains the code in English. While contact is off, collisions is empty and unchecked is absent.",
        ),
    CommandSpec::new("motion.study", "Motion Study", crate::checked!("motion.study", study))
        .at("SOLID", "ASSEMBLE")
        .icon("play")
        .contract(&STUDY_CONTRACT)
        .output(output_schema_for::<MotionStudySaved>)
        .params(
            "name?; study? (edit an existing one); steps? (timeline length, default 100); keys?: [{joint, index?, points: [[step, value], …], easings?, curves?, expressions?}] \
         (values: degrees for angles, mm for distances, or expressions; optional `expressions` matches `points` in length with `null` for plain numbers so `motion.list` keys round-trip unchanged; expressions naming parameters are kept and re-evaluated when parameters or configurations change); \
         remove_joint_track?: {joint: numeric id, index: degree of freedom} (remove a saved degree of freedom track from an existing study, mutually exclusive with keys); \
         configs?: [{step, config}] (step-keyed configuration switches); params?: [{step, name, value}] (step-keyed parameter overrides) \
         → study, name, steps, keys, warnings?: [string] (one for each key that asks a joint value for more than its limits allow: motion.play holds the value at the limit)",
        ),
    CommandSpec::new("motion.play", "Play Motion Study", crate::checked!("motion.play", play))
        .icon("play")
        .contract(&PLAY_CONTRACT)
        .output(output_schema_for::<StudyPlayed>)
        .params(
            "study: id|name; step (0…steps) — sets the joints to the study's values there (contact sets stop them); quiet?: bool \
         (positions of only the occurrences that moved); preview?: bool (only show the step, as a joint drag shows its frames: no \
         undo step, no autosave, no positions; for playing a study live; a play without it applies its step and ends the preview) \
         → values: [{joint, values: [{name, value, unit}]}], positions, moved: whether \
         any occurrence moved, unmoved: [{joint, name, reason}] (keyed joints that can move nothing, such as a chain joined to \
         nothing grounded)",
        ),
    CommandSpec::new("motion.export", "Export Motion Study", crate::checked!("motion.export", export))
        .icon("export")
        .noundo()
        .contract(&EXPORT_CONTRACT)
        .output(output_schema_for::<StudyExported>)
        .params("study; samples? (default steps + 1); path? (.json or .csv) → occurrence positions per step, a part placed again with its sub-assembly named by its path, as `Sub:2/Part:1` (the design is not changed), warnings?: [string] (samples a contact or a closed loop holds short of the keys, and samples that ask for a value beyond a joint's limits: a CSV file does not say)"),
    CommandSpec::new("motion.export_animation", "Export Motion Animation", crate::checked!("motion.export_animation", animation::export))
        .icon("export")
        .noundo()
        .contract(&EXPORT_ANIMATION_CONTRACT)
        .output(output_schema_for::<AnimationExported>)
        .params(
            "study: id|name, or joint: id|name with from and to (degrees for angles, mm for distances, or expressions) and index?, or \
         view: id|name (an exploded view, coming apart from the assembled placement) with back? (default false; true: back together \
         too, exploded at the middle frame of an odd count); path: a .gif file, or a folder for PNG frames (frame-0001.png, \
         frame-0002.png, …); samples? (frames, 2…1000; default the study's steps + 1, 100 for a joint, 41 for a view or 81 with \
         back); width?, height? (16…4096 pixels, default 800 × 500); camera?: {target, yaw, pitch, roll?, distance, fov?, up?} \
         (ui.camera's reply; fields left out keep the default view: view.apply's camera, or the home view framing the model, for a \
         view both assembled and exploded); fps? (1…50, default 20); grid?, axes? (default true: the ground grid and the origin's \
         axes) - draws the study as it plays, the joint as it is driven or the view as it explodes, with the headless renderer → \
         path, format, frames, width, height, fps (GIF), bytes, renderer, unmoved?: [{joint, name, reason}] (driven joints that can move nothing, so the frames stand still), stopped_at, stopped_by_loop, stopped_by_contact (the \
         design is not changed, nor its placements)",
        ),
    CommandSpec::new("motion.trace", "Motion Trace", crate::checked!("motion.trace", trace))
        .at("SOLID", "ASSEMBLE")
        .icon("trace")
        .noundo()
        .contract(&TRACE_CONTRACT)
        .output(output_schema_for::<MotionTraced>)
        .params(concat!(
            trace_doc!(),
            " → points: [[x,y,z]…] world positions, samples (taken), stopped_at (the sample where the motion stopped short; the trace \
         ends there), stopped_by_loop, stopped_by_contact, unmoved?: [{joint, name, reason}] (when the point never moves: the \
         driven joints that can move nothing, as motion.play lists them) (the design is not changed)"
        )),
    CommandSpec::new("motion.trace.keep", "Keep Motion Trace", crate::checked!("motion.trace.keep", keep_trace))
        .icon("trace")
        .contract(&KEEP_TRACE_CONTRACT)
        .output(output_schema_for::<MotionTraceKept>)
        .params(concat!(
            trace_doc!(),
            "; name? (default Motion TraceN); auto_update?: bool (default true); point_ref?: joint origin snap - keeps the trace as a \
         root 3D sketch spline. Associative curves follow mechanism and driving-input edits; false keeps a fixed curve. \
         point_ref retains a geometry snap; otherwise point is retained in component coordinates → sketch, name, curves, points"
        )),
    CommandSpec::new("motion.trace.edit", "Edit Motion Trace", crate::checked!("motion.trace.edit", associative::edit))
        .icon("trace")
        .contract(&EDIT_TRACE_CONTRACT)
        .output(output_schema_for::<MotionTraceEdited>)
        .params(
            "sketch: id|name; joint? with from and to, or study?; index?; samples? (2…500); auto_update?: false to detach. \
         Edits a saved associative trace's driving conditions in one undo step",
        ),
    CommandSpec::new("motion.plot", "Plot Motion Study", crate::checked!("motion.plot", analysis::plot))
        .contract(&TypedContract::<crate::schema::motion_analysis::PlotParams>::new())
        .output(output_schema_for::<crate::schema::motion_analysis::MotionPlot>)
        .icon("graph")
        .noundo()
        .params(analysis::PLOT_DOC),
    CommandSpec::new("motion.interference", "Motion Interference", crate::checked!("motion.interference", analysis::interference))
        .contract(&TypedContract::<crate::schema::motion_analysis::InterferenceParams>::new())
        .output(output_schema_for::<crate::schema::motion_analysis::MotionInterference>)
        .icon("interference")
        .noundo()
        .params(analysis::INTERFERENCE_DOC),
    CommandSpec::new("joint.sweep", "Sweep Joint", crate::checked!("joint.sweep", sweep::sweep))
        .icon("interference")
        .contract(&TypedContract::<crate::schema::joint_sweep::SweepParams>::new())
        .output(output_schema_for::<crate::schema::joint_sweep::SweepResult>)
        .params(sweep::SWEEP_DOC),
    CommandSpec::new("joint.find_limits", "Find Joint Limits", crate::checked!("joint.find_limits", sweep::find_limits))
        .icon("interference")
        .noundo()
        .contract(&FIND_LIMITS_CONTRACT)
        .output(output_schema_for::<FindLimitsResult>)
        .params(sweep::FIND_LIMITS_DOC),
    CommandSpec::new("route.check", "Route Check", crate::checked!("route.check", route_check::check))
        .icon("trace")
        .noundo()
        .contract(&TypedContract::<crate::schema::route_check::RouteCheckParams>::new())
        .output(output_schema_for::<crate::schema::route_check::RouteChecked>)
        .params(route_check::DOC),
    CommandSpec::new("route.create", "New Cable Route", crate::checked!("route.create", routes::create))
        .icon("trace")
        .contract(&TypedContract::<crate::schema::routes::RouteCreateParams>::new())
        .output(output_schema_for::<crate::schema::routes::RouteCreated>)
        .params(routes::CREATE_DOC),
    CommandSpec::new("route.list", "List Cable Routes", crate::checked!("route.list", routes::list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<crate::schema::routes::RouteListParams>::new())
        .output(output_schema_for::<crate::schema::routes::RouteListed>)
        .params(routes::LIST_DOC),
    CommandSpec::new("route.edit", "Edit Cable Route", crate::checked!("route.edit", routes::edit))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::routes::RouteEditParams>::new())
        .output(output_schema_for::<crate::schema::routes::RouteEdited>)
        .params(routes::EDIT_DOC),
    CommandSpec::new("route.accept", "Accept Cable Installation", crate::checked!("route.accept", routes::accept))
        .icon("checkpoint")
        .contract(&TypedContract::<crate::schema::routes::RouteAcceptParams>::new())
        .output(output_schema_for::<crate::schema::routes::RouteAccepted>)
        .params(routes::ACCEPT_DOC),
    CommandSpec::new("route.delete", "Delete Cable Route", crate::checked!("route.delete", routes::delete))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::routes::RouteDeleteParams>::new())
        .output(output_schema_for::<crate::schema::routes::RouteDeleted>)
        .params(routes::DELETE_DOC),
    CommandSpec::new("route.body", "Cable Body", crate::checked!("route.body", routes::body))
        .icon("trace")
        .begins_edit()
        .contract(&TypedContract::<crate::schema::routes::RouteBodyParams>::new())
        .output(output_schema_for::<crate::schema::features::FeatureResult>)
        .params(routes::BODY_DOC),
    CommandSpec::new("port.create", "New Connector Port", crate::checked!("port.create", ports::create))
        .icon("point")
        .contract(&TypedContract::<crate::schema::ports::PortCreateParams>::new())
        .output(output_schema_for::<crate::schema::ports::PortSaved>)
        .params(ports::CREATE_DOC),
    CommandSpec::new("port.list", "List Connector Ports", crate::checked!("port.list", ports::list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<crate::schema::ports::PortListParams>::new())
        .output(output_schema_for::<crate::schema::ports::PortListed>)
        .params(ports::LIST_DOC),
    CommandSpec::new("port.edit", "Edit Connector Port", crate::checked!("port.edit", ports::edit))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::ports::PortEditParams>::new())
        .output(output_schema_for::<crate::schema::ports::PortSaved>)
        .params(ports::EDIT_DOC),
    CommandSpec::new("port.delete", "Delete Connector Port", crate::checked!("port.delete", ports::delete))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::ports::PortDeleteParams>::new())
        .output(output_schema_for::<crate::schema::ports::PortDeleted>)
        .params(ports::DELETE_DOC),
    CommandSpec::new("port.library", "List Library Connectors", crate::checked!("port.library", ports::library))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<crate::schema::ports::PortLibraryParams>::new())
        .output(output_schema_for::<crate::schema::ports::PortLibraryListed>)
        .params(ports::LIBRARY_DOC),
    CommandSpec::new("port.mate", "Mate Connector Ports", crate::checked!("port.mate", ports::mate))
        .icon("joint")
        .begins_edit()
        .contract(&TypedContract::<crate::schema::ports::PortMateParams>::new())
        .output(output_schema_for::<crate::schema::joints::JointAddedResult>)
        .params(ports::MATE_DOC),
    CommandSpec::new("route.clip.create", "New Routing Clip", crate::checked!("route.clip.create", ports::create_clip))
        .icon("trace")
        .begins_edit_when(ports::makes_body)
        .contract(&TypedContract::<crate::schema::ports::RouteClipCreateParams>::new())
        .output(output_schema_for::<crate::schema::ports::RouteClipCreated>)
        .params(ports::CLIP_CREATE_DOC),
    CommandSpec::new("route.clip.list", "List Routing Clips", crate::checked!("route.clip.list", ports::list_clips))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<crate::schema::ports::RouteClipListParams>::new())
        .output(output_schema_for::<crate::schema::ports::RouteClipListed>)
        .params(ports::CLIP_LIST_DOC),
    CommandSpec::new("route.clip.edit", "Edit Routing Clip", crate::checked!("route.clip.edit", ports::edit_clip))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::ports::RouteClipEditParams>::new())
        .output(output_schema_for::<crate::schema::ports::RouteClipEdited>)
        .params(ports::CLIP_EDIT_DOC),
    CommandSpec::new("route.clip.delete", "Delete Routing Clip", crate::checked!("route.clip.delete", ports::delete_clip))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::ports::RouteClipDeleteParams>::new())
        .output(output_schema_for::<crate::schema::ports::RouteClipDeleted>)
        .params(ports::CLIP_DELETE_DOC),
    CommandSpec::new("route.clip.body", "Clip Body", crate::checked!("route.clip.body", ports::body_of_clip))
        .icon("trace")
        .begins_edit()
        .contract(&TypedContract::<crate::schema::ports::RouteClipBodyParams>::new())
        .output(output_schema_for::<crate::schema::features::FeatureResult>)
        .params(ports::CLIP_BODY_DOC),
    CommandSpec::new("route.netlist.set", "Set Harness Netlist", crate::checked!("route.netlist.set", harness::netlist_set))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::harness::RouteNetlistSetParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteNetlistSummary>)
        .params(harness::NETLIST_SET_DOC),
    CommandSpec::new("route.netlist.get", "Get Harness Netlist", crate::checked!("route.netlist.get", harness::netlist_get))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<crate::schema::harness::RouteNetlistGetParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteNetlistGot>)
        .params(harness::NETLIST_GET_DOC),
    CommandSpec::new("route.auto", "Auto-Route Cable", crate::checked!("route.auto", harness::auto_route_cmd))
        .icon("trace")
        .begins_edit_when(harness::auto_makes_body)
        .contract(&TypedContract::<crate::schema::harness::RouteAutoParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteAutoResult>)
        .params(harness::AUTO_DOC),
    CommandSpec::new("route.relax", "Relax Cable Routes", crate::checked!("route.relax", harness::relax_cmd))
        .icon("trace")
        .contract(&TypedContract::<crate::schema::harness::RouteRelaxParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteRelaxResult>)
        .params(harness::RELAX_DOC),
    CommandSpec::new("route.bom", "Wire Harness BOM", crate::checked!("route.bom", harness::bom_cmd))
        .icon("list")
        .noundo()
        .contract(&TypedContract::<crate::schema::harness::RouteBomParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteBomResult>)
        .params(harness::BOM_DOC),
    CommandSpec::new("route.wireviz.import", "Import WireViz Netlist", crate::checked!("route.wireviz.import", harness::wireviz_import))
        .icon("edit")
        .contract(&TypedContract::<crate::schema::harness::RouteWirevizImportParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteWirevizImportResult>)
        .params(harness::WIREVIZ_IMPORT_DOC),
    CommandSpec::new("route.wireviz.sync", "Sync WireViz Lengths", crate::checked!("route.wireviz.sync", harness::wireviz_sync))
        .icon("edit")
        .noundo()
        .contract(&TypedContract::<crate::schema::harness::RouteWirevizSyncParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteWirevizSyncResult>)
        .params(harness::WIREVIZ_SYNC_DOC),
    CommandSpec::new("route.nailboard.export", "Export Harness Nailboard", crate::checked!("route.nailboard.export", harness::nailboard_export))
        .icon("trace")
        .noundo()
        .contract(&TypedContract::<crate::schema::harness::RouteNailboardExportParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteNailboardExportResult>)
        .params(harness::NAILBOARD_EXPORT_DOC),
    CommandSpec::new("route.guide.export", "Export Harness Build Guide", crate::checked!("route.guide.export", harness::guide_export))
        .icon("list")
        .noundo()
        .contract(&TypedContract::<crate::schema::harness::RouteGuideExportParams>::new())
        .output(output_schema_for::<crate::schema::harness::RouteGuideExportResult>)
        .params(harness::GUIDE_EXPORT_DOC),
    CommandSpec::new("motion.list", "List Motion Studies", crate::checked!("motion.list", list_studies))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&STUDY_LIST_CONTRACT)
        .output(output_schema_for::<MotionStudies>)
        .params(
            "no parameters → studies: [{id, name, steps, keys: [{joint, joint_name, index, unit, points: [[step, value]], expressions?, easings?, curves?}], configs?, params?, errors?}], \
             key values in the units motion.study takes (deg or mm), so a listed study's keys can go back to motion.study unchanged \
             (to change that study, pass its id as study: motion.study takes no id key); \
             traces: [{sketch, motion, samples, error}], the design's associative traces. Read-only",
        ),
    CommandSpec::new("motion.delete", "Delete Motion Study", crate::checked!("motion.delete", delete_study))
        .icon("delete")
        .contract(&STUDY_DELETE_CONTRACT)
        .output(output_schema_for::<MotionStudyDeleted>)
        .params("study"),
    CommandSpec::new("explode.create", "Exploded View", crate::checked!("explode.create", explode_create))
        .at("SOLID", "ASSEMBLE")
        .icon("explode")
        .enabled(has_parts_to_explode)
        .contract(&EXPLODE_CREATE_CONTRACT)
        .output(output_schema_for::<ExplodeCreated>)
        .params(
            "name?; scale? (automatic: occupied sibling groups pushed away from their mean centre by scale × their offset, default 1); \
             moves?: [{occurrence, translate: [x,y,z]}] (instead of automatic)",
        ),
    CommandSpec::new("explode.show", "Show Exploded View", crate::checked!("explode.show", explode_show))
        .icon("explode")
        .noundo()
        .contract(&EXPLODE_SHOW_CONTRACT)
        .output(output_schema_for::<ExplodeShown>)
        .params("view: id|name (or none: back to the assembled placement) — shown only; the design keeps its placements"),
    CommandSpec::new("explode.list", "List Exploded Views", crate::checked!("explode.list", explode_list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&EXPLODE_LIST_CONTRACT)
        .output(output_schema_for::<ExplodeViews>)
        .params("no parameters → views: [{id, name, moves: [[occurrence id, [x,y,z] mm]]}], the design's exploded views as the design saves them. Read-only"),
    CommandSpec::new("explode.delete", "Delete Exploded View", crate::checked!("explode.delete", explode_delete))
        .icon("delete")
        .contract(&EXPLODE_DELETE_CONTRACT)
        .output(output_schema_for::<ExplodeDeleted>)
        .params("view"),
];

const MAX_ITEMS: usize = 10_000;

/// `prefix` and the first number from 1 that no name in `taken` has: a default name never repeats
/// one in use, after a delete either, as joints' and the app's dialogs' default names (#9738).
fn free_name<'a>(prefix: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let taken: BTreeSet<&str> = taken.collect();
    let n = (1..=taken.len() + 1).find(|n| !taken.contains(format!("{prefix}{n}").as_str())).unwrap_or(1);
    format!("{prefix}{n}")
}

/// The name a call gives a contact set, a motion study or an exploded view, as the other names
/// are taken: without the spaces round it, and at most 128 characters. Blank text gives none, so
/// a new one is numbered and an old one keeps its name.
fn given_name(p: &Value, cmd: &str) -> Result<Option<String>> {
    match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.chars().count() > 128 => Err(bad(cmd, "`name` must be 1…128 characters")),
        n => Ok(n.map(str::to_string)),
    }
}

fn occurrences(s: &Session, p: &Value, cmd: &str) -> Result<Vec<u64>> {
    occurrences_in(s, p, cmd, false)
}

fn occurrences_with_root(s: &Session, p: &Value, cmd: &str) -> Result<Vec<u64>> {
    occurrences_in(s, p, cmd, true)
}

fn occurrences_in(s: &Session, p: &Value, cmd: &str, allow_root: bool) -> Result<Vec<u64>> {
    let list = p.get("occurrences").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`occurrences` must list occurrences"))?;
    if list.len() > MAX_ITEMS {
        return Err(bad(cmd, "too many occurrences"));
    }
    let mut out = Vec::new();
    for v in list {
        let id = occurrence_id(s, Some(v), cmd)?;
        if id == 0 && !allow_root {
            return Err(bad(cmd, "the root is not an occurrence"));
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

// ---- Contact ----

/// Maximum kernel depth-search work for a Check Contact command, shared across all sets.
const CONTACT_CHECK_DEPTH_WORK: usize = 1_000_000;

/// The placed bodies of the design, each with the occurrences it sits in.
fn placed(s: &Session) -> Vec<(Vec<u64>, Body)> {
    let st = s.model.state();
    placed_named(s, &st)
        .into_iter()
        .filter_map(|(path, _, placement)| {
            let (body, frame) = placement.ok()?;
            Some((path, solidcraft_kernel::transform_matrix(body, frame).ok()?))
        })
        .collect()
}

/// Each occurrence path, body name, and source body with its world frame. Contact passes the
/// frame to the kernel so it can remove the pair's common translation before moving the solids.
fn placed_named<'a>(s: &Session, st: &'a ModelState) -> Vec<(Vec<u64>, String, std::result::Result<(&'a Body, Mat), NotChecked>)> {
    let mut out = Vec::new();
    for (comp, path, m) in s.doc.placements() {
        if comp == 0 {
            continue;
        }
        for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp) {
            if b.body.is_mesh() {
                out.push((path.clone(), b.name.clone(), Err(NotChecked::Mesh)));
                continue;
            }
            // Moving a body into another component preserves its world placement using an
            // offset from its authoring frame. Contact and explode centres must use that
            // same offset as display and physical properties.
            let mut frame = s.doc.model_body_offset(b).map(|offset| solidcraft_doc::mat_mul(&m, offset)).unwrap_or(m);
            let finite = frame.iter().flatten().all(|value| value.is_finite());
            // A placement's last row is `0, 0, 0, 1` within 1e-9 (`is_placement`); the kernel's
            // depth query takes only the exact row.
            for column in &mut frame[..3] {
                column[3] = 0.0;
            }
            frame[3][3] = 1.0;
            let placement = if finite { Ok((&b.body, frame)) } else { Err(NotChecked::Placement) };
            out.push((path.clone(), b.name.clone(), placement));
        }
    }
    out
}

/// Why a body of an active contact set could not be checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NotChecked {
    /// A mesh body.
    Mesh,
    /// Its placement contains non-finite coordinates.
    Placement,
    /// The kernel could not measure a pair involving this body to the contact tolerance.
    Overlap,
    /// It is in no component, under Enable All Contact, which checks the bodies of components.
    NotInComponent,
}

impl NotChecked {
    /// The stable code the reply carries, for a translated message.
    pub fn code(self) -> &'static str {
        match self {
            NotChecked::Mesh => "mesh",
            NotChecked::Placement => "placement",
            NotChecked::Overlap => "overlap",
            NotChecked::NotInComponent => "not_in_component",
        }
    }

    /// The reason in English, for the reply.
    pub fn reason(self) -> &'static str {
        match self {
            NotChecked::Mesh => "a mesh body is not checked for contact",
            NotChecked::Placement => "its placement could not be applied",
            NotChecked::Overlap => "contact with another body could not be measured to the contact tolerance. Try a smaller set of closed solids",
            NotChecked::NotInComponent => "it is in no component; Enable All Contact checks the bodies of components",
        }
    }
}

/// A body of an active contact set that was left out of the check, and why (#29845: it used to be
/// left out with no word, so the check could say "no collision" for a pair it never looked at).
#[derive(Clone, Debug, PartialEq)]
pub struct Unchecked {
    /// The member occurrence's name (empty for a body in no component).
    pub occurrence: String,
    /// The body's name.
    pub body: String,
    /// Why it was not checked.
    pub why: NotChecked,
}

/// Pairs of bodies in one active contact set that pass through each other: (occurrence names),
/// and the bodies of the sets that could not be checked.
fn collisions(s: &Session) -> Result<(Vec<(String, String, f64)>, Vec<Unchecked>)> {
    let a = &s.doc.assembly;
    if !a.contact_enabled {
        return Ok((Vec::new(), Vec::new()));
    }
    let sets: Vec<Vec<u64>> = if a.contact_all {
        vec![s.doc.occurrences.iter().map(|o| o.id).collect()]
    } else {
        a.contact_sets.iter().filter(|c| !c.suppressed).map(|c| c.occurrences.clone()).collect()
    };
    let st = s.model.state();
    let bodies = placed_named(s, &st);
    let mut depth_work_left = CONTACT_CHECK_DEPTH_WORK;
    let mut intersections_left = contact_sweep::MAX_INTERSECTIONS;
    let name = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
    let mut out = Vec::new();
    let mut unchecked = Vec::new();
    let mut skip = |occurrence: u64, body: &str, why: NotChecked| {
        let u = Unchecked { occurrence: name(occurrence), body: body.to_string(), why };
        if !unchecked.contains(&u) {
            unchecked.push(u);
        }
    };
    // Enable All Contact checks the bodies of every component against each other. A body in no
    // component (made in the root) is named rather than left out with no word.
    if a.contact_all {
        for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == 0) {
            skip(0, &b.name, NotChecked::NotInComponent);
        }
    }
    for set in &sets {
        // The member of the set each body belongs to (its innermost occurrence in the set).
        let member = |path: &Vec<u64>| path.iter().rev().find(|o| set.contains(o)).copied();
        let mut tagged = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        for (path, body_name, body) in &bodies {
            let Some(o) = member(path) else { continue };
            match body {
                Ok((body, frame)) => {
                    tagged.push((o, *body, frame));
                    names.push(body_name);
                }
                Err(why) => skip(o, body_name, *why),
            }
        }
        let (pairs, unchecked_here) = collide_set(&tagged, &mut depth_work_left, &mut intersections_left)?;
        for (a, b, v) in pairs {
            out.push((name(a), name(b), v));
        }
        for (i, why) in unchecked_here {
            if let (Some((o, _, _)), Some(body_name)) = (tagged.get(i), names.get(i)) {
                skip(*o, body_name, why);
            }
        }
    }
    Ok((out, unchecked))
}

/// The confirmed collisions of one contact set, in pair order, and the indices of bodies
/// in pairs without a complete measurement. The kernel rejects distant pairs using exact boxes.
/// A pair the depth query gives no bracket for (a face with no depth bound, or a search that ran
/// out of work) is decided by the exact volume the two bodies share, at most `intersections_left`
/// intersections for the whole command.
fn collide_set(
    tagged: &[(u64, &Body, &Mat)],
    depth_work_left: &mut usize,
    intersections_left: &mut usize,
) -> Result<(Vec<(u64, u64, f64)>, Vec<(usize, NotChecked)>)> {
    let stop = solidcraft_kernel::stop_token();
    let cancelled = || solidcraft_doc::progress::cancelled() || stop.as_ref().is_some_and(|token| token.is_cancelled());
    let mut out = Vec::new();
    let mut unchecked = BTreeSet::new();
    for (i, (oa, ba, fa)) in tagged.iter().enumerate() {
        for (j, (ob, bb, fb)) in tagged.iter().enumerate().skip(i + 1) {
            if cancelled() {
                return Err(crate::EngineError::Cancelled("contact.check".into()));
            }
            if oa == ob {
                continue;
            }
            let tol = 1e-4 * ba.size().max(bb.size()).max(1.0);
            #[cfg(test)]
            let before = *depth_work_left;
            let depth = solidcraft_kernel::penetration_at(ba, fa, bb, fb, tol, depth_work_left);
            if cancelled() {
                return Err(crate::EngineError::Cancelled("contact.check".into()));
            }
            #[cfg(test)]
            DEPTH_QUERIES.with(|count| count.set(count.get() + usize::from(*depth_work_left < before)));
            let measured = match depth {
                Ok(Penetration::Bracket([lower, upper])) if lower > tol => {
                    // A witness proves the collision even if its maximum depth remains open.
                    out.push((*oa, *ob, lower));
                    upper - lower <= tol
                }
                Ok(Penetration::Bracket([_, upper])) => upper <= tol,
                // No bracket: a face with no depth bound (a procedural definition, such as an
                // offset), or the command's depth work ran out, which may drop a witness the search
                // had found. Main answered from the meshes. The exact shared volume answers
                // instead, as it does in motion.interference: shared volume is a collision whose
                // depth has the certified lower bound 0; none is clear.
                Ok(Penetration::Undecided | Penetration::WorkLimit) => match shared_volume(ba, fa, bb, fb, tol, intersections_left) {
                    Some(volume) if volume > 0.0 => {
                        out.push((*oa, *ob, 0.0));
                        false
                    }
                    Some(_) => true,
                    None => false,
                },
                Err(KernelError::Stopped(_)) => return Err(crate::EngineError::Cancelled("contact.check".into())),
                _ => false,
            };
            if cancelled() {
                return Err(crate::EngineError::Cancelled("contact.check".into()));
            }
            if !measured {
                unchecked.insert((i, NotChecked::Overlap));
                unchecked.insert((j, NotChecked::Overlap));
            }
        }
    }
    Ok((out, unchecked.into_iter().collect()))
}

/// The exact volume `a` and `b` share where their frames place them, or `None` when it was not
/// worked out: the intersection failed, its result is not a finite volume, or `intersections_left`
/// ran out. The pair is first placed relative to `fa`'s translation, as the depth query places it,
/// so a distant common translation does not round away their overlap. Where rounding the relative
/// translation may move a body by more than `tol`, the volume would not decide the pair either way.
fn shared_volume(a: &Body, fa: &Mat, b: &Body, fb: &Mat, tol: f64, intersections_left: &mut usize) -> Option<f64> {
    let ([fa, fb], rounding) = cad_geom::affine::recenter_pair(fa, fb).ok()?;
    if !(rounding <= tol) {
        return None;
    }
    *intersections_left = intersections_left.checked_sub(1)?;
    contact_sweep::intersection_volume((a, fa), (b, fb)).ok().filter(|volume| volume.is_finite() && *volume >= 0.0)
}

/// The fixed skew direction of [`inside`]'s ray.
// Fixed ray coordinates, not an approximation used to compute Euler's constant.
#[allow(clippy::approx_constant)]
const RAY: Vec3 = Vec3::new(0.577_215_664_9, 0.327_118_441_9, 0.751_891_438_7);

/// Ray parity along a skew direction (no axis-aligned edge hits).
fn inside(p: Vec3, tris: &[[Vec3; 3]]) -> bool {
    tris.iter().filter(|t| ray_crosses(p, t)).count() % 2 == 1
}

/// Whether the ray from `p` along [`RAY`] crosses triangle `t` (one that lies all but along
/// the ray never does).
fn ray_crosses(p: Vec3, t: &[Vec3; 3]) -> bool {
    let [a, b, c] = t;
    let (e1, e2) = (*b - *a, *c - *a);
    let h = RAY.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return false;
    }
    let f = 1.0 / det;
    let sv = p - *a;
    let u = f * sv.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = sv.cross(e1);
    let v = f * RAY.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    f * e2.dot(q) > 0.0
}

/// The point of triangle abc nearest p.
fn closest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let den = va + vb + vc;
    if den.abs() < 1e-300 {
        return a;
    }
    a + ab * (vb / den) + ac * (vc / den)
}

/// Whether joint `id` keeps its value when a study or a drive asks for another: it is suppressed,
/// so it places nothing, and a value stored now would turn its part when it is unsuppressed
/// (#9742). A suppressed joint in a motion link still carries its value to the joints it drives.
fn keeps_value(doc: &solidcraft_doc::Document, id: u64) -> bool {
    doc.assembly.joints.iter().any(|j| j.id == id && j.suppressed) && !doc.assembly.links.iter().any(|l| l.a == id || l.b == id)
}

/// Set joint values, stopping short where contact sets would collide or a closed loop could no
/// longer close: the values are moved from where they are toward `want` as far as they go. The
/// `given` values (joint, index) are driven; in a closed loop the others follow. Returns the
/// answer and the last solve.
pub(crate) fn drive_with_contact(s: &mut Session, want: &[(u64, Vec<f64>)], given: &BTreeSet<(u64, usize)>) -> Result<(Value, joints::Solution)> {
    drive_with_contact_within(s, want, given, &joints::Held::new(), Drive::Sample, &FrameChecks::default())
}

enum Drive {
    // A measurement (for example, finding limits) needs the trial values.
    Sample,
    // A reach's step also needs the trial values, and stops at the last placement checked clear
    // where a contact check runs out of samples or work.
    SampleToBudget,
    // Drive Joints and motion study playback show the pose the design will keep.
    Apply { stop_at_budget: bool },
}

/// What is left of a reach's limit on the positions its contact drives check, all of them together
/// (`joint.reach`'s `frame_checks`, for a frame of a drag); `None` where it sets none. A drive takes
/// the positions it checks off it, and where none are left it stops at the last position checked clear,
/// as where a budget runs out: `stopped_by_budget` {budget: [`FRAME`], fraction}. It goes on past them
/// until it has a clear position past its start: where the first stretch it checks has bodies passing
/// into each other, the positions it narrows down to before one comes out clear, or to closing in.
pub(crate) type FrameChecks = std::cell::Cell<Option<usize>>;

/// The budget a drive stopped by [`FrameChecks`] names.
pub(crate) const FRAME: &str = "frame";

/// [`drive_with_contact`] stopping at the last placement checked clear where a contact check runs out
/// of samples or work, or `frame` of its checks, as `joint.drive` with `stop_at_budget` does: a
/// reach's step goes as far as the checks allow, and the next goes on from there.
pub(crate) fn drive_with_contact_to_budget(
    s: &mut Session,
    want: &[(u64, Vec<f64>)],
    given: &BTreeSet<(u64, usize)>,
    frame: &FrameChecks,
) -> Result<(Value, joints::Solution)> {
    drive_with_contact_within(s, want, given, &joints::Held::new(), Drive::SampleToBudget, frame)
}

#[cfg(any(test, feature = "test-support"))]
thread_local!(static DRIVES_SOLVED: Cell<usize> = const { Cell::new(0) });

/// Tests only: how many joint drives this thread has solved (`joint.drive`, a contact or motion
/// drive). An app's tests count the ones its window thread solves.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn drives_solved() -> usize {
    DRIVES_SOLVED.with(Cell::get)
}

/// [`drive_with_contact`], which with `stop_at_budget` stops at the last placement checked clear
/// where a contact check runs out of samples or work, rather than failing (#5963):
/// `stopped_by_budget` {budget, fraction}. `kept`: the values a closed loop leaves where they are,
/// though nothing drives them (`joint.drive`'s `keep`). `frame`: the positions it may still check,
/// as [`drive_with_contact_to_budget`] takes them.
fn drive_with_contact_within(
    s: &mut Session,
    want: &[(u64, Vec<f64>)],
    given: &BTreeSet<(u64, usize)>,
    kept: &joints::Held,
    drive: Drive,
    frame: &FrameChecks,
) -> Result<(Value, joints::Solution)> {
    #[cfg(any(test, feature = "test-support"))]
    DRIVES_SOLVED.with(|n| n.set(n.get() + 1));
    let apply = matches!(drive, Drive::Apply { .. });
    let stop_at_budget = matches!(drive, Drive::Apply { stop_at_budget: true } | Drive::SampleToBudget);
    let baseline = s.doc.clone();
    // #25873: a solve moves a shown view's shown placement along with the design. The trials below
    // reset the design to `baseline` over and over, so the moves the drive started with go back at
    // the top of every placement: each solve composes the follow once over the whole move, and the
    // free moves a moved part loses are dropped afresh.
    let moves0 = (s.pending_moves.clone(), s.exploded.clone(), s.pending_move_records.clone());
    let start: Vec<(u64, Vec<f64>)> =
        want.iter().map(|(id, _)| (*id, s.doc.assembly.joints.iter().find(|j| j.id == *id).map(|j| j.values.clone()).unwrap_or_default())).collect();
    // Closed loops follow the driven values from where they start.
    let mut held: joints::Held = given
        .iter()
        .filter(|&&(id, i)| want.iter().any(|(w, q)| *w == id && i < q.len()))
        .map(|&(id, i)| {
            // A value the file leaves out is 0, as the solver reads it.
            let from = start.iter().find(|(s, _)| *s == id).and_then(|(_, q)| q.get(i).copied());
            ((id, i), from.unwrap_or(0.0))
        })
        .chain(kept.iter().map(|(v, at)| (*v, *at)))
        .collect();
    // A drive that takes effect drives its values by hand: each position drops the expressions of
    // the values it drives (below).
    let drops_exprs = |id: u64, n: usize, held: &joints::Held| apply && (0..n).any(|i| held.contains_key(&(id, i)));
    let mut blocked: BTreeSet<u64> = want.iter().map(|(id, _)| *id).filter(|id| keeps_value(&baseline, *id)).collect();
    // With contact sets on, a drive places the design at many positions between where its joints
    // are and where they are driven to, which differ only in the values of the joints driven. The
    // joints' frames are found and the solve is laid out once for them all, on the design as each
    // position has it: with the expressions it drops dropped.
    let laid_on = want
        .iter()
        .any(|(id, b)| {
            !blocked.contains(id)
                && drops_exprs(*id, b.len(), &held)
                && baseline.assembly.joints.iter().any(|j| j.id == *id && !j.exprs.values.is_empty())
        })
        .then(|| {
            let mut doc = (*baseline).clone();
            for (id, b) in want.iter().filter(|(id, _)| !blocked.contains(id)) {
                if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == *id) {
                    drop_driven_exprs(j, b.len(), &held);
                }
            }
            doc
        });
    // The rigid joints of its rigid groups and its welds are made once for the drive too.
    let state = s.model.state();
    let held_contents = if baseline.assembly.contact_enabled { baseline.held_joints(&state) } else { Vec::new() };
    let prepared = std::cell::RefCell::new(if baseline.assembly.contact_enabled {
        joints::Prepared::new(laid_on.as_ref().unwrap_or(&*baseline), &state, &held_contents)
    } else {
        None
    });
    #[cfg(test)]
    if prepared.borrow().is_some() {
        super::joints::solve_counts::laid_out();
    }
    // The design the last position on that layout was placed in: one the session alone holds is
    // put back to `baseline` in place, not copied from it again.
    let placed_in = PlacedIn::default();
    let trial = |s: &mut Session, t: f64, held: &joints::Held, blocked: &BTreeSet<u64>, prepared: Option<&mut joints::Prepared>, cams: &CamTables| {
        // Trial order must not affect free anchors or linked joint placements.
        if prepared.is_some() && placed_in.again(&mut s.doc) {
            put_back(s.doc_mut(), &baseline);
        } else {
            s.doc = baseline.clone();
        }
        if !cams.is_empty() {
            set_recoupled(s.doc_mut(), cams.clone().into_iter().collect());
        }
        let mut stored = Vec::with_capacity(want.len());
        if blocked.len() < want.len() {
            let doc = s.doc_mut();
            for ((id, a), (_, b)) in start.iter().zip(want) {
                if blocked.contains(id) {
                    continue;
                }
                if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == *id) {
                    let mut q: Vec<f64> = b.iter().enumerate().map(|(i, bv)| a.get(i).copied().unwrap_or(0.0) * (1.0 - t) + bv * t).collect();
                    joints::clamp(j, &mut q);
                    // A driven coordinate replaces its expression only if the drive takes effect.
                    if drops_exprs(*id, q.len(), held) {
                        drop_driven_exprs(j, q.len(), held);
                    }
                    stored.push((*id, q.clone()));
                    j.values = q;
                }
            }
        }
        match prepared {
            Some(prepared) => drive_solution_on(s, held, prepared, &stored),
            None => drive_solution(s, held),
        }
    };
    let mut check_connections = apply;
    let mut place = |s: &mut Session, t: f64, cams: &CamTables| {
        s.pending_moves.clone_from(&moves0.0);
        s.exploded.clone_from(&moves0.1);
        s.pending_move_records.clone_from(&moves0.2);
        // A layout has the tables the drive started with.
        let mut sol = if cams.is_empty() {
            trial(s, t, &held, &blocked, prepared.borrow_mut().as_mut(), cams)
        } else {
            trial(s, t, &held, &blocked, None, cams)
        };
        // Leaving out only the placements would let the next rebuild apply the refused
        // values (#30841). All contact and loop trials use the same joint graph.
        if std::mem::take(&mut check_connections) && !sol.ungrounded.is_empty() {
            let suppressed = blocked.len();
            blocked.extend(start.iter().map(|(id, _)| *id).filter(|&id| matches!(cannot_move(s, &sol, id), Some((_, Some(_))))));
            if blocked.len() > suppressed {
                held.retain(|&(id, _), _| !blocked.contains(&id));
                // The layout dropped the expressions of values no longer driven: every position
                // is solved in full.
                *prepared.borrow_mut() = None;
                sol = trial(s, t, &held, &blocked, None, cams);
            }
        }
        // A drive moves nothing in a joined group nothing fixed reaches (#26373): the solve places
        // the group's parts, but the trial keeps them where the design has them.
        let on_layout = cams.is_empty() && prepared.borrow().is_some();
        if on_layout {
            apply_solution_in_place(s, &sol);
        } else {
            apply_solution(s, &sol, false);
        }
        // A part kept at the mirror image of a moved one follows it, as a refresh places it.
        super::component::mirror::follow_in_drive(s);
        if on_layout {
            placed_in.placed(&s.doc);
        }
        sol
    };
    // A position that moves the part a cam turns on is placed again from the start, with the cam's
    // table for where the part stands there: the follower goes with it, and contacts see it so.
    let seats = cam_seats(&s.doc);
    let mut set = |s: &mut Session, t: f64| {
        let (mut seats, mut cams) = (seats.clone(), CamTables::new());
        let mut sol = place(s, t, &cams);
        for _ in 0..cam_rounds(&seats) {
            let behind = cams_left_behind(&s.doc, &s.model.state(), &mut seats);
            if behind.is_empty() {
                break;
            }
            cams.extend(behind);
            sol = place(s, t, &cams);
        }
        // Of the design where these tables fit, so parts moved back later count as moved.
        if !cams.is_empty() {
            s.cam_tables_recorded();
        }
        sol
    };
    // With contact sets enabled, place at t = 0 before building contact geometry. Otherwise skip
    // the t = 0 solve unless the target pose has conflicts and needs to distinguish pre-existing
    // open loops from newly opened ones.
    let mut open_at_start: Option<BTreeSet<u64>> =
        if s.doc.assembly.contact_enabled { Some(set(s, 0.0).conflicts.iter().map(|c| c.0).collect()) } else { None };
    let cache = if s.doc.assembly.contact_enabled { Some(contact_sweep::ContactGeometry::new(s)?) } else { None };
    let mut sol;
    let mut stopped = None;
    let mut ran: Option<&'static str> = None;
    let mut budget_lo: Option<f64> = None;
    if let Some(cache) = cache.filter(|cache| cache.has_pairs()) {
        // Where the joints are driven to: placed on the drive's own design and kept, then the design put
        // back where it starts. Placed on a copy of the session, the copy and its design were made and
        // dropped for that one placement.
        set(s, 1.0);
        let end = s.doc.clone();
        set(s, 0.0);
        // The positions checked are spaced by how far the pairs move against each other between two
        // ([`contact_sweep::ContactGeometry::stretch_share`]), never closer than the even spacing of
        // `samples_within`, so a drive checks no more of them than that count. Past what the budgets
        // allow, with `stop_at_budget` it stops at the last clear one, else it is refused.
        let (required, budget) = cache.samples_within(s, &end)?;
        #[cfg(test)]
        let allowed = contact_sweep::counts::checks_allowed(budget);
        #[cfg(not(test))]
        let allowed = budget;
        let limit = frame.get();
        let finest = 1.0 / required.max(1) as f64;
        let mut spent = contact_sweep::Spent::default();
        // `s` still stands at t = 0, where it was placed before the geometry was made.
        let overlaps = |s: &Session, clear: Option<&[Mat]>, spent: &mut contact_sweep::Spent, all: bool, ran: &mut Option<&'static str>| {
            let found = match clear {
                Some(clear) => cache.overlaps_past(s, clear, spent, all),
                None => cache.overlaps(s, spent, all),
            };
            match found {
                Err(e) if stop_at_budget && contact_sweep::ran_out(&e).is_some() => {
                    *ran = contact_sweep::ran_out(&e);
                    Ok(None)
                }
                r => r.map(Some),
            }
        };
        // Keep the existing recovery behaviour: an initially overlapping assembly may move
        // out of its invalid placement. Sweeps constrain motions that start collision-free.
        if overlaps(s, None, &mut spent, false, &mut ran)?.is_some_and(|o| o.is_empty()) {
            let mut lo = 0.0;
            let mut bracket = None;
            // Where the last position checked has the bodies and the joints' values.
            let (mut at, mut was) = (cache.frames(s)?, joint_values(s));
            // Where every pair was decided and found clear, kept for the whole drive: a pair that stands as it
            // stood there is still clear. Not the last clear position, where a pair may itself have been left
            // out: a pair creeping by less than the tolerance between positions would never be decided.
            let clear = at.clone();
            // How far on the next position goes: guessed from the whole move, then from the last stretch.
            let whole = stretch(&cache, &[&at, &cache.frames_in(&end)?], &[&was, &values_of(&end)], 1.0 / finest);
            let mut ahead = if whole > 0.0 { (0.9 / whole).min(1.0) } else { 1.0 };
            let mut checked = 0;
            // The last stretch was cut where a joint turns back: the next is not let grow across it.
            let mut turned_back = false;
            // The nearest position known to have bodies passing into each other, and the pairs there. Between
            // `lo` and it the drive checks the position of the even spacing nearest the middle until none is
            // left between: the bracket closed in on is never wider than the even spacing, and where the
            // pairs pass in once in it, it is the even spacing's own.
            let mut bad: Option<(f64, Vec<contact_sweep::Overlap>)> = None;
            // Where the pairs that passed in were already at rest, as on a contact a drag holds: from there the
            // even spacing's first position is checked first, and where it passes in too the drive stops there
            // at once (closing in would measure them again and not advance).
            let mut rest_at: Option<f64> = None;
            // Whether the pairs `bad` holds are the ones found at rest at `rest_at`: they are not measured again.
            let mut rest_known = false;
            let grid = required.max(1) as f64;
            // Where the bodies stand: the last position checked.
            let mut stands = 0.0;
            while lo < 1.0 {
                let between = bad.as_ref().map(|(b, _)| ((lo * grid + 1e-9).floor() + 1.0, (b * grid - 1e-9).ceil() - 1.0));
                if let Some((first, last)) = between
                    && first > last
                    && let Some((b, hits)) = bad.take()
                {
                    // Closing in measures the move to the bracket's end from the bodies standing there: after
                    // a clear position narrowing, they are put back.
                    if stands != b {
                        set(s, b);
                    }
                    // At rest only where the pairs the bracket closes on are: narrowing can find others
                    // there than the ones first found at rest, still some way off.
                    let rest = rest_at == Some(lo) && (rest_known || cache.at_rest(&at, &cache.frames(s)?, &hits, &mut spent)?);
                    bracket = Some((lo, b, hits, rest));
                    break;
                }
                // Past what is left of a frame's checks, the drive stops at the last clear position once it
                // has one past its start: a frame that moved nothing would do the same again.
                if limit.is_some_and(|n| checked >= n) && lo > 0.0 {
                    ran = Some(FRAME);
                    break;
                }
                if checked >= allowed {
                    if !stop_at_budget {
                        set(s, 0.0);
                        return Err(contact_sweep::over_budget(budget));
                    }
                    ran = Some(if budget < contact_sweep::MAX_SAMPLES { "work" } else { "samples" });
                    break;
                }
                let mut hi;
                let (frames, values) = if let (Some((first, last)), Some((b, _))) = (between, bad.as_ref()) {
                    hi = if rest_at == Some(lo) { first } else { (0.5 * (lo + b) * grid).round().clamp(first, last) } / grid;
                    set(s, hi);
                    #[cfg(test)]
                    contact_sweep::counts::narrowed();
                    (cache.frames(s)?, joint_values(s))
                } else {
                    let next = lo + ahead.max(finest);
                    hi = if next >= 1.0 - 1e-9 * finest { 1.0 } else { next };
                    // A stretch longer than the even spacing is judged through its middle too, placed first
                    // so that the drive stands at the end checked: the motion between placements half a
                    // stretch apart is taken as smooth, each joint's value going one way and the pairs'
                    // travel given by the two chords. Where a joint turns back, or the pairs move too far,
                    // a shorter stretch, down to the even spacing.
                    let (frames, values, share) = loop {
                        let halves = hi - lo > finest * (1.0 + 1e-9);
                        let middle = if halves {
                            set(s, 0.5 * (lo + hi));
                            #[cfg(test)]
                            contact_sweep::counts::middle();
                            Some((cache.frames(s)?, joint_values(s)))
                        } else {
                            None
                        };
                        set(s, hi);
                        let (frames, values) = (cache.frames(s)?, joint_values(s));
                        let Some((mf, mv)) = middle else {
                            let share = stretch(&cache, &[&at, &frames], &[&was, &values], (hi - lo) / finest);
                            break (frames, values, share);
                        };
                        if !one_way(&was, &mv, &values) {
                            hi = (0.5 * (lo + hi)).max(lo + finest);
                            turned_back = true;
                            continue;
                        }
                        let share = stretch(&cache, &[&at, &mf, &frames], &[&was, &mv, &values], (hi - lo) / finest);
                        if share > 1.0 {
                            hi = lo + ((hi - lo) * (0.9 / share).min(0.5)).max(finest);
                            continue;
                        }
                        break (frames, values, share);
                    };
                    let grow = if share > 0.0 { (0.9 / share).min(2.0) } else { 2.0 };
                    ahead = (hi - lo) * if std::mem::take(&mut turned_back) { grow.min(1.0) } else { grow };
                    (frames, values)
                };
                checked += 1;
                #[cfg(test)]
                contact_sweep::counts::checked();
                stands = hi;
                // A pair that stands as it stood at the start, where every pair was decided clear, still is.
                let Some(hits) = overlaps(s, Some(&clear), &mut spent, true, &mut ran)? else { break };
                if !hits.is_empty() {
                    // Pairs already at rest at `lo`, as on a held contact: the even spacing's next position is
                    // narrowed to first. Where it is clear, the part runs on along what it rests on, as it does
                    // with every position checked.
                    rest_known = bad.is_none() && cache.at_rest(&at, &frames, &hits, &mut spent)?;
                    if rest_known {
                        rest_at = Some(lo);
                    }
                    bad = Some((hi, hits));
                    continue;
                }
                (lo, at, was) = (hi, frames, values);
            }
            frame.set(limit.map(|n| n.saturating_sub(checked)));
            if ran.is_some() {
                budget_lo = Some(lo);
            }
            if let Some((lo, hi, hits, rest)) = bracket {
                // Where `s` stands, and the solve that put it there.
                let mut last = None;
                let mut place = |s: &mut Session, t: f64| last = Some((t, set(s, t)));
                // Pairs at rest at `lo` stop there: closing in would measure them again and not advance.
                let found =
                    if rest { Ok((lo, hits)) } else { cache.first_contact(s, &mut place, contact_sweep::Bracket { lo, hi, hits }, &mut spent) };
                match found {
                    // A check closing in ran out: the drive stops at the last clear sample, as when one
                    // of the samples runs out.
                    Err(e) if stop_at_budget && contact_sweep::ran_out(&e).is_some() => {
                        ran = contact_sweep::ran_out(&e);
                        budget_lo = Some(lo);
                        sol = set(s, lo);
                    }
                    found => {
                        let (lo, hits) = found?;
                        sol = match last {
                            Some((t, solved)) if t == lo => solved,
                            _ => set(s, lo),
                        };
                        let (a, b) = hits.first().map(|h| (h.a.clone(), h.b.clone())).unwrap_or_default();
                        stopped = Some(json!({"a": a, "b": b, "fraction": lo}));
                    }
                }
            } else if let Some(lo) = budget_lo {
                sol = set(s, lo);
            } else {
                sol = set(s, 1.0);
            }
        } else if ran.is_some() {
            // The check at the start ran out: nothing past it is known clear.
            budget_lo = Some(0.0);
            sol = set(s, 0.0);
        } else {
            sol = set(s, 1.0);
        }
    } else {
        sol = set(s, 1.0);
    }
    let mut stopped_by_loop = None;
    // The loops were not followed to the end: they ran out of work, not room. Unless the drive may
    // stop at a budget, that fails it, at once rather than after a search that runs out the same
    // way; where it may, the search below finds how far they do follow.
    let loop_work_ran_out = sol.loop_work_ran_out;
    if loop_work_ran_out && !stop_at_budget {
        return Err(bad("joint.drive", contact_sweep::OUT_OF_LOOP_WORK));
    }
    if !sol.conflicts.is_empty() {
        let open_at_start = open_at_start.get_or_insert_with(|| {
            let mut start_s = s.scratch();
            set(&mut start_s, 0.0).conflicts.iter().map(|c| c.0).collect()
        });
        let opened = |sol: &joints::Solution| sol.conflicts.iter().find(|c| !open_at_start.contains(&c.0)).map(|c| c.1.clone());
        if let Some(mut name) = opened(&sol) {
            // The furthest the loops still close, short of where contact stopped; the joint named is
            // the one whose loop opens first.
            let (mut lo, mut hi) = (0.0, stopped.as_ref().and_then(|v| v["fraction"].as_f64()).or(budget_lo).unwrap_or(1.0));
            for _ in 0..14 {
                let mid = (lo + hi) / 2.0;
                match opened(&set(s, mid)) {
                    None => lo = mid,
                    Some(n) => (hi, name) = (mid, n),
                }
            }
            sol = set(s, lo);
            stopped = None;
            if loop_work_ran_out {
                (budget_lo, ran) = (Some(lo), Some("work"));
            } else {
                budget_lo = None;
                stopped_by_loop = Some(json!({"joint": name, "fraction": lo}));
            }
        }
    }
    let values: Vec<Value> = want.iter().map(|(id, _)| json!({"joint": id, "values": effective_values(s, *id)})).collect();
    let mut out = json!({"values": values, "stopped_by_contact": stopped, "stopped_by_loop": stopped_by_loop, "conflicts": sol.conflicts.len()});
    if let (Some(fraction), Some(budget)) = (budget_lo, ran) {
        out["stopped_by_budget"] = json!({"budget": budget, "fraction": fraction});
    }
    Ok((out, sol))
}

/// Drops the expressions of `j`'s first `n` values that `held` drives: a drive that takes effect
/// drives them by hand.
fn drop_driven_exprs(j: &mut joints::Joint, n: usize, held: &joints::Held) {
    if !j.exprs.values.is_empty() {
        for i in 0..n {
            if held.contains_key(&(j.id, i)) {
                j.exprs.set_value(i, None);
            }
        }
    }
}

/// Puts `doc`, the design a drive placed its last position in, back to `baseline`, the one the
/// drive started from, in place. A position on the layout changes the values of the joints, the
/// expressions of the values a drive that takes effect drives, and where the occurrences are,
/// nothing else ([`super::joints::drive_solution_on`]).
fn put_back(doc: &mut solidcraft_doc::Document, baseline: &solidcraft_doc::Document) {
    for (j, from) in doc.assembly.joints.iter_mut().zip(&baseline.assembly.joints) {
        j.values.clone_from(&from.values);
        if j.exprs != from.exprs {
            j.exprs.clone_from(&from.exprs);
        }
    }
    for (o, from) in doc.occurrences.iter_mut().zip(&baseline.occurrences) {
        o.transform = from.transform;
    }
    // A mirror the last position's parts no longer place (`follow_in_drive`) is the design's
    // again.
    if doc.assembly.mirrors != baseline.assembly.mirrors {
        doc.assembly.mirrors.clone_from(&baseline.assembly.mirrors);
    }
    #[cfg(test)]
    assert!(*doc == *baseline, "a design put back in place is the one the drive started from");
}

/// The values of the design's joints, in order, each marked whether it is an angle: what a stretch of a
/// drive turns, and whether a joint turns back in it, is read off them. They are the values the joints
/// take ([`joints::joint_values`], as the even spacing reads them): a follower of a motion link in an open
/// chain takes its value from its link, and does not store it.
fn joint_values(s: &Session) -> Vec<(bool, f64)> {
    values_of(&s.doc)
}

/// [`joint_values`] of the design `doc`.
fn values_of(doc: &solidcraft_doc::Document) -> Vec<(bool, f64)> {
    let values = joints::joint_values(&doc.assembly);
    let mut out = Vec::new();
    for joint in doc.assembly.joints.iter().filter(|j| !j.suppressed) {
        let q = values.get(&joint.id);
        for index in 0..joint.kind.dofs().len() {
            out.push((joint.kind.is_angle(index), q.and_then(|q| q.get(index)).copied().unwrap_or(0.0)));
        }
    }
    out
}

/// Whether every joint's value goes one way from `a` through `m` to `b` (a change of a billionth or less
/// either side is none).
fn one_way(a: &[(bool, f64)], m: &[(bool, f64)], b: &[(bool, f64)]) -> bool {
    a.iter().zip(m).zip(b).all(|((a, m), b)| {
        let (there, back) = (m.1 - a.1, b.1 - m.1);
        there * back >= 0.0 || there.abs().min(back.abs()) <= 1e-9
    })
}

/// How much of one stretch of a drive the move through the positions of `path` (the bodies' frames and
/// the joints' values at each, in order) takes: the pairs' share
/// ([`contact_sweep::ContactGeometry::stretch_share`], each pair's travel longer by the arc of the turn), or
/// the turn's share of [`contact_sweep::STRETCH_TURN`], the larger. Up to 1 the checks at its two ends
/// cover it. `spacings`: how many even spacings it spans.
fn stretch(cache: &contact_sweep::ContactGeometry, path: &[&[Mat]], values: &[&[(bool, f64)]], spacings: f64) -> f64 {
    let turn: f64 = values.windows(2).map(|w| w[0].iter().zip(w[1]).filter(|(x, _)| x.0).map(|(x, y)| (x.1 - y.1).abs()).sum::<f64>()).sum();
    let half = 0.5 * turn.min(std::f64::consts::PI);
    let arc = if half > 1e-9 { half / half.det_sin() } else { 1.0 };
    cache.stretch_share(path, arc, spacings).max(turn / contact_sweep::STRETCH_TURN)
}

/// Cam tables (`MotionLink::lift`, with the link's ratio) by the index of their link.
type CamTables = BTreeMap<usize, (f64, Vec<f64>)>;

/// The design a drive placed its last position in. It is held weakly: while it is remembered, no
/// other design can take its address, so a design at that address is that design.
#[derive(Default)]
struct PlacedIn(std::cell::RefCell<std::sync::Weak<solidcraft_doc::Document>>);

impl PlacedIn {
    /// Remembers `doc` as the design the last position was placed in.
    fn placed(&self, doc: &std::sync::Arc<solidcraft_doc::Document>) {
        *self.0.borrow_mut() = std::sync::Arc::downgrade(doc);
    }

    /// Whether `doc` is the design the last position was placed in and nothing else holds it, so
    /// it can be put back in place. Forgets that design either way: a design with a weak
    /// reference to it can't be changed in place.
    fn again(&self, doc: &mut std::sync::Arc<solidcraft_doc::Document>) -> bool {
        let last = self.0.take();
        let same = std::ptr::eq(last.as_ptr(), std::sync::Arc::as_ptr(doc));
        drop(last);
        same && std::sync::Arc::get_mut(doc).is_some()
    }
}

/// Drive one joint (joint.drive), honouring contact sets. `kept`: the values of other joints that
/// a closed loop leaves where they are.
pub fn drive_joint(
    s: &mut Session,
    id: u64,
    q: Vec<f64>,
    given: usize,
    kept: &joints::Held,
    stop_at_budget: bool,
) -> Result<(Value, joints::Solution)> {
    let given = (0..given.min(q.len())).map(|i| (id, i)).collect();
    drive_with_contact_within(s, &[(id, q)], &given, kept, Drive::Apply { stop_at_budget }, &FrameChecks::default())
}

/// Drive exactly one coordinate, letting the other values follow loops (all but the `kept` ones)
/// and preserving expressions.
pub fn drive_joint_index(
    s: &mut Session,
    id: u64,
    q: Vec<f64>,
    index: usize,
    kept: &joints::Held,
    stop_at_budget: bool,
) -> Result<(Value, joints::Solution)> {
    let given = [(id, index)].into_iter().collect();
    drive_with_contact_within(s, &[(id, q)], &given, kept, Drive::Apply { stop_at_budget }, &FrameChecks::default())
}

/// A command's reply as JSON: the contact and motion study commands build their replies from the
/// types their output schemas describe, so the two can't drift apart.
fn typed_reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn enable_sets(s: &mut Session, p: &Value) -> Result<Value> {
    let enabled = bool_(p, "enabled").unwrap_or(true);
    s.doc_mut().assembly.contact_enabled = enabled;
    typed_reply("contact.enable_sets", ContactSwitch { enabled, all: None, param_warnings: Vec::new() })
}

fn enable_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let a = &mut s.doc_mut().assembly;
    a.contact_enabled = true;
    a.contact_all = true;
    typed_reply("contact.enable_all", ContactSwitch { enabled: true, all: Some(true), param_warnings: Vec::new() })
}

fn disable_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let a = &mut s.doc_mut().assembly;
    a.contact_enabled = false;
    a.contact_all = false;
    typed_reply("contact.disable_all", ContactSwitch { enabled: false, all: None, param_warnings: Vec::new() })
}

fn new_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "contact.create";
    let given = given_name(p, cmd)?;
    let occ = occurrences(s, p, cmd)?;
    if occ.len() < 2 {
        return Err(bad(cmd, "a contact set needs two or more occurrences"));
    }
    if s.doc.assembly.contact_sets.len() >= MAX_ITEMS {
        return Err(bad(cmd, "too many contact sets"));
    }
    let id = s.doc_mut().allocate_id()?;
    let name = given.unwrap_or_else(|| free_name("Contact Set", s.doc.assembly.contact_sets.iter().map(|c| c.name.as_str())));
    let a = &mut s.doc_mut().assembly;
    a.contact_sets.push(ContactSet { id, name: name.clone(), occurrences: occ, suppressed: false });
    a.contact_enabled = true;
    typed_reply(cmd, ContactSetCreated { set: id, name, param_warnings: Vec::new() })
}

fn set_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let key = match p.get("set") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, "`set` must be an id or a name")),
    };
    let numeric = p.get("set").is_some_and(Value::is_number);
    unique_reference(
        cmd,
        "contact set",
        &key,
        s.doc
            .assembly
            .contact_sets
            .iter()
            .enumerate()
            .filter(|(_, c)| c.id.to_string() == key || (!numeric && c.name == key))
            .map(|(i, c)| (c.id, i)),
    )?
    .ok_or_else(|| bad(cmd, format!("no contact set `{key}`")))
}

fn edit_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "contact.edit";
    let i = set_index(s, p, cmd)?;
    if bool_(p, "delete").unwrap_or(false) {
        s.doc_mut().assembly.contact_sets.remove(i);
        return typed_reply(cmd, ContactSetEdited { change: ContactSetChange::Deleted { deleted: true }, param_warnings: Vec::new() });
    }
    let given = given_name(p, cmd)?;
    let occ = if p.get("occurrences").is_some() { Some(occurrences(s, p, cmd)?) } else { None };
    if occ.as_ref().is_some_and(|o| o.len() < 2) {
        return Err(bad(cmd, "a contact set needs two or more occurrences"));
    }
    let Some(c) = s.doc_mut().assembly.contact_sets.get_mut(i) else { return Err(bad(cmd, "set")) };
    if let Some(o) = occ {
        c.occurrences = o;
    }
    if let Some(n) = given {
        c.name = n;
    }
    if let Some(x) = bool_(p, "suppressed") {
        c.suppressed = x;
    }
    let set = c.id;
    typed_reply(cmd, ContactSetEdited { change: ContactSetChange::Changed { set }, param_warnings: Vec::new() })
}

fn list_sets(s: &mut Session, _p: &Value) -> Result<Value> {
    let a = &s.doc.assembly;
    let sets = a.contact_sets.iter().map(ContactSetInfo::from).collect();
    typed_reply("contact.list", ContactSets { enabled: a.contact_enabled, all: a.contact_all, sets, param_warnings: Vec::new() })
}

fn check(s: &mut Session, _p: &Value) -> Result<Value> {
    let (found, unchecked) = collisions(s)?;
    let collisions = found.into_iter().map(|(a, b, depth_mm)| ContactCollision { a, b, depth_mm }).collect();
    let unchecked = unchecked
        .into_iter()
        .map(|u| ContactUnchecked { occurrence: u.occurrence, body: u.body, code: u.why.code().to_string(), reason: u.why.reason().to_string() })
        .collect();
    typed_reply("contact.check", ContactCheck { collisions, unchecked, param_warnings: Vec::new() })
}

// ---- Motion studies ----

/// The index of the study `p`'s `study` names, by its id or name.
pub(crate) fn study_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    // A number is an id first, text a name first: a study may be named like another's id.
    let (key, id_first) = match p.get("study") {
        Some(Value::Number(n)) => (n.to_string(), true),
        Some(Value::String(x)) => (x.clone(), false),
        _ => return Err(bad(cmd, "`study` must be an id or a name")),
    };
    let studies = &s.doc.assembly.studies;
    let by_id = studies.iter().position(|m| m.id.to_string() == key);
    if id_first && let Some(i) = by_id {
        return Ok(i);
    }
    let by_name = unique_reference(cmd, "motion study", &key, studies.iter().enumerate().filter(|(_, m)| m.name == key).map(|(i, m)| (m.id, i)))?;
    by_name.or(by_id).ok_or_else(|| bad(cmd, format!("no motion study `{key}`")))
}

fn study(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.study";
    let existing = if p.get("study").is_some() { Some(study_index(s, p, cmd)?) } else { None };
    let given = given_name(p, cmd)?;
    let steps = match p.get("steps") {
        Some(v) => {
            let n = v.as_f64().filter(|n| n.is_finite() && *n >= 1.0 && *n <= 100_000.0).ok_or_else(|| bad(cmd, "`steps` must be 1…100000"))?;
            Some(n.round() as u32)
        }
        None => None,
    };
    let mut keys = Vec::new();
    if let Some(list) = p.get("keys") {
        let list = list.as_array().ok_or_else(|| bad(cmd, "`keys` must be a list"))?;
        if list.len() > 1000 {
            return Err(bad(cmd, "too many keys"));
        }
        for k in list {
            let joint = joint_id(s, k.get("joint"), cmd)?;
            let kind = s.doc.assembly.joints.iter().find(|j| j.id == joint).map(|j| j.kind).unwrap_or(JointKind::Rigid);
            // Left out is 0; a value that is no whole number of 0 or more (-1, 1.5, "1") is refused,
            // not read as the joint's first value.
            let index = match k.get("index") {
                None => 0,
                Some(v) => {
                    v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "a key's `index` must be a whole number of 0 or more"))?
                }
            };
            if index >= kind.dofs().len() {
                return Err(bad(cmd, format!("joint {joint} has no moving value {index}")));
            }
            // Two keys for one joint value would have the later one win without a word.
            if let Some(first) = keys.iter().position(|o: &StudyKey| o.joint == joint && o.index == index) {
                let joint_name = s.doc.assembly.joints.iter().find(|j| j.id == joint).map_or_else(|| joint.to_string(), |j| j.name.clone());
                let study_name = str_(p, "name")
                    .map(str::to_string)
                    .or_else(|| existing.and_then(|i| s.doc.assembly.studies.get(i)).map(|m| m.name.clone()))
                    .unwrap_or_else(|| "a new study".into());
                return Err(bad(
                    cmd,
                    format!(
                        "motion study `{study_name}`: keys {} and {} both drive value {index} of joint `{joint_name}`; give each joint value one key",
                        first + 1,
                        keys.len() + 1
                    ),
                ));
            }
            let pts = k.get("points").and_then(Value::as_array).ok_or_else(|| bad(cmd, "each key needs `points`: [[step, value], …]"))?;
            if pts.is_empty() || pts.len() > 10_000 {
                return Err(bad(cmd, "a key needs 1…10000 points"));
            }
            let exprs_arr = match k.get("expressions") {
                Some(v) => {
                    let arr = v.as_array().ok_or_else(|| bad(cmd, "a key's `expressions` must be a list"))?;
                    if arr.len() != pts.len() {
                        return Err(bad(cmd, "a key's `expressions` must match `points` in length"));
                    }
                    if !arr.iter().all(|e| matches!(e, Value::Null | Value::String(_))) {
                        return Err(bad(cmd, "each entry in `expressions` must be a string or null"));
                    }
                    Some(arr)
                }
                None => None,
            };
            let mut raw_points = Vec::new();
            for (i, pt) in pts.iter().enumerate() {
                let (Some(st), Some(v)) = (pt.get(0).and_then(Value::as_f64).filter(|x| x.is_finite() && x.abs() < 1e9), pt.get(1)) else {
                    return Err(bad(cmd, "points are [step, value]"));
                };
                let expr_v = exprs_arr.and_then(|arr| arr.get(i)).filter(|e| !e.is_null());
                let src = if v.is_string() { v } else { expr_v.unwrap_or(v) };
                raw_points.push((st, value(s, src, kind.is_angle(index), cmd)?, super::joints::typed(Some(src))));
            }
            let (easings, curves) = parse_study_segments(k, raw_points.len().saturating_sub(1)).map_err(|e| bad(cmd, e))?;
            raw_points.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut points = Vec::with_capacity(raw_points.len());
            let mut exprs = Vec::with_capacity(raw_points.len());
            for (st, val, expr) in raw_points {
                points.push((st, val));
                exprs.push(expr);
            }
            let mut key = StudyKey { joint, index, points, exprs, easings, curves };
            key.normalize_exprs();
            keys.push(key);
        }
    }
    // Keys that ask for a value beyond its joint's limits: motion.play holds the value at the limit (#24243).
    let warnings = study_limit_warnings(s, &keys);
    let configs = match p.get("configs") {
        Some(v) => {
            let items = v.as_array().ok_or_else(|| bad(cmd, "`configs` must be a list"))?;
            let parsed = parse_study_configs(items).map_err(|e| bad(cmd, e))?;
            Some(parsed)
        }
        None => None,
    };
    let param_keys = match p.get("params") {
        Some(v) => {
            let items = v.as_array().ok_or_else(|| bad(cmd, "`params` must be a list"))?;
            let parsed = parse_study_params(items).map_err(|e| bad(cmd, e))?;
            Some(parsed)
        }
        None => None,
    };
    let total_steps = steps.or_else(|| existing.and_then(|i| s.doc.assembly.studies.get(i).map(|m| m.steps))).unwrap_or(100);
    if let Some(cs) = &configs {
        for c in cs {
            if c.step > total_steps {
                return Err(bad(cmd, format!("configuration key step {} exceeds study steps ({total_steps})", c.step)));
            }
            if s.doc.configs.row(solidcraft_doc::config::RowKey::Name(&c.config)).is_none() {
                return Err(bad(cmd, format!("no configuration `{}`", c.config)));
            }
        }
    }
    if let Some(ps) = &param_keys {
        for pk in ps {
            if pk.step > total_steps {
                return Err(bad(cmd, format!("parameter key step {} exceeds study steps ({total_steps})", pk.step)));
            }
        }
    }
    let cur_study = existing.and_then(|i| s.doc.assembly.studies.get(i));
    let remove_joint_track = p
        .get("remove_joint_track")
        .map(|raw| serde_json::from_value::<crate::schema::motion::MotionStudyJointTrack>(raw.clone()).map_err(|e| bad(cmd, e.to_string())))
        .transpose()?;
    if let Some(remove) = remove_joint_track {
        if p.get("keys").is_some() {
            return Err(bad(cmd, "remove_joint_track and keys are mutually exclusive"));
        }
        let current = cur_study.ok_or_else(|| bad(cmd, "remove_joint_track requires an existing study"))?;
        keys.clone_from(&current.keys);
        let before = keys.len();
        keys.retain(|key| (key.joint, key.index) != (remove.joint, remove.index));
        if keys.len() == before {
            return Err(bad(cmd, "the joint track no longer exists"));
        }
    }
    let replaces_keys = p.get("keys").is_some() || p.get("remove_joint_track").is_some();
    let eff_configs = configs.as_deref().unwrap_or_else(|| cur_study.map_or(&[], |m| m.configs.as_slice())).to_vec();
    let eff_params = param_keys.as_deref().unwrap_or_else(|| cur_study.map_or(&[], |m| m.params.as_slice())).to_vec();
    // Keys kept from the saved study must still fall inside a shortened one (the sent ones were checked above).
    if let Some(c) = eff_configs.iter().find(|c| c.step > total_steps) {
        return Err(bad(cmd, format!("configuration key step {} exceeds study steps ({total_steps})", c.step)));
    }
    if let Some(k) = eff_params.iter().find(|k| k.step > total_steps) {
        return Err(bad(cmd, format!("parameter key step {} exceeds study steps ({total_steps})", k.step)));
    }
    let eff_keys = if replaces_keys { keys.clone() } else { cur_study.map_or_else(Vec::new, |m| m.keys.clone()) };
    let preview_study = MotionStudy {
        id: 0,
        name: given.clone().or_else(|| cur_study.map(|m| m.name.clone())).unwrap_or_else(|| "study".into()),
        steps: total_steps,
        keys: eff_keys,
        configs: eff_configs,
        params: eff_params,
    };
    if configs.is_some() || param_keys.is_some() {
        let check_steps: BTreeSet<u32> = preview_study.configs.iter().map(|c| c.step).chain(preview_study.params.iter().map(|p| p.step)).collect();
        for st in check_steps {
            let mut trial = s.doc.as_ref().clone();
            if let Some(cfg) = preview_study.active_config_at(f64::from(st)) {
                trial.apply_configuration(solidcraft_doc::config::RowKey::Name(cfg)).map_err(|e| bad(cmd, e.to_string()))?;
            }
            let active = preview_study.active_params_at(f64::from(st));
            if !active.is_empty() {
                trial.change_params_atomic(&active).map_err(|e| bad(cmd, e.to_string()))?;
            }
        }
    }
    if let Some(err) = solidcraft_doc::motion::study_curve_errors_keyed(&s.doc, &preview_study).into_iter().next() {
        return Err(bad(cmd, err));
    }
    let doc = s.doc_mut();
    let id = match existing {
        Some(i) => doc.assembly.studies.get(i).ok_or_else(|| bad(cmd, "no such motion study"))?.id,
        None => doc.allocate_id()?,
    };
    let count = doc.assembly.studies.len();
    let a = &mut doc.assembly;
    let out = match existing.and_then(|i| a.studies.get_mut(i)) {
        Some(m) => {
            if let Some(n) = steps {
                m.steps = n;
            }
            if replaces_keys {
                m.keys = keys;
            }
            if let Some(cs) = configs {
                m.configs = cs;
            }
            if let Some(ps) = param_keys {
                m.params = ps;
            }
            if let Some(n) = given {
                m.name = n;
            }
            m.clone()
        }
        None => {
            if count >= MAX_ITEMS {
                return Err(bad(cmd, "too many motion studies"));
            }
            let m = MotionStudy {
                id,
                name: given.unwrap_or_else(|| free_name("Motion Study", a.studies.iter().map(|m| m.name.as_str()))),
                steps: steps.unwrap_or(100),
                keys,
                configs: configs.unwrap_or_default(),
                params: param_keys.unwrap_or_default(),
            };
            a.studies.push(m.clone());
            m
        }
    };
    typed_reply(cmd, MotionStudySaved { study: out.id, name: out.name, steps: out.steps, keys: out.keys.len(), warnings, param_warnings: Vec::new() })
}

/// One warning for each key of a study that asks a joint value for more than its limits allow:
/// how many of its points do, and the worst. (The values a key holds are radians and mm.)
fn study_limit_warnings(s: &Session, keys: &[StudyKey]) -> Vec<String> {
    let mut out = Vec::new();
    for key in keys {
        let Some(joint) = s.doc.assembly.joints.iter().find(|j| j.id == key.joint) else { continue };
        let mut worst: Option<(f64, f64, super::limit_warnings::Beyond)> = None;
        let mut count = 0;
        for (step, value) in &key.points {
            let Some(past) = super::limit_warnings::beyond(joint, key.index, *value) else { continue };
            count += 1;
            let excess = (past.requested - past.limit).abs();
            if worst.as_ref().is_none_or(|(_, e, _)| excess > *e) {
                worst = Some((*step, excess, past));
            }
        }
        if let Some((step, _, past)) = worst {
            out.push(format!(
                "key on joint `{}` ({}): {count} of its {} points ask for a value beyond the joint's limits, the furthest at step {step}: {}; motion.play holds the value at the limit",
                joint.name,
                past.name,
                key.points.len(),
                past.phrase()
            ));
        }
    }
    out
}

/// Resolves any parametric expressions in `m` against `s`'s current parameters and validates
/// any segment curve formulas when `m` has no model keyframes (model-keyed studies validate each
/// curve segment in its keyed state on save and at runtime).
pub(crate) fn resolve_study(s: &Session, m: &MotionStudy, cmd: &str) -> Result<MotionStudy> {
    let has_exprs = m.keys.iter().any(StudyKey::has_exprs);
    let has_curves = m.keys.iter().any(StudyKey::has_curves);
    if !has_exprs && (!has_curves || m.has_model_keys()) {
        return Ok(m.clone());
    }
    let params = joints::Params::new(&s.doc);
    let resolved =
        if has_exprs { solidcraft_doc::motion::expressed_study(&params, &s.doc, m).map_err(|e| bad(cmd, e.to_string()))? } else { m.clone() };
    if has_curves
        && !m.has_model_keys()
        && let Some(err) = solidcraft_doc::motion::study_curve_errors(&params, &s.doc, &resolved).into_iter().next()
    {
        return Err(bad(cmd, err));
    }
    Ok(resolved)
}

/// Joint values of a study at a step: (joint, full value vector).
pub(crate) fn values_at(s: &Session, m: &MotionStudy, step: f64, cmd: &str) -> Result<Vec<(u64, Vec<f64>)>> {
    let params = m.keys.iter().any(StudyKey::has_curves).then(|| joints::Params::new(&s.doc));
    let mut out: Vec<(u64, Vec<f64>)> = Vec::new();
    for k in &m.keys {
        let v = match params.as_ref() {
            Some(params) if k.has_curves() => {
                let joint = s.doc.assembly.joints.iter().find(|j| j.id == k.joint);
                let kind = if joint.is_some_and(|j| j.kind.is_angle(k.index)) {
                    solidcraft_doc::expr::Kind::Angle
                } else {
                    solidcraft_doc::expr::Kind::Length
                };
                let jname = joint.map_or("?", |j| j.name.as_str());
                k.value_at_with(step, params, kind, &m.name, jname).map_err(|e| bad(cmd, e.to_string()))?.or_else(|| k.value_at(step))
            }
            _ => k.value_at(step),
        };
        let Some(v) = v else { continue };
        let pos = match out.iter().position(|(j, _)| *j == k.joint) {
            Some(i) => i,
            None => {
                let cur = s.doc.assembly.joints.iter().find(|j| j.id == k.joint).map(|j| j.values.clone()).unwrap_or_default();
                out.push((k.joint, cur));
                out.len() - 1
            }
        };
        if let Some((_, q)) = out.get_mut(pos) {
            if q.len() <= k.index {
                q.resize(k.index + 1, 0.0);
            }
            if let Some(x) = q.get_mut(k.index) {
                *x = v;
            }
        }
    }
    Ok(out)
}

/// The values a study keys: (joint, index).
pub(crate) fn keyed(m: &MotionStudy) -> BTreeSet<(u64, usize)> {
    m.keys.iter().map(|k| (k.joint, k.index)).collect()
}

/// Where each occurrence is: (name, world transform).
pub(super) fn positions(s: &Session) -> Vec<(String, Mat)> {
    let worlds = joints::occurrence_worlds(&s.doc);
    let mut all: Vec<(String, Mat)> = s.doc.occurrences.iter().zip(worlds).map(|(o, world)| (o.name.clone(), world)).collect();
    // And the copies that flexible occurrences of linked subassemblies have of the occurrences
    // inside them, each named with its occurrence in front (`hinge:2/arm:1`), and the flexible
    // occurrences inside that one which it is under between them (`unit:2/hinge:1/arm:1`).
    let posed = s.doc.posed_worlds();
    if !posed.is_empty() {
        let names: std::collections::HashMap<u64, &str> = s.doc.occurrences.iter().map(|o| (o.id, o.name.as_str())).collect();
        let name = |id: u64| names.get(&id).copied().unwrap_or_default();
        all.extend(posed.into_iter().map(|copy| {
            let way: Vec<&str> = std::iter::once(copy.occurrence).chain(copy.through.iter().copied()).chain([copy.inner]).map(name).collect();
            (way.join("/"), copy.world)
        }));
    }
    all
}

/// The occurrences placed differently `after` than `before` ([`positions`] of one design, so in
/// the same order even where two share a name), and the copies of flexible occurrences that
/// are: one of those that `before` has not got was made since, so it moved.
pub(super) fn moved<'a>(before: &'a [(String, Mat)], after: &'a [(String, Mat)]) -> impl Iterator<Item = &'a (String, Mat)> {
    let differs = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).any(|(x, y)| (x - y).abs() > 1e-9);
    // The same lists: side by side. A copy was made or given up between them: by name.
    let aligned = before.len() == after.len() && before.iter().zip(after).all(|((a, _), (b, _))| a == b);
    let was: std::collections::HashMap<&str, Vec<&Mat>> = if aligned {
        std::collections::HashMap::new()
    } else {
        let mut was: std::collections::HashMap<&str, Vec<&Mat>> = std::collections::HashMap::new();
        for (name, m) in before {
            was.entry(name.as_str()).or_default().push(m);
        }
        was
    };
    after
        .iter()
        .enumerate()
        .filter(move |(i, (name, a))| {
            if aligned {
                before.get(*i).is_none_or(|(_, b)| differs(a, b))
            } else {
                !was.get(name.as_str()).is_some_and(|all| all.iter().any(|b| !differs(a, b)))
            }
        })
        .map(|(_, a)| a)
}

/// Where occurrence `name` is placed by `m`: its origin and axes.
fn part_pose(name: &str, m: &Mat) -> PartPose {
    let row = |i: usize| m.get(i).map_or([0.0; 3], |r| [r[0], r[1], r[2]]);
    PartPose { occurrence: name.to_string(), pose: Pose { origin: row(3), x: row(0), y: row(1), z: row(2) } }
}

/// `drive_with_contact`'s report, typed. Its other callers read it as JSON, so it stays JSON there.
fn drive_report(cmd: &str, out: Value) -> Result<DriveReport> {
    serde_json::from_value(out).map_err(|e| bad(cmd, e.to_string()))
}

pub(crate) fn apply_study_model_step(t: &mut Session, study: &MotionStudy, step: f64, cmd: &str) -> Result<()> {
    let failing_before: BTreeMap<u64, String> = t.model.results.iter().filter_map(|r| Some((r.id, r.error.clone()?))).collect();
    if let Some(cfg) = study.active_config_at(step) {
        crate::cmd::config::put_row(t, solidcraft_doc::config::RowKey::Name(cfg), cmd, crate::cmd::config::Failures::Refuse)?;
    }
    let active_params = study.active_params_at(step);
    if !active_params.is_empty() {
        let solved_before = t.solved_sketches();
        t.doc_mut().change_params_atomic(&active_params).map_err(|e| bad(cmd, e.to_string()))?;
        t.settle_value_edit_with_joints(&solved_before)?;
    }
    let new_errors: Vec<String> = t
        .model
        .results
        .iter()
        .filter_map(|r| r.error.as_ref().filter(|err| failing_before.get(&r.id) != Some(*err)).map(|err| format!("{}: {err}", r.name)))
        .collect();
    if !new_errors.is_empty() {
        return Err(bad(cmd, format!("motion study `{}` failed to rebuild: {}", study.name, new_errors.join("; "))));
    }
    Ok(())
}

/// Applies step-keyed configuration switches and parameter overrides incrementally on a scratch session,
/// avoiding unnecessary model rebuilds between keyframes.
pub(crate) struct StudyModelApplier {
    base_doc: std::sync::Arc<solidcraft_doc::Document>,
    base_model: solidcraft_doc::Model,
    last: (Option<String>, Vec<(String, String)>),
    sample_seen: bool,
}

impl StudyModelApplier {
    pub(crate) fn new(s: &Session) -> Self {
        Self { base_doc: s.doc.clone(), base_model: s.model.clone(), last: (None, Vec::new()), sample_seen: false }
    }

    pub(crate) fn reset(&mut self) {
        self.last = (None, Vec::new());
        self.sample_seen = false;
    }

    pub(crate) fn apply(&mut self, t: &mut Session, study: &MotionStudy, step: f64, cmd: &str) -> Result<bool> {
        let had_prior = self.sample_seen;
        self.sample_seen = true;
        if !study.has_model_keys() {
            return Ok(false);
        }
        let desired = (study.active_config_at(step).map(str::to_string), study.active_params_at(step));
        if desired == self.last {
            return Ok(false);
        }
        let prev_joints: Vec<(u64, Vec<f64>)> = if had_prior {
            t.doc.assembly.joints.iter().filter(|j| j.kind != JointKind::Rigid).map(|j| (j.id, j.values.clone())).collect()
        } else {
            Vec::new()
        };
        t.doc = self.base_doc.clone();
        t.model = self.base_model.clone();
        t.clear_pending_moves();
        apply_study_model_step(t, study, step, cmd)?;
        if !prev_joints.is_empty() {
            let restore_want: Vec<(u64, Vec<f64>)> = prev_joints
                .into_iter()
                .filter(|(id, vals)| !vals.is_empty() && t.doc.assembly.joints.iter().any(|j| j.id == *id && j.kind != JointKind::Rigid))
                .collect();
            if !restore_want.is_empty() {
                let restore_given: BTreeSet<(u64, usize)> =
                    restore_want.iter().flat_map(|(id, vals)| (0..vals.len()).map(move |idx| (*id, idx))).collect();
                let contact_before = t.doc.assembly.contact_enabled;
                if contact_before {
                    t.doc_mut().assembly.contact_enabled = false;
                }
                let res = drive_with_contact(t, &restore_want, &restore_given);
                if contact_before {
                    t.doc_mut().assembly.contact_enabled = true;
                }
                res?;
            }
        }
        self.last = desired;
        Ok(true)
    }
}

fn play(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.play";
    let i = study_index(s, p, cmd)?;
    let raw = s.doc.assembly.studies.get(i).cloned().ok_or_else(|| bad(cmd, "study"))?;
    let step = p.get("step").and_then(Value::as_f64).filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, "`step` must be a number"))?;
    let clamped = step.clamp(0.0, f64::from(raw.steps));
    if bool_(p, "preview").unwrap_or(false) {
        return play_preview(s, &raw, clamped, cmd);
    }
    // Applying a step ends a preview: the design it was shown over is the one this play changes.
    end_play_preview(s);
    let before = positions(s);
    let model_keyed = raw.has_model_keys();
    let prev_state = if model_keyed {
        let prev = (s.doc.clone(), s.model.clone());
        let (base_doc, base_model, merged) = match &s.study_model_baseline {
            Some(b) if b.study_id == raw.id && std::sync::Arc::ptr_eq(&s.doc, &b.after_doc) => {
                (b.base_doc.clone(), b.base_model.clone(), b.carries_generated)
            }
            // A route-only edit between steps keeps the pre-study baseline, with the edit
            // carried in, so stepping back does not re-capture the study-modified state as
            // the new baseline. The occurrences a keyed study generated come along too —
            // both the document's own records and the pattern features' occurrence lists,
            // which name the copies to reconcile — so the replay regrows a generated copy
            // under the id it recorded for it, where the counter a route edit advanced
            // would give a fresh one and break an anchor made on that copy. A net-zero
            // edit (a route created and deleted again) keeps the baseline the same way.
            // Any other change still discards it.
            Some(b) if b.study_id == raw.id && s.doc.differs_only_in_routes(&b.after_doc) => {
                let mut base = (*b.base_doc).clone();
                base.copy_routes_from(&s.doc);
                base.next_id = s.doc.next_id;
                let mut merged = false;
                for occurrence in &s.doc.occurrences {
                    if !base.occurrences.iter().any(|o| o.id == occurrence.id) {
                        base.occurrences.push(occurrence.clone());
                        merged = true;
                    }
                }
                for feature in &mut base.features {
                    let solidcraft_doc::FeatureKind::Pattern { occurrences, .. } = &mut feature.kind else { continue };
                    let extra: Vec<u64> = s
                        .doc
                        .feature(feature.id)
                        .and_then(|current| match &current.kind {
                            solidcraft_doc::FeatureKind::Pattern { occurrences, .. } => Some(occurrences.clone()),
                            _ => None,
                        })
                        .map(|ids| ids.iter().copied().filter(|id| !occurrences.contains(id)).collect())
                        .unwrap_or_default();
                    if !extra.is_empty() {
                        occurrences.extend(extra);
                        merged = true;
                    }
                }
                (std::sync::Arc::new(base), b.base_model.clone(), merged)
            }
            _ => (s.doc.clone(), s.model.clone(), false),
        };
        s.doc = base_doc.clone();
        s.model = base_model.clone();
        // A merged-in occurrence the retained baseline's own evaluation never placed: with
        // no keyed config or parameter at this step to settle the model, make the document
        // and the model agree now, so the reconciliation lands before the baseline below
        // records the document this play ends with.
        if merged && raw.active_config_at(clamped).is_none() && raw.active_params_at(clamped).is_empty() {
            s.refresh();
        }
        Some((prev.0, prev.1, base_doc, base_model, merged))
    } else {
        None
    };
    let before_vals: Vec<(u64, Vec<f64>, Vec<Option<String>>)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| j.kind != JointKind::Rigid && (j.captured.is_none() || j.base_values.is_none()))
        .map(|j| (j.id, j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, j.kind.dofs().len())))
        .collect();
    let run_play = (|| -> Result<(MotionStudy, Value, joints::Solution)> {
        if model_keyed {
            apply_study_model_step(s, &raw, clamped, cmd)?;
        }
        let m = resolve_study(s, &raw, cmd)?;
        let want = values_at(s, &m, clamped, cmd)?;
        let given = keyed(&m);
        let (out, sol) =
            drive_with_contact_within(s, &want, &given, &joints::Held::new(), Drive::Apply { stop_at_budget: false }, &FrameChecks::default())?;
        Ok((m, out, sol))
    })();
    let (m, out, sol) = match run_play {
        Ok(res) => res,
        Err(e) => {
            if let Some((prev_doc, prev_model, ..)) = prev_state {
                s.doc = prev_doc;
                s.model = prev_model;
            }
            return Err(e);
        }
    };
    let mut pending = std::mem::take(&mut s.pending_joint_bases);
    for (jid, old_vals, old_exprs) in before_vals {
        if let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == jid) {
            let dofs = j.kind.dofs().len();
            let cur_exprs = crate::normalize_joint_exprs(&j.exprs.values, dofs);
            if j.values != old_vals || cur_exprs != old_exprs {
                pending.entry(jid).or_insert((old_vals, old_exprs));
            }
        }
    }
    s.pending_joint_bases = pending;
    // Keep the drive's placements on refresh, as joint.drive does. A fresh solve for the
    // same model would move the floating groups that the drive deliberately left alone.
    s.joints_placed();
    if let Some((_, _, base_doc, base_model, carries_generated)) = prev_state {
        s.study_model_baseline =
            Some(crate::StudyModelBaseline { study_id: raw.id, base_doc, base_model, carries_generated, after_doc: s.doc.clone() });
    }
    let drive = drive_report(cmd, out)?;
    let after = positions(s);
    let moved: Vec<&(String, Mat)> = moved(&before, &after).collect();
    let any_moved = !moved.is_empty();
    let shown: Vec<&(String, Mat)> = if bool_(p, "quiet").unwrap_or(false) { moved } else { after.iter().collect() };
    let positions = shown.iter().map(|(n, t)| part_pose(n, t)).collect();
    let unmoved = unmoved_joints(s, &sol, &keyed(&m));
    typed_reply(cmd, StudyPlayed { drive, moved: any_moved, positions, unmoved, param_warnings: Vec::new() })
}

/// `motion.play` with `preview`: the study's step is solved on a copy of the design and only
/// shown, as a joint drag's frame is ([`crate::DragPreview`] over [`crate::PlayPreview`]). The
/// design, its history and its saved file are left as they are, so a step adds no undo step,
/// places and redraws nothing but the moved parts, and is not autosaved. Playing a study live
/// from a script applied each step to the design before, which on a large assembly took a third
/// of a second a step. `positions` is empty: the reply stays small at every step.
fn play_preview(s: &mut Session, raw: &MotionStudy, step: f64, cmd: &str) -> Result<Value> {
    if raw.has_model_keys() {
        return Err(bad(cmd, "`preview` shows a study's joint keys only; this one keys configurations or parameters: play it without `preview`"));
    }
    // The world the steps are shown over: placed once, without any shown frame's moves or poses.
    let current = s.play_preview.as_ref().is_some_and(|b| std::sync::Arc::ptr_eq(&b.design, &s.doc) && b.pending == s.pending_moves);
    if !current {
        end_play_preview(s);
        let shown = s.drag_preview.take();
        let world = s.world_state();
        s.drag_preview = shown;
        s.play_preview =
            Some(crate::PlayPreview { design: s.doc.clone(), world: world?, pending: s.pending_moves.clone(), poses: false, warm: None });
    }
    // A copy solves from the design's own poses, or from the pose the last step left when that is
    // the same and nearer (`motion_warm`): a step after another follows the crank a few degrees,
    // not the whole way from the design again.
    let study = json!(raw.id);
    let warm = s.play_preview.as_ref().and_then(|p| p.warm.as_ref());
    let mut sc = super::motion_warm::study_step_copy(s, &study, step, warm);
    let m = resolve_study(&sc, raw, cmd)?;
    let want = values_at(&sc, &m, step, cmd)?;
    let given = keyed(&m);
    let (out, sol) =
        drive_with_contact_within(&mut sc, &want, &given, &joints::Held::new(), Drive::Apply { stop_at_budget: false }, &FrameChecks::default())?;
    // Where each occurrence is shown: its move not captured, else the design's placement. A part an
    // exploded view shows apart keeps the view's shift when the joints move it (the solve carries
    // it in the copy's moves), so the frame shows it where an applied step would.
    let shown_at = |pending: &BTreeMap<u64, Mat>, o: &solidcraft_doc::Occurrence| pending.get(&o.id).copied().unwrap_or(o.transform);
    let design: std::collections::HashMap<u64, Mat> = s.doc.occurrences.iter().map(|o| (o.id, shown_at(&s.pending_moves, o))).collect();
    let moves: BTreeMap<u64, Mat> = sc
        .doc
        .occurrences
        .iter()
        .map(|o| (o.id, shown_at(&sc.pending_moves, o)))
        .filter(|(id, at)| design.get(id).is_some_and(|t| t != at))
        .collect();
    // A flexible occurrence of a linked subassembly turns its parts by its poses, not by moving an
    // occurrence: those are shown in place of the design's (`Session::pending_poses`), as the
    // Motion Study dialog shows them.
    let poses = (sc.doc.assembly.poses != s.doc.assembly.poses).then(|| sc.doc.assembly.poses.clone());
    let moved = !moves.is_empty() || poses.is_some();
    let unmoved = unmoved_joints(&sc, &sol, &keyed(&m));
    s.drag_preview = Some(crate::DragPreview { design: s.doc.clone(), moves });
    if let Some(preview) = s.play_preview.as_mut() {
        // Shown poses only replace ones this preview showed, never ones a dialog shows.
        if poses.is_some() || preview.poses {
            preview.poses = poses.is_some();
            s.pending_poses = poses;
        }
    }
    let drive = drive_report(cmd, out)?;
    let reply = typed_reply(cmd, StudyPlayed { drive, moved, positions: Vec::new(), unmoved, param_warnings: Vec::new() })?;
    let warm = super::motion_warm::warm_start_after(s, &study, step, &sc, &reply);
    if let Some(preview) = s.play_preview.as_mut() {
        preview.warm = warm;
    }
    Ok(reply)
}

/// End the steps `motion.play` previews: its frame, and the poses it showed, go away.
fn end_play_preview(s: &mut Session) {
    let Some(shown) = s.play_preview.take() else { return };
    if s.drag_preview.as_ref().is_some_and(|d| std::sync::Arc::ptr_eq(&d.design, &shown.design)) {
        s.drag_preview = None;
    }
    if shown.poses {
        s.pending_poses = None;
    }
}

/// The driven joints (of the `given` joint values) that can move nothing, each with why: what
/// [`cannot_move`] says, or else motion links set every value asked of the joint, from values
/// that are not asked for themselves (a gear's driven side, keyed alone).
pub(in crate::cmd) fn unmoved_joints(t: &Session, sol: &joints::Solution, given: &BTreeSet<(u64, usize)>) -> Vec<UnmovedJoint> {
    let ids: BTreeSet<u64> = given.iter().map(|(id, _)| *id).collect();
    ids.into_iter()
        .filter_map(|id| {
            let j = t.doc.assembly.joints.iter().find(|j| j.id == id);
            let linked = || {
                let j = j?;
                let mut why = None;
                for &(_, i) in given.iter().filter(|(g, _)| *g == id) {
                    let (said, from) = link_sets(t, j, i)?;
                    // The root of the chain drives it, through any links between: G1 turns G3
                    // through G2 when G1 and G3 are keyed and G2 is not.
                    if link_root(t, from).is_none_or(|root| given.contains(&root)) {
                        return None;
                    }
                    why.get_or_insert_with(|| format!("{}'s {said}", j.name));
                }
                why
            };
            let reason = cannot_move(t, sol, id).map(|(reason, _)| reason).or_else(linked)?;
            Some(UnmovedJoint { joint: id, name: j.map(|j| j.name.clone()), reason })
        })
        .collect()
}

/// The value that drives `from` at the top of a chain of motion links: `from` itself when no link
/// sets it, else the source of the link that does, followed upstream. `None` when the links run
/// round in a circle (nothing then drives them from outside).
fn link_root(t: &Session, from: (u64, usize)) -> Option<(u64, usize)> {
    let mut at = from;
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(at) {
            return None;
        }
        let Some(j) = t.doc.assembly.joints.iter().find(|j| j.id == at.0) else { return Some(at) };
        match link_sets(t, j, at.1) {
            Some((_, up)) => at = up,
            None => return Some(at),
        }
    }
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.export";
    let i = study_index(s, p, cmd)?;
    let raw = s.doc.assembly.studies.get(i).cloned().ok_or_else(|| bad(cmd, "study"))?;
    let mut m = if raw.has_model_keys() { raw.clone() } else { resolve_study(s, &raw, cmd)? };
    let samples = match p.get("samples") {
        Some(v) => v.as_f64().filter(|n| n.is_finite() && *n >= 2.0 && *n <= 10_000.0).ok_or_else(|| bad(cmd, "`samples` must be 2…10000"))? as usize,
        None => (raw.steps as usize + 1).min(10_000),
    };
    // On a copy: the design stays as it is.
    let mut t = s.scratch();
    let mut applier = StudyModelApplier::new(&t);
    let mut rows = Vec::new();
    let mut unmoved = Vec::new();
    let mut left_out = false;
    // The first sample a contact or a closed loop held short of the keys, with why, and how many
    // were: a CSV file has no column that says it.
    let mut held: Option<(f64, String)> = None;
    let mut held_samples = 0;
    // The samples that ask a keyed value for more than its limits allow, per (joint, index): how
    // many, and the first. Judged sample by sample, since a configuration or a parameter key
    // changes the keys and the limits partway.
    let mut limited: BTreeMap<(u64, usize), (usize, String)> = BTreeMap::new();
    for k in 0..samples {
        let step = f64::from(raw.steps) * k as f64 / (samples - 1) as f64;
        let rebuilt = applier.apply(&mut t, &raw, step, cmd)?;
        if raw.has_model_keys() && (k == 0 || rebuilt) {
            m = resolve_study(&t, &raw, cmd)?;
        }
        let want = values_at(&t, &m, step, cmd)?;
        for (id, index) in keyed(&m) {
            let Some(joint) = t.doc.assembly.joints.iter().find(|j| j.id == id && !j.suppressed) else { continue };
            let Some(value) = want.iter().find(|(j, _)| *j == id).and_then(|(_, q)| q.get(index)) else { continue };
            let Some(past) = super::limit_warnings::beyond(joint, index, *value) else { continue };
            let said =
                || format!("joint `{}` ({}), the first at step {}: {}", joint.name, past.name, (step * 1000.0).round() / 1000.0, past.phrase());
            limited.entry((id, index)).or_insert_with(|| (0, said())).0 += 1;
        }
        let (r, sol) = drive_with_contact(&mut t, &want, &keyed(&m))?;
        // The keyed joints that can move nothing (a picked face gone, a suppressed joint), as
        // `motion.play` names them: their samples stand still, and the reply says why.
        if k == 0 {
            unmoved = unmoved_joints(&t, &sol, &keyed(&m));
        }
        let r = drive_report(cmd, r)?;
        let why = match (&r.stopped_by_contact, &r.stopped_by_loop) {
            (Some(c), _) => Some(format!("`{}` and `{}` touch", c.a, c.b)),
            (None, Some(l)) => Some(format!("the closed loop of joint `{}` cannot close further", l.joint)),
            (None, None) => None,
        };
        if let Some(why) = why {
            held_samples += 1;
            held.get_or_insert((step, why));
        }
        rows.push(StudySample {
            step,
            stopped_by_contact: r.stopped_by_contact,
            stopped_by_loop: r.stopped_by_loop,
            positions: {
                let (rows, short) = export_positions(&t, samples);
                left_out |= short;
                rows.iter().map(|(n, x)| part_pose(n, x)).collect()
            },
        });
    }
    let mut warnings: Vec<String> = left_out
        .then(|| "the assembly has too many placements to list: further placements of its repeated parts have no row".to_string())
        .into_iter()
        .collect();
    if let Some((step, why)) = held {
        warnings.push(format!(
            "{held_samples} of {samples} samples stop short of the study's keys, the first at step {}: {why}",
            (step * 1000.0).round() / 1000.0
        ));
    }
    warnings.extend(
        limited
            .into_values()
            .map(|(n, said)| format!("{n} of {samples} samples ask for a value beyond the limits of {said}; it is held at the limit")),
    );
    if let Some(path) = str_(p, "path").filter(|x| !x.trim().is_empty() && x.len() < 4096) {
        let count = rows.len();
        let text = if path.to_ascii_lowercase().ends_with(".csv") {
            let mut c = String::from("step,occurrence,x,y,z,xx,xy,xz,yx,yy,yz,zx,zy,zz\n");
            for r in &rows {
                for at in &r.positions {
                    let [o, x, y, z] = [at.pose.origin, at.pose.x, at.pose.y, at.pose.z];
                    // The step as JSON writes it (`0.0`, not `0`), as the file always had it.
                    c += &format!(
                        "{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                        Value::from(r.step),
                        solidcraft_doc::csv::field(&at.occurrence),
                        o[0],
                        o[1],
                        o[2],
                        x[0],
                        x[1],
                        x[2],
                        y[0],
                        y[1],
                        y[2],
                        z[0],
                        z[1],
                        z[2]
                    );
                }
            }
            c
        } else {
            // Through a `Value`, whose keys are sorted, so the file reads as it always did.
            let samples = StudyExport::Samples { study: m.name, steps: m.steps, samples: rows };
            serde_json::to_value(&samples).and_then(|v| serde_json::to_string_pretty(&v)).unwrap_or_default()
        };
        solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
        solidcraft_io::write_atomic(std::path::Path::new(path), text.as_bytes(), false).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        return typed_reply(
            cmd,
            StudyExported { export: StudyExport::Written { path: path.to_string(), samples: count }, unmoved, warnings, param_warnings: Vec::new() },
        );
    }
    typed_reply(
        cmd,
        StudyExported {
            export: StudyExport::Samples { study: m.name, steps: m.steps, samples: rows },
            unmoved,
            warnings,
            param_warnings: Vec::new(),
        },
    )
}

/// Most rows (samples × placements) an export adds placements up to: a few sub-assemblies placed
/// again and again inside each other give many placements. The rows of [`positions`] are always
/// written, past it too.
const MAX_EXPORT_ROWS: usize = if cfg!(test) { 2_000 } else { 1_000_000 };

/// [`positions`], and every other placement of the parts of a sub-assembly placed more than once:
/// each named by its path of occurrences (`Sub:2/Part:1`), as the copies of a flexible occurrence
/// are. [`positions`] has a shared occurrence only where the sub-assembly is placed first. An
/// assembly with more placements than the walk reaches has [`positions`] alone, and the answer
/// says whether that left rows out: it does where a sub-assembly is placed more than once.
/// Placements past [`MAX_EXPORT_ROWS`] are left out, and the answer says so too.
fn export_positions(s: &Session, samples: usize) -> (Vec<(String, Mat)>, bool) {
    let mut all = positions(s);
    if !s.doc.placements_complete() {
        // Rows are missing where a sub-assembly, not a lone part, is placed more than once.
        let holding: BTreeSet<u64> = s.doc.occurrences.iter().map(|o| o.parent).collect();
        let mut placed = BTreeSet::new();
        let short = s.doc.occurrences.iter().any(|o| holding.contains(&o.component) && !placed.insert(o.component));
        return (all, short);
    }
    let occurrences: HashMap<u64, _> = s.doc.occurrences.iter().map(|o| (o.id, o)).collect();
    let posed = s.doc.posed_paths();
    let mut first: HashMap<u64, Vec<u64>> = HashMap::new();
    for (_, path, world) in s.doc.placements() {
        let Some((leaf, above)) = path.split_last() else { continue };
        let Some(occurrence) = occurrences.get(leaf) else { continue };
        // Listed by `positions` already: the first placement, and each flexible copy.
        if first.entry(occurrence.parent).or_insert_with(|| s.doc.first_path(occurrence.parent)).as_slice() == above || posed.contains(&path) {
            continue;
        }
        let names: Vec<&str> = path.iter().filter_map(|id| occurrences.get(id).map(|o| o.name.as_str())).collect();
        if all.len().saturating_add(1).saturating_mul(samples) > MAX_EXPORT_ROWS {
            return (all, true);
        }
        all.push((names.join("/"), world));
    }
    (all, false)
}

/// Most samples of a motion trace: each is a solve, and a kept trace keeps every one as a fit
/// point of its spline.
const MAX_TRACE: usize = solidcraft_sketch::MAX_FIT_POINTS;

/// The joint values a trace drives to at sample `k` of `n`, applying any study config or
/// parameter keyframes along the scratch session.
type Plan = Box<dyn FnMut(&mut Session, usize, usize) -> Result<Vec<(u64, Vec<f64>)>>>;

/// The point `p` names (`occurrence` and `point`): the occurrence path placing it and the point
/// in that placement's frame. The occurrence is an occurrence path through nested sub-assemblies
/// (one instance of each), or an occurrence at its first placement (none: the root). The point
/// is a world point where the parts are placed (moves only shown are left out).
fn traced_point(s: &Session, p: &Value, cmd: &str) -> Result<(Vec<u64>, Vec3)> {
    let path: Vec<u64> = match p.get("occurrence") {
        Some(Value::Array(ids)) if ids.len() <= 64 => {
            ids.iter().map(|v| v.as_u64().ok_or_else(|| bad(cmd, "an occurrence path lists occurrence ids"))).collect::<Result<_>>()?
        }
        Some(Value::Array(_)) => return Err(bad(cmd, "an occurrence path has at most 64 ids")),
        v => {
            let occ = occurrence_id(s, v, cmd)?;
            match s.doc.occurrences.iter().find(|o| o.id == occ) {
                Some(o) => s.doc.first_path(o.parent).into_iter().chain([o.id]).collect(),
                None => Vec::new(),
            }
        }
    };
    let at = p.get("point").and_then(vec3).filter(|v| v.len() < 1e7).ok_or_else(|| bad(cmd, "`point` must be [x, y, z], a world point"))?;
    let mut t = s.scratch();
    t.clear_pending_moves();
    let local = solidcraft_doc::mat_inverse(&path_world(&t, &path, cmd)?)
        .map(|m| solidcraft_doc::apply_point(&m, at))
        .ok_or_else(|| bad(cmd, "the occurrence's placement is not invertible"))?;
    Ok((path, local))
}

/// The world placement of an occurrence path (empty: the root).
fn path_world(t: &Session, path: &[u64], cmd: &str) -> Result<Mat> {
    if path.is_empty() { Ok(solidcraft_doc::IDENTITY) } else { t.occurrence_placement(path).map(|o| o.world).map_err(|e| bad(cmd, e.to_string())) }
}

/// Where a point of an occurrence goes as a study plays or a joint is driven: its world
/// positions, sampled on a copy (the design is not changed). Each sample is driven from the one
/// before, so closed loops follow on their branch and contact sets stop them; the trace ends at
/// the sample where the motion stops short. Returns the points and the answer without them.
fn sample_trace(s: &Session, p: &Value, cmd: &str) -> Result<(Vec<Vec3>, TraceRun)> {
    let (path, local) = traced_point(s, p, cmd)?;
    let mut t = s.scratch();
    // Traced from where the parts are placed: moves only shown (an exploded view, a move not
    // captured yet) are not where the joints are solved.
    t.clear_pending_moves();
    let world = |t: &Session| path_world(t, &path, cmd);
    let (default, given, mut plan) = motion_plan(s, p, cmd)?;
    let n = sample_count(p, default.min(MAX_TRACE), MAX_TRACE, cmd)?;
    let mut points = Vec::new();
    let mut stop = (None, Value::Null, Value::Null);
    let mut unmoved = Vec::new();
    for k in 0..n {
        if s.stop.is_stopped() {
            return Err(EngineError::Other("the motion trace was stopped".into()));
        }
        let want = plan(&mut t, k, n)?;
        let (r, sol) = drive_with_contact(&mut t, &want, &given)?;
        // The driven joints that can move nothing (a picked face gone, suppressed), as
        // `motion.play` names them: said below when the point stands still all the way.
        if k == 0 {
            unmoved = unmoved_joints(&t, &sol, &given);
        }
        points.push(solidcraft_doc::apply_point(&world(&t)?, local));
        if r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object() {
            stop = (Some(k), r["stopped_by_loop"].clone(), r["stopped_by_contact"].clone());
            break;
        }
    }
    let name = s.doc.occurrences.iter().find(|o| Some(&o.id) == path.last()).map_or_else(|| "root".to_string(), |o| o.name.clone());
    let stopped_by_loop = serde_json::from_value(stop.1).map_err(|e| bad(cmd, e.to_string()))?;
    let stopped_by_contact = serde_json::from_value(stop.2).map_err(|e| bad(cmd, e.to_string()))?;
    // A point that moves was moved by some joint: the trace says nothing of the others.
    if points.first().is_some_and(|a| points.iter().any(|b| a.dist(*b) >= 1e-6)) {
        unmoved.clear();
    }
    let run = TraceRun { occurrence: name, samples: points.len(), stopped_at: stop.0, stopped_by_loop, stopped_by_contact, unmoved };
    Ok((points, run))
}

/// `samples`, 2…`max`, or `default` without it.
fn sample_count(p: &Value, default: usize, max: usize, cmd: &str) -> Result<usize> {
    match p.get("samples") {
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 2.0 && *n <= max as f64)
            .map(|n| n.round() as usize)
            .ok_or_else(|| bad(cmd, format!("`samples` must be 2…{max}"))),
        None => Ok(default.max(2)),
    }
}

/// The motion a trace or an animation samples: a study played from start to end, or one joint
/// value driven from `from` to `to`. Returns the default sample count (the study's steps + 1, or
/// 100), the values driven and what they are at sample `k` of `n`.
fn motion_plan(s: &Session, p: &Value, cmd: &str) -> Result<(usize, BTreeSet<(u64, usize)>, Plan)> {
    Ok(match (p.get("study"), p.get("joint")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `study` or `joint`, not both")),
        (Some(_), None) => {
            let raw = s.doc.assembly.studies.get(study_index(s, p, cmd)?).cloned().ok_or_else(|| bad(cmd, "study"))?;
            let mut m = if raw.has_model_keys() { raw.clone() } else { resolve_study(s, &raw, cmd)? };
            let n = (raw.steps as usize).saturating_add(1);
            let given = keyed(&m);
            let mut applier = StudyModelApplier::new(s);
            let cmd_name = cmd.to_string();
            (
                n,
                given,
                Box::new(move |t, k, n| {
                    let step = f64::from(raw.steps) * k as f64 / (n - 1) as f64;
                    if k == 0 {
                        applier.reset();
                    }
                    let rebuilt = applier.apply(t, &raw, step, &cmd_name)?;
                    if raw.has_model_keys() && (k == 0 || rebuilt) {
                        m = resolve_study(t, &raw, &cmd_name)?;
                    }
                    values_at(t, &m, step, &cmd_name)
                }),
            )
        }
        (None, Some(j)) => {
            let id = joint_id(s, Some(j), cmd)?;
            let kind = s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.kind).ok_or_else(|| bad(cmd, "joint"))?;
            let dofs = kind.dofs().len();
            if dofs == 0 {
                return Err(bad(cmd, "a rigid joint does not move"));
            }
            let index = match p.get("index") {
                None => 0,
                Some(v) => v
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .filter(|i| *i < dofs)
                    .ok_or_else(|| bad(cmd, format!("`index` must be below {dofs}, the joint's value count")))?,
            };
            let end = |key: &str| match p.get(key) {
                Some(v) => value(s, v, kind.is_angle(index), cmd),
                None => Err(bad(cmd, format!("give `from` and `to`: the joint's values the motion runs between (no `{key}`)"))),
            };
            let (from, to) = (end("from")?, end("to")?);
            let plan: Plan = Box::new(move |t, k, n| {
                let mut q = t.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.values.clone()).unwrap_or_default();
                q.resize(q.len().max(dofs), 0.0);
                if let Some(x) = q.get_mut(index) {
                    *x = from + (to - from) * k as f64 / (n - 1) as f64;
                }
                Ok(vec![(id, q)])
            });
            (100, BTreeSet::from([(id, index)]), plan)
        }
        (None, None) => return Err(bad(cmd, "give a `study`, or a `joint` with `from` and `to`")),
    })
}

fn trace(s: &mut Session, p: &Value) -> Result<Value> {
    let (points, run) = sample_trace(s, p, "motion.trace")?;
    let points = points.iter().map(|v| [v.x, v.y, v.z]).collect();
    typed_reply("motion.trace", MotionTraced { run, points, param_warnings: Vec::new() })
}

/// The trace as a 3D sketch spline, in one undo step: a new sketch of the root component (the
/// world, which no joint moves) with 3D Sketch on and the spline through the trace's points.
fn keep_trace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.trace.keep";
    let source = if bool_(p, "auto_update") != Some(false) { Some(associative::source(s, p, cmd)?) } else { None };
    let (mut points, run) = sample_trace(s, p, cmd)?;
    finish_trace(&mut points);
    if points.len() < 2 {
        // Why, when a driven joint can move nothing, as Motion Trace says it.
        let why = run.unmoved.first().map(|u| format!(" ({}: {})", u.name.as_deref().unwrap_or("a joint"), u.reason)).unwrap_or_default();
        return Err(bad(cmd, format!("the point does not move{why}: there is no trace to keep")));
    }
    keep_sampled_trace(s, p, cmd, points, run, source)
}

fn finish_trace(points: &mut Vec<Vec3>) {
    // Where the motion stood still (at a limit or a stop), one fit point.
    points.dedup_by(|a, b| a.dist(*b) < 1e-6);
    // A full cycle comes back to where it started (to the loop solver's tolerance): the spline
    // closes there, smoothly, through the start itself (and a sample that would double it goes).
    if points.len() > 3
        && let (Some(&first), Some(&last)) = (points.first(), points.last())
        && first.dist(last) < 1e-4
    {
        points.pop();
        if points.last().is_some_and(|p| p.dist(first) < 1e-6) {
            points.pop();
        }
        points.push(first);
    }
}

fn keep_sampled_trace(
    s: &mut Session,
    p: &Value,
    cmd: &str,
    points: Vec<Vec3>,
    run: TraceRun,
    source: Option<solidcraft_doc::motion::MotionTrace>,
) -> Result<Value> {
    let name = match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => (1..=s.doc.features.len() + 1).map(|k| format!("Motion Trace{k}")).find(|n| s.doc.find_feature(n).is_none()).unwrap_or_default(),
    };
    let pts: Vec<Value> = points.iter().map(|v| json!([v.x, v.y, v.z])).collect();
    // Made in the root, whatever is being edited, which is then as it was (also on an error).
    let before = (s.active_sketch, s.sketching_view, s.active_component, s.active_occurrence_path.take());
    s.active_component = 0;
    let made = (|| {
        let run = |s: &mut Session, id: &str, q: Value| super::find_command(id).ok_or_else(|| bad(cmd, id.to_string()))?.run_nested_continuing(s, &q);
        let made = run(s, "sketch.create", json!({"plane": "XY", "project_edges": false, "name": name}))?;
        let sketch = made.get("sketch").cloned().unwrap_or(Value::Null);
        run(s, "sketch.options", json!({"sketch": sketch, "sketch_3d": true}))?;
        let spline = run(s, "sketch.spline3d", json!({"sketch": sketch, "points": pts}))?;
        Ok::<_, EngineError>((made, spline))
    })();
    (s.active_sketch, s.sketching_view, s.active_component, s.active_occurrence_path) = before;
    s.revision += 1;
    let (made, spline) = made?;
    let sketch = made.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "trace sketch is missing"))?;
    let name = made.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    let curves: Vec<String> =
        spline.get("curves").and_then(Value::as_array).map(|c| c.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if let Some(mut source) = source {
        source.sketch = sketch;
        source.wire = curves.first().cloned().ok_or_else(|| bad(cmd, "trace curve is missing"))?;
        associative::remember(s, &source);
        s.doc_mut().assembly.traces.push(source);
    }
    typed_reply(cmd, MotionTraceKept { run, sketch, name, curves, points: points.len(), param_warnings: Vec::new() })
}

fn list_studies(s: &mut Session, _p: &Value) -> Result<Value> {
    let studies = s.doc.assembly.studies.iter().map(|m| study_info(s, m)).collect();
    typed_reply("motion.list", MotionStudies { studies, traces: associative::list(s), param_warnings: Vec::new() })
}

/// A study as `motion.list` gives it: key values in the units `motion.study` takes — degrees
/// for angles, mm for distances, like `joint.list`'s values — each key with its joint's name,
/// so a listed study can be fed back to `motion.study` unchanged.
fn study_info(s: &Session, m: &MotionStudy) -> MotionStudyInfo {
    let params = joints::Params::new(&s.doc);
    let mut errors = solidcraft_doc::motion::study_curve_errors_keyed(&s.doc, m);
    let keys = m
        .keys
        .iter()
        .map(|k| {
            let joint = s.doc.assembly.joints.iter().find(|j| j.id == k.joint);
            let angle = joint.is_some_and(|j| j.kind.is_angle(k.index));
            let (pts, key_errors) = solidcraft_doc::motion::expressed_key_points_lenient(&params, &m.name, k, joint);
            errors.extend(key_errors);
            let expressions = if k.has_exprs() { (0..pts.len()).map(|i| k.expr(i).map(str::to_string)).collect() } else { Vec::new() };
            let segs = pts.len().saturating_sub(1);
            let easings = if k.has_non_linear_easings() { (0..segs).map(|i| k.easing(i)).collect() } else { Vec::new() };
            let curves = if k.has_curves() { (0..segs).map(|i| k.curve(i).map(str::to_string)).collect() } else { Vec::new() };
            MotionStudyKeyInfo {
                joint: k.joint,
                joint_name: joint.map(|j| j.name.clone()).unwrap_or_else(|| k.joint.to_string()),
                index: k.index,
                unit: if angle { "deg" } else { "mm" }.into(),
                points: pts.into_iter().map(|(step, v)| [step, if angle { v.to_degrees() } else { v }]).collect(),
                expressions,
                easings,
                curves,
            }
        })
        .collect();
    for c in &m.configs {
        if s.doc.configs.row(solidcraft_doc::config::RowKey::Name(&c.config)).is_none() {
            errors.push(format!("motion study {}: missing configuration `{}`", m.name, c.config));
        }
    }
    let check_steps: BTreeSet<u32> = m.configs.iter().map(|c| c.step).chain(m.params.iter().map(|p| p.step)).collect();
    for st in check_steps {
        let mut trial = s.doc.as_ref().clone();
        if let Some(cfg) = m.active_config_at(f64::from(st))
            && trial.configs.row(solidcraft_doc::config::RowKey::Name(cfg)).is_some()
            && let Err(err) = trial.apply_configuration(solidcraft_doc::config::RowKey::Name(cfg))
        {
            errors.push(format!("motion study {}: step {st}: {err}", m.name));
            continue;
        }
        let active = m.active_params_at(f64::from(st));
        if !active.is_empty()
            && let Err(err) = trial.change_params_atomic(&active)
        {
            errors.push(format!("motion study {}: step {st}: {err}", m.name));
        }
    }
    let configs = m.configs.iter().map(|c| StudyConfigKeyInfo { step: c.step, config: c.config.clone() }).collect();
    let params = m.params.iter().map(|p| StudyParamKeyInfo { step: p.step, name: p.name.clone(), value: p.value.clone() }).collect();
    MotionStudyInfo { id: m.id, name: m.name.clone(), steps: m.steps, keys, configs, params, errors }
}

fn delete_study(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "motion.delete";
    let i = study_index(s, p, cmd)?;
    let m = s.doc_mut().assembly.studies.remove(i);
    typed_reply(cmd, MotionStudyDeleted { deleted: m.name, param_warnings: Vec::new() })
}

// ---- Exploded views ----

/// Why Exploded View is greyed out: it pulls components apart, so a design of plain bodies, or
/// with a single component, has nothing to separate (#9142).
const EXPLODE_NEEDS_COMPONENTS: &str =
    "Exploded View pulls components apart, so the design needs two or more of them (New Component, Insert Design or Create Components from Bodies)";
const MAX_EXPLODE_TRANSLATION: f64 = 1e7;

/// Exploded View is offered once the design has two or more occurrences to move apart (#9142).
fn has_parts_to_explode(s: &Session) -> std::result::Result<(), String> {
    if s.doc.occurrences.len() >= 2 { Ok(()) } else { Err(EXPLODE_NEEDS_COMPONENTS.into()) }
}

fn view_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let key = match p.get("view") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, "`view` must be an id or a name")),
    };
    let numeric = p.get("view").is_some_and(Value::is_number);
    unique_reference(
        cmd,
        "exploded view",
        &key,
        s.doc.assembly.exploded.iter().enumerate().filter(|(_, e)| e.id.to_string() == key || (!numeric && e.name == key)).map(|(i, e)| (e.id, i)),
    )?
    .ok_or_else(|| bad(cmd, format!("no exploded view `{key}`")))
}

/// World centres of the first occupied sibling groups, looking inside a single enclosing
/// occurrence if all the bodies are in that occurrence.
fn centres(s: &Session) -> Vec<(u64, Vec3)> {
    let bodies: Vec<_> = placed(s)
        .into_iter()
        .filter_map(|(path, body)| {
            let bounds = body.exact_bounds().ok()?;
            (!path.is_empty() && !bounds.is_empty()).then_some((path, bounds))
        })
        .collect();
    let Some((first, _)) = bodies.first() else { return Vec::new() };
    let depth = first.iter().enumerate().take_while(|(i, id)| bodies.iter().all(|(path, _)| path.get(*i) == Some(*id))).count();
    let mut groups = BTreeMap::<u64, Aabb3>::new();
    for (path, bounds) in bodies {
        if let Some(id) = path.get(depth) {
            let group = groups.entry(*id).or_insert(Aabb3::EMPTY);
            *group = group.union(&bounds);
        }
    }
    s.doc.occurrences.iter().filter_map(|o| groups.get(&o.id).map(|bounds| (o.id, bounds.center()))).collect()
}

/// The unit moves for an automatic exploded view, prepared once for an interactive preview.
#[derive(Clone, Debug)]
pub struct AutomaticExplode {
    moves: Vec<(u64, Mat, Vec3)>,
}

impl Session {
    /// Prepare the same view that OK will create. Keep the temporary document and the command's
    /// model refresh out of subsequent slider updates.
    pub fn prepare_automatic_explode(&self) -> Result<AutomaticExplode> {
        let mut scratch = self.scratch();
        let created = scratch.execute("explode.create", &json!({}))?;
        let index = view_index(&scratch, &created, "explode.show")?;
        let view = scratch.doc.assembly.exploded.get(index).ok_or_else(|| bad("explode.show", "view"))?;
        let moves = explode_moves_with_limit(&scratch, view, f64::INFINITY);
        Ok(AutomaticExplode { moves })
    }
}

impl AutomaticExplode {
    /// The preview placements at `scale`. Apply the translation limit at the scaled distance,
    /// just as `explode.show` does when called on a view created at that scale.
    pub fn placements(&self, scale: f64) -> Result<BTreeMap<u64, Mat>> {
        let scale = explode_scale(Some(scale))?;
        let scaled = self.moves.iter().map(|(o, m, t)| (*o, *m, *t * scale)).filter(|(_, _, t)| t.len() < MAX_EXPLODE_TRANSLATION);
        let moves = placements_at(scaled, 1.0);
        if !moves.values().all(solidcraft_doc::is_placement) {
            return Err(bad("explode.show", "exploded view moves an occurrence out of range"));
        }
        Ok(moves)
    }
}

fn explode_scale(scale: Option<f64>) -> Result<f64> {
    scale.filter(|x| x.is_finite() && x.abs() <= 100.0).ok_or_else(|| bad("explode.create", "`scale` must be a number up to 100"))
}

fn explode_create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "explode.create";
    let given = given_name(p, cmd)?;
    let moves: Vec<(u64, Vec3)> = match p.get("moves") {
        Some(Value::Array(list)) => {
            if list.len() > MAX_ITEMS {
                return Err(bad(cmd, "too many moves"));
            }
            list.iter()
                .map(|m| {
                    let o = occurrence_id(s, m.get("occurrence"), cmd)?;
                    let t = m
                        .get("translate")
                        .and_then(move3)
                        .filter(|v| v.len() < MAX_EXPLODE_TRANSLATION)
                        .ok_or_else(|| bad(cmd, "each move needs `translate`: [x, y, z]"))?;
                    Ok((o, t))
                })
                .collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(cmd, "`moves` must be a list")),
        None => {
            let scale = match p.get("scale") {
                Some(v) => explode_scale(v.as_f64())?,
                None => 1.0,
            };
            let c = centres(s);
            if c.len() < 2 {
                return Err(bad(cmd, "an automatic exploded view needs at least two occupied sibling groups to separate"));
            }
            let mid = c.iter().fold(Vec3::ZERO, |a, (_, p)| a + *p) * (1.0 / c.len() as f64);
            c.iter().map(|(o, p)| (*o, (*p - mid) * scale)).collect()
        }
    };
    if s.doc.assembly.exploded.len() >= MAX_ITEMS {
        return Err(bad(cmd, "too many exploded views"));
    }
    let id = s.doc_mut().allocate_id()?;
    let name = given.unwrap_or_else(|| free_name("Exploded View", s.doc.assembly.exploded.iter().map(|v| v.name.as_str())));
    s.doc_mut().assembly.exploded.push(ExplodedView { id, name: name.clone(), moves: moves.clone() });
    let moves = moves.iter().map(ExplodeMoveInfo::from).collect();
    typed_reply(cmd, ExplodeCreated { view: id, name, moves, param_warnings: Vec::new() })
}

fn explode_show(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "explode.show";
    if p.get("view").is_none_or(|v| v.is_null() || v.as_str().is_some_and(|x| x.eq_ignore_ascii_case("none"))) {
        // Only the view's placements go: moves not captured yet are the user's.
        let own = s.uncaptured_moves().into_owned();
        s.pending_move_records.retain(|r| own.contains_key(&r.occurrence));
        s.pending_moves = own;
        s.exploded.clear();
        s.revision += 1;
        return typed_reply(cmd, ExplodeShown { view: None, name: None, param_warnings: Vec::new() });
    }
    let i = view_index(s, p, cmd)?;
    let v = s.doc.assembly.exploded.get(i).cloned().ok_or_else(|| bad(cmd, "view"))?;
    let moves = exploded_at(&explode_moves(s, &v), 1.0);
    if !moves.values().all(solidcraft_doc::is_placement) {
        return Err(bad(cmd, format!("exploded view `{}` moves an occurrence out of range", v.name)));
    }
    // A move not captured yet stays beside the view. The view can't be shown over one: its
    // placement would take the move's place, and nothing would bring the move back.
    // What a view put there is what `exploded` says, not what a saved view's numbers match.
    let mut own = s.uncaptured_moves().into_owned();
    let over: Vec<&str> =
        s.doc.occurrences.iter().filter(|o| moves.contains_key(&o.id) && own.contains_key(&o.id)).map(|o| o.name.as_str()).collect();
    if !over.is_empty() {
        let over = over.join(", ");
        let why = format!(
            "{over} moved and not captured yet; component.capture_position keeps the move and component.revert_position puts it back, then show the view"
        );
        return Err(bad(cmd, why));
    }
    s.pending_move_records.retain(|r| own.contains_key(&r.occurrence));
    // Shown only: `exploded` marks these as the view's, so the design's placements leave them out.
    s.exploded.clone_from(&moves);
    s.exploded_view = Some(v.id);
    own.extend(moves);
    s.pending_moves = own;
    s.revision += 1;
    typed_reply(cmd, ExplodeShown { view: Some(v.id), name: Some(v.name), param_warnings: Vec::new() })
}

/// Whether the pending moves are an exploded view shown (`explode.show`), which places the
/// occurrences only while it is shown: not a move to capture or save (#9736).
pub(crate) fn shows_exploded_view(s: &Session) -> bool {
    pending_exploded_view(s).is_some()
}

/// The exploded view the pending moves show ([`shows_exploded_view`]).
fn pending_exploded_view(s: &Session) -> Option<&solidcraft_doc::motion::ExplodedView> {
    s.doc.assembly.exploded.iter().find(|v| exploded_at(&explode_moves(s, v), 1.0) == s.pending_moves)
}

/// The exploded view that places occurrence `id` where it is shown, to name it: the one shown
/// whole, else one whose placement of `id` is the pending one (another occurrence moved since).
pub(crate) fn exploded_view_placing(s: &Session, id: u64) -> Option<&solidcraft_doc::motion::ExplodedView> {
    let pending = s.pending_moves.get(&id)?;
    pending_exploded_view(s).or_else(|| s.doc.assembly.exploded.iter().find(|v| exploded_at(&explode_moves(s, v), 1.0).get(&id) == Some(pending)))
}

/// What exploded view `v` moves: (occurrence, its placement, the translation the view adds). Moves
/// of occurrences no longer in the design, not finite, or under a parent placed by a singular
/// matrix (a hostile design file), are left out;
/// a later move of one occurrence replaces an earlier one.
///
/// The view stores world translations, and an occurrence's placement is relative to its parent
/// component, so each translation is turned into the parent's frame: a part inside a turned
/// component moves the way the view gives, not along the component's axes (#13939). A component
/// placed more than once shares its parts' placements, so there a part moves the way given in
/// the component's first placement ([`solidcraft_doc::joints::occurrence_world`]).
pub(crate) fn explode_moves(s: &Session, v: &ExplodedView) -> Vec<(u64, Mat, Vec3)> {
    explode_moves_with_limit(s, v, MAX_EXPLODE_TRANSLATION)
}

fn explode_moves_with_limit(s: &Session, v: &ExplodedView, limit: f64) -> Vec<(u64, Mat, Vec3)> {
    let placed: std::collections::BTreeMap<u64, _> = s.doc.occurrences.iter().map(|o| (o.id, o)).collect();
    v.moves
        .iter()
        .filter(|(_, t)| t.len() < limit)
        .filter_map(|(o, t)| {
            let occurrence = *placed.get(o)?;
            let parent = occurrence.parent;
            // Where the world shows it: a part of a flexible occurrence of a linked subassembly
            // stands in that occurrence's pose, not as the design was saved.
            let mut path = s.doc.first_path(parent);
            path.push(occurrence.id);
            let transform = s.doc.posed_local(&path, occurrence);
            let Some(frame) = (parent != 0).then(|| s.doc.occurrence_of(parent)).flatten() else {
                return Some((*o, transform, *t));
            };
            let to_parent = solidcraft_doc::mat_inverse(&solidcraft_doc::joints::occurrence_world(&s.doc, frame.id))?;
            Some((*o, transform, solidcraft_doc::apply_vector(&to_parent, *t)))
        })
        .collect()
}

/// The pending moves that show `moves` `amount` of the way out: 0 assembled, 1 exploded.
pub(crate) fn exploded_at(moves: &[(u64, Mat, Vec3)], amount: f64) -> std::collections::BTreeMap<u64, Mat> {
    placements_at(moves.iter().copied(), amount)
}

fn placements_at(moves: impl Iterator<Item = (u64, Mat, Vec3)>, amount: f64) -> BTreeMap<u64, Mat> {
    let mut out = std::collections::BTreeMap::new();
    for (o, mut m, t) in moves {
        if let Some(r) = m.get_mut(3) {
            r[0] += t.x * amount;
            r[1] += t.y * amount;
            r[2] += t.z * amount;
        }
        out.insert(o, m);
    }
    out
}

fn explode_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let views = s.doc.assembly.exploded.iter().map(ExplodedViewInfo::from).collect();
    typed_reply("explode.list", ExplodeViews { views, shown: shown_exploded_view(s), param_warnings: Vec::new() })
}

/// The exploded view shown now, by id, while the placements it put there are still pending
/// (moves of the user's beside them don't matter). Of views that move the same way it is the one
/// `explode.show` showed last. None once the assembled placement is back, the view was deleted
/// (its placements stay shown) or a part it moved was moved since. Undo can bring back another
/// view's placements: then it is the first view they match.
pub fn shown_exploded_view(s: &Session) -> Option<u64> {
    if s.exploded.is_empty() || s.exploded.iter().any(|(id, m)| s.pending_moves.get(id) != Some(m)) {
        return None;
    }
    let views = &s.doc.assembly.exploded;
    let shows = |v: &&ExplodedView| exploded_at(&explode_moves(s, v), 1.0) == s.exploded;
    let last = match s.exploded_view {
        Some(id) => Some(views.iter().find(|v| v.id == id)?),
        None => None,
    };
    last.filter(shows).or_else(|| views.iter().find(shows)).map(|v| v.id)
}
fn explode_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let i = view_index(s, p, "explode.delete")?;
    let v = s.doc_mut().assembly.exploded.remove(i);
    typed_reply("explode.delete", ExplodeDeleted { deleted: v.name, param_warnings: Vec::new() })
}

/// World position of a point of an occurrence (tests).
#[cfg(test)]
pub fn world_point(s: &Session, occurrence: u64, p: Vec3) -> Vec3 {
    solidcraft_doc::apply_point(&joints::occurrence_world(&s.doc, occurrence), p)
}

#[cfg(test)]
thread_local!(static DEPTH_QUERIES: Cell<usize> = const { Cell::new(0) });

#[cfg(test)]
#[path = "harness_tests.rs"]
mod harness_tests;

#[cfg(test)]
#[path = "motion_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "motion_collide_tests.rs"]
mod collide_tests;
