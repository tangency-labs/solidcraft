//! Joints between occurrences (`solidcraft_doc::joints`): Joint Origin, Joint, As-built Joint,
//! Rigid Group, Drive Joints, Motion Link, limits, and Interference. Every change re-solves the
//! joint graph and moves the occurrences it places; the session re-solves after any edit too,
//! so joints follow the geometry their origins snap to.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::expr::{self, Kind};
use solidcraft_doc::joints::cam::{self, Cam, CamProfile, Follower};
use solidcraft_doc::joints::{self, Coupling, Joint, JointDynamics, JointExprs, JointKind, JointOrigin, MotionLink, NamedOrigin, Size, Snap, XRef};
use solidcraft_doc::{Document, ModelState};
use solidcraft_geom::Aabb3;

use super::CommandSpec;
use super::motion::FrameChecks;
use crate::params::{bad, bool_, direction3, num, num_any, str_, unique_reference, vec3};
use crate::schema::joints::{
    AsBuiltJointParams, BudgetStop, CamLift, CamParams, CamResult, ConflictJoint, ConflictOccurrence, ConflictOrigin, ContactStop, CouplingResult,
    CreateJointParams, DeleteJointParams, DeleteJointResult, DriveJointParams, DriveJointResult, EditJointResult, ExpressionStop, FloatingChain,
    FollowedValue, GearParams, HeldValue, InspectJointParams, InspectJointResult, JointAddedResult, JointDeleted, JointFrame, JointLimitsParams,
    JointProblem, LimitSide, LimitStop, LinkInfo, ListJointsParams, ListJointsResult, ListedJoint, ListedOrigin, ListedRigidGroup, LoopStop,
    MakeJointOriginParams, MakeJointOriginResult, MotionLinkParams, MotionLinkResult, NamedValue, OccurrenceDof, Omitted, RackPinionParams,
    ReachLoopStop, ReachParams, ReachResult, ReachedJoint, RigidGroupParams, RigidGroupResult, ScrewParams, SolveJointsParams, SolveReport,
    SolveResult, ValueUnit,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const EDIT_CONTRACT: TypedContract<crate::schema::joints::EditJointParams> = TypedContract::new();
const CREATE_CONTRACT: TypedContract<CreateJointParams> = TypedContract::new();
const AS_BUILT_CONTRACT: TypedContract<AsBuiltJointParams> = TypedContract::new();
const DRIVE_CONTRACT: TypedContract<DriveJointParams> = TypedContract::new();
const LIMITS_CONTRACT: TypedContract<JointLimitsParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<DeleteJointParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListJointsParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<InspectJointParams> = TypedContract::new();
const SOLVE_CONTRACT: TypedContract<SolveJointsParams> = TypedContract::new();
const ORIGIN_CONTRACT: TypedContract<MakeJointOriginParams> = TypedContract::new();
const RIGID_GROUP_CONTRACT: TypedContract<RigidGroupParams> = TypedContract::new();
const REACH_CONTRACT: TypedContract<ReachParams> = TypedContract::new();
const MOTION_LINK_CONTRACT: TypedContract<MotionLinkParams> = TypedContract::new();
const GEAR_CONTRACT: TypedContract<GearParams> = TypedContract::new();
const RACK_PINION_CONTRACT: TypedContract<RackPinionParams> = TypedContract::new();
const SCREW_CONTRACT: TypedContract<ScrewParams> = TypedContract::new();
const CAM_CONTRACT: TypedContract<CamParams> = TypedContract::new();

#[path = "joints_drive_kept.rs"]
mod drive_kept;
#[path = "joints_filter.rs"]
pub(crate) mod filter;
#[path = "joints_inspect.rs"]
mod inspect;

#[path = "assembly_constraint.rs"]
pub(crate) mod constraint;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("joint.origin", "Joint Origin", crate::checked!("joint.origin", joint_origin)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("joint_origin")
        .contract(&ORIGIN_CONTRACT)
        .output(output_schema_for::<MakeJointOriginResult>)
        .params(
        "name?, export_frame?: bool (robot exports write it as a frame of its own), occurrence?: id|name (default: from `body`, from the pick, or the named face's or sketch's component), path?: [occurrence ids from the root] (the placement picked on, ending at the occurrence: a part in a sub-assembly placed more than once is then on that copy; default: the occurrence's first placement, or with no occurrence the placement of `body` or nearest the pick), face: [x,y,z] | \"<name>\" (centre of a planar face, or a round end of a round face) | circle: [x,y,z] | \"<name>\" (centre of a round end: a point on its wall or rim, the end's centre, or the round face's name as model.faces lists it) | edge: [x,y,z] (a point on an edge of a planar face: the edge's middle, z out of the face, y into it; on?: [x,y,z] a point on the face (default: the larger planar face beside the edge); corner?: [x,y,z] near one end: the corner there, x and y along its two edges into the face; found again by name, so it follows the face as it changes size; z?: [x,y,z] the frame's z instead of the face's normal, along the edge when it runs that way, x chosen from z: an edge or corner picked as it is, kept as a point where it can't be found by name) | faces: [[x,y,z],[x,y,z]] (two parallel planar faces of this part, one point on each: the plane midway between them, kept by the faces' names; optional snap?: a joint origin reference on the same occurrence whose resolved point is projected onto that midplane, e.g. a hole circle, face, edge, sketch point or named origin) | point: [x,y,z], z?: [x,y,z] (fixed in the part unless slot_faces names a slot opening, so give a hole as circle), slot_faces?: [rim, wall, wall] (the names of one opening and its two round walls, to follow the middle of a straight slot) | sketch: id|name, point: \"<point id or curve.center>\" | curve: \"<circle/arc/ellipse id>\" (a solved sketch point, z along the sketch's normal, re-resolved on every solve so it follows parameter changes) | plane: \"XY\"|\"XZ\"|\"YZ\"|\"o:<ids>/origin/<item>\"|\"<name>\" | axis: \"X\"|\"Y\"|\"Z\"|\"o:<ids>/origin/<item>\"|\"<name>\"; a circle's z?: [x,y,z] (the way out of the round edge, picked at its centre or on its rim or wall: its end by name when that is the frame it shows, else a point at its centre); body?: the body the origin is on, by its name as model.bodies lists it (a copy's name says which copy; its own name, its placement nearest the pick; with occurrence or path, a body of that placement), and the body a face name is on; end?: \"<name>\" (a circle's end: the face across its rim there; default the end nearer the pick); x?: [x,y,z] (a direction, world) | \"<face name>\" | {face: [x,y,z]} (the frame's x: a direction, a plane's normal, or the way to another hole's axis; keeps a round origin's turn; a point's x is a direction, laid square to its z, default: chosen from z alone). Faces and sketch points are kept by identity: the origin follows its face, circle or sketch point when the design changes; warnings?: [string] (a face point on the border between faces: the face taken and the others there)",
    ),
    CommandSpec::new("joint.origin_frame", "Export Origin as Frame", crate::checked!("joint.origin_frame", origin_frame))
        .icon("joint_origin")
        .contract(&ORIGIN_FRAME_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::joints::OriginFrameResult>)
        .params("origin: a named joint origin; frame: bool: robot exports write it as a frame of its own (a tool tip, a sensor mount)"),
    CommandSpec::new("joint.create", "Joint", crate::checked!("joint.create", joint)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("joint")
        .key("J")
        .contract(&CREATE_CONTRACT)
        .output(output_schema_for::<JointAddedResult>)
        .params(
        "type: rigid|revolute|slider|cylindrical|pin_slot|planar|ball, or a relation: parallel|perpendicular|angle|point_on_plane|point_on_line|line_on_plane \
         (ties only some directions or points, made where the parts are; several between two parts add up); a, b: joint origins ({occurrence, face|circle|edge|point: [x,y,z] in world, faces: [[x,y,z],[x,y,z]] (two parallel planar faces of one part: the plane midway between them, with optional snap?: a reference on the same occurrence projected onto that midplane), or face|circle: \"<face name>\", sketch: id|name with point|curve, plane: \"XY\"|\"o:<ids>/origin/<item>\"|\"<name>\", axis: \"Z\"|\"o:<ids>/origin/<item>\"|\"<name>\"; z? for a point, end?, x? as joint.origin; for a screw or a pin in a hole give circle on both, which follows the hole; a point stays fixed in its part unless slot_faces names a slot opening, and an edge on a round edge is on the rim} | origin name); \
         values?: [angles in deg or expressions, distances]; limits?: [[min, max] | null…]; flip?: bool (default false: the origins are mated, \
         b's z against a's as two faces meet - two plane or axis datums mate aligned, each part keeping its side of the datum, and flip mates them; \
         true: b's z along a's, so two origins given at one point with the same z and x stay as they are; \
         a point origin without x takes its x from z, so give x on both, or use joint.as_built, to keep a turned part where it is); \
         match_planar_faces?: bool (planar joint between two planar faces only: a stays, b moves as little as possible, flip reverses the nearest facing, offset is taken from b's current side); \
         match_round_faces?: bool (cylindrical joint between two round references only: a stays, the axes meet with the least turn of b, flip reverses the nearest facing, and sliding and turning along the axis remain free); \
         match_tangent_faces?: bool (line on plane joint between one planar face and one cylindrical wall: a stays, the wall is tangent along its axis, offset is the surface gap, flip changes the side of the plane); \
         reverse?: bool (default false; a revolute joint only: larger values turn b clockwise about a's z instead of anticlockwise, with its limits, drives and motion along); \
         offset_x?, offset_y?: lateral mm in a's frame or an expression the joint follows; offset?: mm or an expression; angle?: deg or an expression (an angle relation's tilt from mated; for other joints a fixed turn about the joint's axis that `values` start from and don't include, and the default \
         is none, or a half turn where that turns b less, so faces that already meet stay as they are); name?; quiet?: bool (leave \
         out dof and fixed). An expression for offset, angle or a value is \
         kept with the joint and worked out again whenever the design changes, so the joint follows the parameters it names; a joint whose \
         expression no longer works out (a parameter deleted) is left out of the solve with the reason in its errors",
    ),
    CommandSpec::new("joint.as_built", "As-Built Joint", crate::checked!("joint.as_built", as_built)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("as_built")
        .contract(&AS_BUILT_CONTRACT)
        .output(output_schema_for::<JointAddedResult>)
        .params(
        "type, a: occurrence, b: occurrence (stay where they are); at?: joint origin (default: b's origin, fixed in both parts, so a part in a hole does not follow it) — the joint's frame; one on a or b is kept on its face or hole there, so the joint follows it as the design changes (a circle's: with the other part's hole or pin centred there on the same axis, if it has one); \
         name?; limits?: [[min, max] | null…]; quiet?: bool",
    ),
    CommandSpec::new("joint.rigid_group", "Rigid Group", crate::checked!("joint.rigid_group", rigid_group)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("rigid_group")
        .contract(&RIGID_GROUP_CONTRACT)
        .output(output_schema_for::<RigidGroupResult>)
        .params("occurrences: [ids or names] (move together, as they are)"),
    CommandSpec::new("joint.drive", "Drive Joints", crate::checked!("joint.drive", drive))
        .at("SOLID", "ASSEMBLE")
        .icon("drive")
        .contract(&DRIVE_CONTRACT)
        .output(output_schema_for::<DriveJointResult>)
        .params(
        "joint: id|name; value | values: [angles in deg or expressions, distances] (values not given keep theirs; a value driven drops the expression joint.create gave it; clamped to the limits; the other joints of a \
         closed loop follow, and the motion stops where the loop can no longer close → stopped_by_loop); keep?: [joints] (they keep the \
         values they have now while the rest of the loop follows); quiet?: bool (leave out dof \
         and fixed) → values: [{name, value, unit: deg|mm, limits}] as joint.list gives them; requested: the values asked for, in the same form; \
         held: [{name, requested, value, unit, why}] for each driven value that ended up elsewhere (a motion link sets it, as a screw's \
         travel follows its turn; a limit; contact; a closed loop); followed?: [{joint, joint_name, name, from, to, unit}] (the other joints' values that a closed loop changed, at most 100; followed_omitted counts the rest); warnings?: [string] (one for each value asked for beyond its limits, which holds it at the limit); moved: whether any occurrence moved; \
         reason: why the joint can move nothing (suppressed: nothing is stored; its origins lost; its chain joined to nothing grounded (nothing is stored) → unconnected: \
         the occurrence named; or, when nothing moved, the first held value's why); index?: zero-based coordinate to drive with value (the other coordinates follow); continuous?: bool (drag frame, suppress UI echo); frame?: bool (a frame of a drag on the design: while frames come, the features that read a named joint value (`parameters.name_joint_value`) are not rebuilt; the next command without `frame`, the release included, builds them once for where the drag ended); stop_at_budget?: bool (default false: a contact check past its sample or work budget fails the drive; true: the drive stops at the last placement checked clear → stopped_by_budget {budget: samples|work|intersections, fraction})",
    ),
    CommandSpec::new("joint.reach", "Reach Point", crate::checked!("joint.reach", reach))
        .icon("reach")
        .contract(&REACH_CONTRACT)
        .output(output_schema_for::<ReachResult>)
        .params(
        "occurrence: id|name; path?: [occurrence ids from the top of the assembly down to occurrence] (which copy of it, when it is inside a sub-assembly placed more than once: each occurrence of a linked subassembly has its own copy of what is inside it); point: [x,y,z] (where its point goes, world); at?: [x,y,z] (its point, in the world where it is now; default: the centre of its bodies' box); z?: [x,y,z] (the way its axis then points); axis?: [x,y,z] (that axis, in the world now; default: its own z); joints?: [ids or names] (only these move toward the point; the other joints of a closed loop they are in follow); scope?: chain|subassembly|joint (default chain: every joint on its chain; subassembly: only those with both ends inside the subassembly that places it; joint: only its own, the nearest one up its chain that moves; with joints, only those given of these); quiet?: bool; continuous?: bool (a frame of a drag: the answer says continuous, and the app's command line doesn't echo it); frame?: bool (as for joint.drive: a frame of a drag on the design, which leaves the readers of named joint values as they were until a command without `frame`); frame_checks?: int >= 1 (with contact sets on, a frame of a drag: the most positions the step's contact drives sample along the way, all together, once a drive has one clear past its start; the check where each drive starts and closing in on a contact found come on top; it stops at the last one checked clear where they would sample more, stopped_by_budget {budget: frame}). Moves the values of the joints on its chain from where they are to the nearest pose, within their limits, through motion links, keeping closed loops closed as joint.drive does; with contact sets on, they stop where two parts of a set would pass into each other, and the joints of the chain that leave both of those parts where they are go on toward the point (not with z); from?: [{joint, values}] (the values those joints start from instead of the design's, as joint.list gives them: the pose a drag's last frame showed; with contact sets on, refused unless every value is already the design's) → reached; error_mm (and error_deg with z): how close it got; point: where its point is; values: [{joint, name, values}] of the joints that moved, as joint.list gives them; moved; stopped_by_limit: [{joint, value, limit: min|max}]: the limits it rests on short of the point; stopped_by_loop: {joint}: the closed loop that stopped it (its chain alone gets closer); stopped_by_expression: [{joint, value, expression}]: short of the point, the values expressions set, which it leaves alone (joint.drive moves one and drops its expression); stopped_by_contact: the pair of a contact set that stopped it, as joint.drive says; stopped_by_budget: {budget: samples|work|intersections|frame, fraction}: with contact sets on, a step whose checks need more than one drive may make, or more than frame_checks, goes as far as they allow (reach again to go on); reason: why nothing can move",
    ),
    CommandSpec::new("joint.motion_link", "Motion Link", crate::checked!("joint.motion_link", motion_link)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("motion_link")
        .contract(&MOTION_LINK_CONTRACT)
        .output(output_schema_for::<MotionLinkResult>)
        .params("a, b: joints; ratio (b = ratio · a + offset): b's units per a's (mm per deg for an angle driving a distance); offset?: in b's units (deg for an angle, mm for a distance, or an expression the offset then follows; joint.list gives it as offset_expr); ia?, ib?: value indices (default 0); link?: index (put this link in place of that motion link, as the gear and cam commands do) → link: the link's index, as joint.list numbers them"),
    CommandSpec::new("joint.gear", "Gear", crate::checked!("joint.gear", gear)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("gear")
        .contract(&GEAR_CONTRACT)
        .output(output_schema_for::<CouplingResult>)
        .params(
        "a, b: joints that turn (revolute), b driven by a; ra, rb: the gears' pitch radii (or tooth counts): mm, an expression, or \
         {circle: [x,y,z], occurrence?}: the round face there, its radius (read again whenever the design changes, so the ratio follows \
         edits); internal?: bool (one is a ring gear: both turn the same way; by default b turns the other way); reverse?: bool; \
         link?: index (replace that motion link; a radius left out then keeps the old gear's, picked round face included) → link, ratio (b's degrees per a's); b keeps where it is, also when the link replaces \
         another (at the current pose)",
    ),
    CommandSpec::new("joint.rack_pinion", "Rack and Pinion", crate::checked!("joint.rack_pinion", rack_pinion)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("rack_pinion")
        .contract(&RACK_PINION_CONTRACT)
        .output(output_schema_for::<CouplingResult>)
        .params(
        "a, b: a joint that turns (revolute: the pinion) and one that slides (slider: the rack), in either order, b driven by a; \
         radius: the pinion's pitch radius (mm, an expression, or {circle: [x,y,z], occurrence?}): the rack travels radius × the turn in \
         radians; reverse?: bool; link?: index (replace that motion link; the radius left out then keeps the old pinion's, picked round face included) → link, ratio (mm per degree, or degrees per mm); b keeps \
         where it is, also when the link replaces another (at the current pose)",
    ),
    CommandSpec::new("joint.screw", "Screw", crate::checked!("joint.screw", screw)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("screw")
        .contract(&SCREW_CONTRACT)
        .output(output_schema_for::<CouplingResult>)
        .params(
        "joint: a cylindrical joint (its turn drives its travel) | a, b: a joint that turns and one that slides, b driven by a; pitch: \
         travel per turn (mm or an expression); reverse?: bool (a left-hand thread); link?: index (replace that motion link; the pitch left out then keeps the old screw's) → link, \
         ratio (mm per degree, or degrees per mm); b keeps where it is, also when the link replaces another (at the current \
         pose)",
    ),
    CommandSpec::new("joint.cam", "Cam", crate::checked!("joint.cam", cam_cmd)).begins_edit()
        .at("SOLID", "ASSEMBLE")
        .icon("cam")
        .contract(&CAM_CONTRACT)
        .output(output_schema_for::<CamResult>)
        .params(
        "a: the cam's joint (revolute); b: the follower's joint, a slider (a translating follower) or a revolute (an oscillating one), b driven by a; profile: {sketch: id|name, index?: the profile (default: the largest)} | {edges: [[x,y,z]…] (points on edges of the cam's bodies forming one closed loop, world), occurrence?}: the cam's outline, in a plane square to its axis, read again whenever the design changes; follower?: knife|roller|flat (default knife; flat: a face square to a slider's line); radius?: the roller's radius (mm, an expression or {circle: [x,y,z], occurrence?}: the roller's round face, which is its tip too); tip?: a joint origin where the follower touches: its knife's point or its roller's centre, such as {circle: [x,y,z]} on the roller (needed for an oscillating follower; a translating one's line runs through it, by default along its slider's axis); flip?: bool (ride the cam from the other side than the one the follower is on now); link?: index (replace that motion link; profile, follower, radius and tip left out then keep that cam's definition, picked profile and round face included, and flip left out keeps the side it rides from now) → link, lift: {min, max, rise, unit} (b's travel over a turn of the cam), reverse (the side it rides from), follower_offset (mm: how far a translating follower's line passes from the cam's axis); b keeps where it is, also when the link replaces another (at the current pose)",
    ),
    CommandSpec::new("joint.limits", "Joint Limits", crate::checked!("joint.limits", limits))
        .icon("joint")
        .contract(&LIMITS_CONTRACT)
        .output(output_schema_for::<SolveResult>)
        .params("joint; index?: value index (default 0); min?, max? (numbers, or expressions the limit then follows as the parameters change; omit both to clear)"),
    CommandSpec::new("joint.dynamics", "Joint Dynamics", crate::checked!("joint.dynamics", dynamics))
        .icon("joint")
        .contract(&DYNAMICS_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::joints::JointDynamicsResult>)
        .params(
            "joint; index?: value index (default 0); effort?: N or N m; velocity?: m/s or rad/s; damping?: N s/m or N m s/rad; friction?: N or N m (omit all to clear): what a simulator reads, written by URDF export; the joint solver does not use them",
        ),
    CommandSpec::new("joint.edit", "Edit Joint", crate::checked!("joint.edit", edit)).begins_edit_when(crate::edit_start::changes_editor_fields)
        .icon("edit")
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditJointResult>)
        .params(
            "joint; a?, b?: joint origins as joint.create takes them (a side left out keeps its place; the two must stay on different occurrences); \
             translate_world?: [dx,dy,dz] mm in world coordinates, shifting b relative to a (plain rigid joint only; not with a, b, type or offsets; an offset that follows an expression keeps it, with the shift added), \
             keep_in_place?: bool (default false; true derives flip, offset, offset_x/offset_y, angle and relation values from the current world poses so moving a/b or changing alignment/type keeps the parts in place; refuses if combined with offset/offset_x/offset_y/angle/flip/translate_world, expression-driven offsets/angle, or incompatible origins), \
             type? (a motion study's keys on the joint keep their meaning: a slider's distance goes on as a cylindrical joint's; one the new type has no value for is dropped; the reply's warnings name each key moved or dropped), flip? (left out, the joint keeps its own; when a and b both move to other faces and it keeps flip: true, the reply's warnings say so), offset_x?, offset_y? (plain joints only; a number, or an expression the joint then follows), offset?, angle? (a number, or an expression the joint then follows), reverse? (a joint that only turns: it turns the other way for the same values, limits and drives; may go with keep_in_place), suppressed?, name? (left out, an automatic name such as Rigid Joint1 follows a changed type and the reply gives the new one; any other stays); the joint re-solves, keeping \
             its limits and expressions (a relation's values start again where its parts are); an edit that places it again (not a rename alone) \
             meets a loop it closes as joint.create does, turning an angle a half turn where only that meets it",
        ),
    CommandSpec::new("joint.delete", "Delete Joint", crate::checked!("joint.delete", delete))
        .icon("delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<DeleteJointResult>)
        .params("joint: id|name (or origin: name, link: index)"),
    CommandSpec::new("joint.list", "List Joints", crate::checked!("joint.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ListJointsResult>)
        .params(
        "quiet?, filters (a joint is kept when it passes every one given): kinds?: [types], exclude_rigid?, exclude_rigid_groups? (the rigid \
         joints holding a component's contents together, as an imported assembly's placements), moving_only? (no rigid, suppressed or inactive joints), \
         occurrences?: [id|name] (an end at one of them or inside one; dof narrowed to them too); dof_free_only? (dof lists only occurrences \
         that can still move); summary? → joints (type, occurrences, values, params: [name|null] (the parameter name each value has, left out when none is named), limits, offset_xy: [x,y] in mm, angle: the fixed turn in deg that `values` start from, offset_axis_world: [x,y,z] (the world direction a positive offset is measured along); inactive?: true (it places nothing now, though suppressed is false: a part it joins is not placed, as when the active configuration suppresses it); expressions: {offset_x?, offset_y?, offset?, angle?, values?} when they were \
         typed as expressions), origins, links, degrees of freedom, conflicts, floating: [{occurrences, joints}] (joint chains joined to \
         nothing grounded: the solver holds one of each where the design has it, so driving them moves nothing), omitted?: {joints, by_type, floating, dof} (what \
         the filters left out), summary?: {joints, by_type, suppressed, rigid_groups: [{component, name, joints, members}] (the 20 largest), more_rigid_groups?: {groups, joints}}",
    ),
    CommandSpec::new("joint.inspect", "Inspect Joint", crate::checked!("joint.inspect", inspect::inspect))
        .icon("inspect")
        .noundo()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<InspectJointResult>)
        .params(
        "joint?: id|name (default: every joint, narrowed by the filters joint.list takes: kinds?, exclude_rigid?, exclude_rigid_groups?, moving_only?, occurrences?; omitted?: what they left out) → joints: [{id, name, type, suppressed, visible, flip, offset (mm), offset_xy: [x,y] (mm), angle (deg), values: as joint.list \
         gives them, dofs, expressions?: {offset?, angle?, values?}, a, b: {occurrence, occurrence_name, component, component_name, path \
         (occurrence names from the top, `/` between), snap (as saved: type, pick, face, end, edge, corner, x, point, z, in the component's \
         coordinates), references: [{role: face|end|x|edge|corner, name, role_in_feature?: (top, side:c1…), feature?: {id, name, type} (the feature that made the face; \
         error when it is gone), sketch?: {id, name, curve, curve_type} (a face swept from a sketch curve), faces?: [an edge's two faces], \
         unverified?: a name saved before exact names}], resolves, frame?: {origin, z, x} in the world, error?: why the origin is lost}, \
         links: [{index, role: driver|driven, …as joint.list}], errors, conflicts, conflict_details?: [{joint, name, why, kind, message, joints: [{id, name}], occurrences: [{id, name}], origins: [{joint, side, occurrence, occurrence_name, references}]}] (the loop behind a conflict)}] (reads only: nothing changes)",
    ),
    CommandSpec::new("joint.solve", "Solve Joints", crate::checked!("joint.solve", solve_cmd))
        .icon("compute")
        .contract(&SOLVE_CONTRACT)
        .output(output_schema_for::<SolveResult>)
        .params("re-place the occurrences from the joints; quiet?, dof_free_only? (dof lists only occurrences that can still move; omitted.dof counts the rest) → conflicts, errors, dof"),
    CommandSpec::new("inspect.interference", "Interference", crate::checked!("inspect.interference", super::interference::interference))
        .contract(&crate::schema::TypedContract::<crate::schema::interference::InterferenceParams>::new())
        .output(crate::schema::output_schema_for::<crate::schema::interference::InterferenceResult>)
        .at("SOLID", "INSPECT")
        .icon("interference")
        .noundo()
        .params(
        "bodies?: [names] (default: all, in world placement, but those in `against`; a name that is no body is refused); against?: [names] | \"*\" (only pairs with one body in `bodies` and the other here; a body named in both pairs with either, never with itself; a name that is no body is refused; \"*\": every body, so `bodies` against the rest of the design); skip_within?: \"occurrence\" (pairs of bodies of one occurrence) | \"component\" (pairs of bodies inside one placed component, its subcomponents included) | null (every pair, as in inspect.clearance); budget_s?: seconds (default 240, at most 86400: pairs not finished by then are listed in unchecked as \"not checked: the time budget … ran out\" and the call returns); exclude_pairs?: [[a, b] | [a, b, reason]] (pairs left out, such as a pin in its hole: each side a body's world name or an occurrence id|name, matching every body under it; pairs_excluded counts them; with a reason the overlap is also declared intended for the rest of the session, and later checks list it with intent \"intended: declared (reason)\"; assembly.intended_contact.add saves such a pair in the design instead, for every session and inspect.clearance too); envelopes?: bool (default false: component envelopes, solid.bounding_solid with `component`, are left out unless named; true: each is checked instead of the bodies inside it, and a body named inside one means it; an envelope and a body inside it are never paired, counted in pairs_excluded); ignore_thread_engagement?: bool (default false: a threaded part of the library seated in a tapped hole of its own thread, same size and pitch on the same axis, is listed in thread_engagements: [{a: the screw, b: the tapped body, designation, engagement_length_mm}] and also stays in interferences; true: it is left out of interferences and count; a screw on the axis of a tapped hole of its size and pitch but of the other hand, such as one in a hole of a mirrored body (a body mirror makes a right-hand thread left-hand), stays in interferences either way and is listed in thread_hand_mismatches: [{a: the screw, b: the tapped body, designation, screw_hand, hole_hand, overlap_length_mm}]); thread_from_drill?: bool (default false, and the reply is then as without it: true reads a threaded part of the library in a plain hole of another body, on its axis, whose diameter is from the thread's minor diameter to its tap drill (0.1 mm over) as seated in a tapped hole drawn as a drilled one, no thread being declared on it: the pair leaves interferences and count and is listed in assumed_thread_engagements: [{a: the screw, b: the body with the hole, assumed_thread, hole_diameter_mm, engagement_length_mm, volume_mm3, assumption}], a guess to check; it needs no thread declared on that axis, and a volume no more than the thread's ring over the length the bore and thread overlap; a hole smaller than the minor diameter, or more volume than the ring (a sunk head, a short hole), stays in interferences) → interferences: pairs that overlap with the overlap volume, area, bounding box and centre, intent (\"unintended\": a mistake to fix by moving, resizing or combining the bodies, or to declare with exclude_pairs [a, b, reason]; or \"intended: \" and why: \"declared (reason)\", \"combined by <feature>\" when a Combine takes both bodies anywhere in the timeline, \"thread engagement (M6)\"), and a_part, b_part: {component, path: [occurrence names], path_ids} where each body sits (also on unchecked pairs); unchecked: [{a, b, reason}], the pairs that could not be checked, with the reason, and each mesh body (STL, 3MF or OBJ import: not intersected) as {a: name, b: null, reason: \"mesh body: not checked\"}, and each pair with an open body (surface body or open shell) that touches or lies inside the other with reason \"open body: not checked ...\", so count: 0 is not read as no overlap (checked counts the solid bodies; with against, those of bodies). Bodies are pruned by bounding box first, then by their display meshes (pairs whose meshes stay apart by more than their chord tolerances, neither inside the other, are clear without a boolean), so any number of bodies is fine; the pairs left are intersected exactly, in parallel on desktop, the slowest first; at most 20000 pairs whose boxes overlap are intersected per call (truncated: true and skipped_pairs: n say when more were left out). Also: pairs_candidate (the pairs in scope, by bodies, against and skip_within, whose boxes overlap), pairs_cleared (by the meshes), pairs_intersected, pairs_below_threshold (pairs sharing a positive volume at or below 1e-9 × max(size, 1 mm)³, left out of count and interferences; size is the first body's bounding box diagonal; envelope pairs use the smaller diagonal and go in unchecked instead), pairs_not_checked, pairs_excluded, budget_exceeded, threads (worker threads; 0: on the calling thread), boolean_ms and tessellate_ms (kernel time summed over the pairs), slowest: [{a, b, ms, boolean_ms, tessellate_ms}], ms, limit?: whole number of 0 or more (list only the largest this many overlaps in interferences, largest volume first; 0 lists none; count stays the number of all of them, and total_volume_mm3, what they all share, and omitted, how many the list leaves out, are added; without limit nothing changes), and note?: string (when the call makes no pair of solid bodies, such as one body in `bodies` and no `against`: nothing was checked, count: 0 is not \"clear\")",
    ),
];

/// Re-solve the joints and move the occurrences they place (after any edit). Gears, racks and
/// screws first take their ratios from the radii and pitches they are defined by.
pub fn resolve(s: &mut Session) -> joints::Solution {
    settle_solve(s, |s| settle_cams(s, |s| resolve_holding(s, &BTreeMap::new())))
}

/// Update placements after an edit without computing a DOF report that the caller discards.
/// Expressions and geometry-dependent couplings are refreshed just as in [`resolve`].
/// `stood`: where the parts were before the edit moved some of them
/// ([`joints::solve_after_moves`]), `None` where it moved none.
pub(crate) fn place(s: &mut Session, mut stood: Option<BTreeMap<u64, solidcraft_doc::Mat>>) -> joints::Solution {
    // A later round or pass starts from where the first left the parts, which no move has changed since.
    settle_solve(s, |s| {
        settle_cams(s, |s| match stood.take() {
            Some(stood) => {
                #[cfg(test)]
                solve_counts::record(joints::Analysis::Placement);
                let sol = joints::solve_after_moves(&s.doc, &stood, &s.model.state(), &BTreeMap::new(), joints::Analysis::Placement);
                apply_solution(s, &sol, false);
                sol
            }
            None => place_holding(s, &BTreeMap::new()),
        })
    })
}

/// `reexpress` and `recouple`, then `solve`. With named joint values, that is repeated until no
/// joint value changes: an expression that reads another joint's named value reads the one the
/// last pass left, so a chain (`J2 = 2 * J1_angle`, `J3 = J2_angle + 10`) takes a pass for each
/// link, and a loop solve moves the values a later expression reads. A circular chain of
/// expressions is refused when it is made (`Document::joint_value_problem`), so the passes end;
/// they are also capped, at the number of expressed joints and links and two.
fn settle_solve(s: &mut Session, solve: impl FnMut(&mut Session) -> joints::Solution) -> joints::Solution {
    settle_with(s, recouple, solve)
}

/// [`settle_solve`], with `couple` as the way the links take their ratios and cam tables:
/// [`recouple`] or [`recouple_from_settled`].
fn settle_with(s: &mut Session, couple: fn(&mut Session), mut solve: impl FnMut(&mut Session) -> joints::Solution) -> joints::Solution {
    if !s.doc.has_joint_value_params() {
        reexpress(s);
        couple(s);
        return solve(s);
    }
    let cap = settle_cap(&s.doc);
    let start = s.doc.clone();
    let mut before = joints::joint_values(&s.doc.assembly);
    let mut read = expressed_now(&s.doc);
    let mut passes = 0;
    loop {
        reexpress(s);
        couple(s);
        let sol = solve(s);
        let after = joints::joint_values(&s.doc.assembly);
        let reads = expressed_now(&s.doc);
        passes += 1;
        let settled = values_settled(&s.doc, &before, &after);
        if settled && (passes > cap || expressions_settled(&read, &reads)) {
            return sol;
        }
        // A loop solve can come to rest slowly, so it gets some passes more before the values
        // count as never settling. The command is then refused, as for a feature that changes a
        // value it reads. (Not in a drag's frames: the release looks at it.)
        if passes > cap + SLOW_SETTLE_PASSES {
            if s.joint_value_hold.is_none() {
                // Expressions that read each other in a circle: the message names the circle.
                s.joint_param_cycle = Some(s.doc.joint_value_cycle().unwrap_or_else(|| unsettled_message(&s.doc, &before, &after)));
            }
            // A design opened so stays where it was, instead of moving on with each refresh.
            *s.doc_mut() = (*start).clone();
            return sol;
        }
        before = after;
        read = reads;
    }
}

/// The passes past [`settle_cap`] before joint values that still change count as never settling.
const SLOW_SETTLE_PASSES: usize = 20;

/// Why a solve whose joint values change with every pass is refused, naming the joints.
fn unsettled_message(doc: &Document, before: &BTreeMap<u64, Vec<f64>>, after: &BTreeMap<u64, Vec<f64>>) -> String {
    let moving: Vec<String> =
        doc.assembly.joints.iter().filter(|j| !value_settled(j, before, after)).take(3).map(|j| format!("`{}`", j.name)).collect();
    format!(
        "the joint values do not settle: each solve changes {} again, because their expressions or motion links read each other",
        moving.join(", ")
    )
}

/// What each joint's expressions and each motion link's offset expression give now. An expression
/// that cannot be worked out gives none: its joint keeps what it has.
fn expressed_now(doc: &Document) -> Vec<Vec<f64>> {
    let params = joints::Params::new(doc);
    let joints = doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.exprs.is_empty())
        .map(|j| joints::expressed(&params, j).map_or_else(|_| Vec::new(), |(xy, o, a, q)| xy.into_iter().chain([o, a]).chain(q).collect()));
    let links = doc.assembly.links.iter().filter_map(|l| link_offset(doc, &params, l)).map(|o| o.into_iter().collect());
    joints.chain(links).collect()
}

/// Whether the expressions give what they gave a pass ago. A joint value that moved by less than
/// a solve's rounding can still move an expression that multiplies it by much more.
fn expressions_settled(before: &[Vec<f64>], after: &[Vec<f64>]) -> bool {
    let tolerance = joints::SOLVED_PLACEMENT_MM.min(joints::SOLVED_PLACEMENT_RAD);
    before.len() == after.len()
        && before.iter().zip(after).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance))
}

/// The most passes a settle loop makes beyond the first: one for each joint with an expression
/// and each motion link with a coupling or an offset expression, and one more to see that nothing
/// changes.
fn settle_cap(doc: &Document) -> usize {
    doc.assembly.joints.iter().filter(|j| !j.exprs.is_empty()).count()
        + doc.assembly.links.iter().filter(|l| l.coupling.is_some() || l.offset_expr.is_some()).count()
        + 2
}

/// Whether no joint value differs between `before` and `after` by more than a solve's own
/// rounding.
fn values_settled(doc: &Document, before: &BTreeMap<u64, Vec<f64>>, after: &BTreeMap<u64, Vec<f64>>) -> bool {
    doc.assembly.joints.iter().all(|j| value_settled(j, before, after))
}

/// [`values_settled`] of one joint.
fn value_settled(j: &Joint, before: &BTreeMap<u64, Vec<f64>>, after: &BTreeMap<u64, Vec<f64>>) -> bool {
    let (a, b) = (before.get(&j.id), after.get(&j.id));
    a.zip(b).is_none_or(|(a, b)| {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .enumerate()
                .all(|(i, (x, y))| (x - y).abs() <= if j.kind.is_angle(i) { joints::SOLVED_PLACEMENT_RAD } else { joints::SOLVED_PLACEMENT_MM })
    })
}

/// [`reexpress`] and [`recouple`] on `doc`, a drag's own copy of the design.
fn reexpress_doc(doc: &mut Document, st: &ModelState) {
    let changed = reexpressed(doc, st);
    set_reexpressed(doc, changed);
    let changed = recoupled(doc, st);
    set_recoupled(doc, changed);
    let offsets = relinked_offsets(doc);
    set_relinked_offsets(doc, offsets);
}

/// [`settle_solve`] for a drag's frame: `doc` is the drag's own copy of the design, `solve` places
/// it. Followers (expressions and links reading named joint values) are in step in each frame. Values
/// that never settle are not reported here: the release's own solve refuses them.
fn settle_doc<T>(doc: &mut Document, st: &ModelState, mut solve: impl FnMut(&mut Document) -> T) -> T {
    let cap = settle_cap(doc);
    let mut before = joints::joint_values(&doc.assembly);
    let mut read = expressed_now(doc);
    let mut passes = 0;
    loop {
        reexpress_doc(doc, st);
        let sol = solve(doc);
        let after = joints::joint_values(&doc.assembly);
        let reads = expressed_now(doc);
        passes += 1;
        if passes > cap || values_settled(doc, &before, &after) && expressions_settled(&read, &reads) {
            return sol;
        }
        before = after;
        read = reads;
    }
}

/// After a Move/Copy moved bodies inside `components` (#26624): the joints with a side on one of
/// their occurrences take the values that keep both parts where they are, so the solve that
/// follows keeps the move in the directions each joint leaves free and undoes only the rest. With
/// the values they had, it would put the part back by the whole move.
pub(crate) fn hold_after_body_move(s: &mut Session, components: &BTreeSet<u64>) {
    let st = s.model.state();
    // Looked up once: a search of the design for each joint end, and for where each side's part
    // is, made a body move in a large design take seconds.
    let moved_occurrences: std::collections::HashSet<u64> =
        s.doc.occurrences.iter().filter(|o| components.contains(&o.component)).map(|o| o.id).collect();
    let moved = |occ: u64| moved_occurrences.contains(&occ);
    let worlds = std::cell::LazyCell::new(|| {
        #[cfg(test)]
        solve_counts::worlds_computed();
        // The first occurrence of an id is the one `occurrence_world` finds.
        let mut at = std::collections::HashMap::new();
        for (o, world) in s.doc.occurrences.iter().zip(joints::occurrence_worlds(&s.doc)) {
            at.entry(o.id).or_insert(world);
        }
        at
    });
    let placed = |occ: u64| worlds.get(&occ).copied().unwrap_or(solidcraft_doc::IDENTITY);
    let updates: Vec<(u64, Vec<f64>)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.suppressed && (moved(j.a.part()) || moved(j.b.part())))
        .filter_map(|j| joints::values_holding_poses_at(&s.doc, &st, j, &placed).filter(|q| *q != j.values).map(|q| (j.id, q)))
        .collect();
    if updates.is_empty() {
        return;
    }
    let doc = s.doc_mut();
    let mut at = std::collections::HashMap::new();
    for (i, j) in doc.assembly.joints.iter().enumerate() {
        at.entry(j.id).or_insert(i);
    }
    for (id, q) in updates {
        if let Some(j) = at.get(&id).and_then(|&i| doc.assembly.joints.get_mut(i)) {
            j.values = q;
        }
    }
}

/// Work out the offsets, angles, values and limits joints were given as expressions again (a parameter
/// may have changed). One that can't be worked out (its parameter gone) keeps its numbers; the
/// solve leaves that joint out and says why. A tangent constraint's offset is its gap plus the
/// radius of its round face as the face is now, so the part keeps resting on the plane when the
/// radius changes; a face that can't be found keeps the numbers it has.
fn reexpress(s: &mut Session) {
    let changed = reexpressed(&s.doc, &s.model.state());
    if !changed.is_empty() {
        set_reexpressed(s.doc_mut(), changed);
    }
    reexpress_studies(s);
}

fn reexpress_studies(s: &mut Session) {
    let changed = reexpressed_studies(&s.doc);
    if !changed.is_empty() {
        set_reexpressed_studies(s.doc_mut(), changed);
    }
}

/// Store the key points [`reexpressed_studies`] worked out.
fn set_reexpressed_studies(doc: &mut Document, changed: Vec<(usize, usize, Vec<(f64, f64)>)>) {
    for (si, ki, points) in changed {
        if let Some(key) = doc.assembly.studies.get_mut(si).and_then(|m| m.keys.get_mut(ki)) {
            key.points = points;
        }
    }
}

fn reexpressed_studies(doc: &Document) -> Vec<(usize, usize, Vec<(f64, f64)>)> {
    if !doc.assembly.studies.iter().any(|m| m.keys.iter().any(solidcraft_doc::motion::StudyKey::has_exprs)) {
        return Vec::new();
    }
    let params = joints::Params::new(doc);
    let mut out = Vec::new();
    for (si, study) in doc.assembly.studies.iter().enumerate() {
        for (ki, key) in study.keys.iter().enumerate().filter(|(_, k)| k.has_exprs()) {
            let joint = doc.assembly.joints.iter().find(|j| j.id == key.joint);
            let (points, _) = solidcraft_doc::motion::expressed_key_points_lenient(&params, &study.name, key, joint);
            if points != key.points {
                out.push((si, ki, points));
            }
        }
    }
    out
}

/// The joints whose expressions now give other offsets, angles, values or limits: (index, new ones).
type Reexpressed = Vec<(usize, ([f64; 2], f64, f64, Vec<f64>, Vec<Option<(f64, f64)>>))>;

/// The joints of `doc` whose expressions (and, for a tangent constraint, round face in `st`) now
/// give other offsets, angles, values or limits than the ones stored.
fn reexpressed(doc: &Document, st: &ModelState) -> Reexpressed {
    let params = joints::Params::new(doc);
    doc.assembly
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| !j.exprs.is_empty())
        .filter_map(|(i, j)| {
            let (xy, mut o, a, mut q) = joints::expressed(&params, j).ok()?;
            if j.constraint == Some(joints::Constraint::Tangent) {
                o += doc.origin_radius(st, &j.b).ok()?;
                if is_model_round_wall_axis(&j.b.snap) && j.flip {
                    o = -o;
                }
            }
            // The limits first, so the values are held to the limits as they are now (#20242).
            let limits = joints::expressed_limits(&params, j).ok()?;
            for (v, l) in q.iter_mut().zip(&limits) {
                if let Some((lo, hi)) = l {
                    *v = v.clamp(lo.min(*hi), hi.max(*lo));
                }
            }
            ((xy, o, a) != (j.offset_xy, j.offset, j.angle) || q != j.values || limits != j.limits).then_some((i, (xy, o, a, q, limits)))
        })
        .collect()
}

/// Store the offsets, angles, values and limits [`reexpressed`] worked out.
fn set_reexpressed(doc: &mut Document, changed: Reexpressed) {
    for (i, (xy, o, a, q, limits)) in changed {
        if let Some(j) = doc.assembly.joints.get_mut(i) {
            (j.offset_xy, j.offset, j.angle, j.values, j.limits) = (xy, o, a, q, limits);
        }
    }
}

/// Work out the ratios (and cam tables) of the coupled motion links again (a radius, a parameter
/// or a cam's profile may have changed). A coupling that can't be worked out (its face gone)
/// keeps its last ratio and table; `joint.list` says why.
fn recouple(s: &mut Session) {
    let changed = recoupled(&s.doc, &s.model.state());
    if !changed.is_empty() {
        set_recoupled(s.doc_mut(), changed);
    }
    let offsets = relinked_offsets(&s.doc);
    if !offsets.is_empty() {
        set_relinked_offsets(s.doc_mut(), offsets);
    }
    s.cam_tables_recorded();
}

/// Store the offsets [`relinked_offsets`] worked out.
fn set_relinked_offsets(doc: &mut Document, offsets: Vec<(usize, f64)>) {
    for (i, o) in offsets {
        if let Some(l) = doc.assembly.links.get_mut(i) {
            l.offset = o;
        }
    }
}

/// The plain motion links whose offset expression now gives another offset than the one stored:
/// (index, new offset, in b's stored units). One that can't be worked out (its parameter gone)
/// keeps its offset; `joint.list` says why.
fn relinked_offsets(doc: &Document) -> Vec<(usize, f64)> {
    if doc.assembly.links.iter().all(|l| l.offset_expr.is_none()) {
        return Vec::new();
    }
    let params = joints::Params::new(doc);
    doc.assembly.links.iter().enumerate().filter_map(|(i, l)| link_offset(doc, &params, l)?.ok().filter(|o| *o != l.offset).map(|o| (i, o))).collect()
}

/// What link `l`'s offset expression gives now (radians for an angle, mm for a length), or why it
/// can't be worked out; `None` when it has no expression.
fn link_offset(doc: &Document, params: &joints::Params, l: &MotionLink) -> Option<std::result::Result<f64, String>> {
    let e = l.offset_expr.as_deref()?;
    let angle = doc.assembly.joints.iter().find(|j| j.id == l.b).is_some_and(|j| j.kind.is_angle(l.ib));
    let kind = if angle { Kind::Angle } else { Kind::Length };
    Some(match params.eval(e, kind) {
        Ok(v) if v.is_finite() && v.abs() < solidcraft_doc::format::MAX_REAL => Ok(v),
        Ok(v) => Err(format!("offset `{e}` gives {v}")),
        Err(err) => Err(format!("offset `{e}`: {err}")),
    })
}

/// The coupled motion links whose ratio or cam table came out otherwise: (index, new ones).
pub(super) type Recoupled = Vec<(usize, (f64, Vec<f64>))>;

/// The coupled motion links of `doc` whose ratio or cam table, worked out again from `st`, came
/// out otherwise than the ones stored.
fn recoupled(doc: &Document, st: &ModelState) -> Recoupled {
    if doc.assembly.links.iter().all(|l| l.coupling.is_none()) {
        return Vec::new();
    }
    doc.assembly
        .links
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            #[cfg(test)]
            if matches!(l.coupling, Some(joints::Coupling::Cam(_))) {
                solve_counts::cam_coupling_evaluated();
            }
            joints::coupling_values(doc, st, l)?.ok().filter(|(r, t)| *r != l.ratio || *t != l.lift).map(|v| (i, v))
        })
        .collect()
}

/// Occurrence ids referenced by a cam link's joints, follower tip/roller, or edge profile.
fn cam_occurrences(doc: &Document, l: &MotionLink, c: &joints::cam::Cam) -> Vec<u64> {
    let mut occs = Vec::with_capacity(7);
    if let Some(cam) = doc.assembly.joints.iter().find(|j| j.id == l.a) {
        occs.push(cam.a.occurrence);
        occs.push(cam.b.occurrence);
    }
    if let Some(fol) = doc.assembly.joints.iter().find(|j| j.id == l.b) {
        occs.push(fol.a.occurrence);
        occs.push(fol.b.occurrence);
    }
    if let Some(tip) = &c.tip {
        occs.push(tip.occurrence);
    }
    if let joints::cam::Follower::Roller { radius: joints::Size::Circle(o) } = &c.follower {
        occs.push(o.occurrence);
    }
    if let joints::cam::CamProfile::Edges { occurrence, .. } = &c.profile {
        occs.push(*occurrence);
    }
    occs
}

fn joint_matches_except_values(a: &solidcraft_doc::joints::Joint, b: &solidcraft_doc::joints::Joint) -> bool {
    let solidcraft_doc::joints::Joint {
        id,
        name,
        kind,
        a: oa,
        b: ob,
        values: _,
        limits,
        flip,
        offset,
        offset_xy,
        angle,
        suppressed,
        exprs,
        captured,
        base_values,
        base_exprs,
        starts_at,
        constraint,
        center_faces,
        dynamics,
        value_params,
        reverse,
    } = a;
    *id == b.id
        && *name == b.name
        && *kind == b.kind
        && *oa == b.a
        && *ob == b.b
        && *limits == b.limits
        && *flip == b.flip
        && *offset == b.offset
        && *offset_xy == b.offset_xy
        && *angle == b.angle
        && *suppressed == b.suppressed
        && *exprs == b.exprs
        && *captured == b.captured
        && *base_values == b.base_values
        && *base_exprs == b.base_exprs
        && *starts_at == b.starts_at
        && *constraint == b.constraint
        && *center_faces == b.center_faces
        && *dynamics == b.dynamics
        && *value_params == b.value_params
        && *reverse == b.reverse
}

/// True when only joint DOF values and occurrence placements differ between `before` and `after`.
fn only_values_and_poses_changed(before: &Document, after: &Document) -> bool {
    before.params == after.params
        && before.text_params == after.text_params
        && before.assembly.links == after.assembly.links
        && before.assembly.studies == after.assembly.studies
        && before.assembly.joints.len() == after.assembly.joints.len()
        && before.assembly.joints.iter().zip(&after.assembly.joints).all(|(a, b)| joint_matches_except_values(a, b))
}

fn occurrence_world_map(doc: &Document) -> std::collections::HashMap<u64, solidcraft_doc::Mat> {
    doc.occurrences.iter().zip(joints::occurrence_worlds(doc)).map(|(o, w)| (o.id, w)).collect()
}

fn moved_occurrences_from_worlds(
    before_worlds: &std::collections::HashMap<u64, solidcraft_doc::Mat>,
    after: &Document,
) -> std::collections::HashSet<u64> {
    let after_worlds = occurrence_world_map(after);
    let mut moved = std::collections::HashSet::new();
    for (id, w_after) in &after_worlds {
        if before_worlds.get(id) != Some(w_after) {
            moved.insert(*id);
        }
    }
    for id in before_worlds.keys() {
        if !after_worlds.contains_key(id) {
            moved.insert(*id);
        }
    }
    moved
}

/// Occurrence ids whose world placement changed between `before` and `after`.
fn moved_occurrence_set(before: &Document, after: &Document) -> std::collections::HashSet<u64> {
    if before.occurrences == after.occurrences {
        return std::collections::HashSet::new();
    }
    moved_occurrences_from_worlds(&occurrence_world_map(before), after)
}

/// Like [`recoupled`], but skips cam links that already have a valid table and whose referenced
/// occurrences are not in `moved_occurrences`. A roller whose radius is an expression may read a
/// joint's named value, which changes with no part of the cam moving: its table is worked out again.
fn recoupled_for(doc: &Document, st: &ModelState, moved_occurrences: &std::collections::HashSet<u64>) -> Recoupled {
    if doc.assembly.links.iter().all(|l| l.coupling.is_none()) {
        return Vec::new();
    }
    let named_values = doc.has_joint_value_params();
    doc.assembly
        .links
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            if let Some(joints::Coupling::Cam(c)) = &l.coupling {
                let needs_cam = l.lift.len() != joints::cam::CAM_SAMPLES
                    || named_values && matches!(&c.follower, joints::cam::Follower::Roller { radius: joints::Size::Expr(_) })
                    || cam_occurrences(doc, l, c).into_iter().any(|occ| occ != 0 && moved_occurrences.contains(&occ));
                if !needs_cam {
                    return None;
                }
                #[cfg(test)]
                solve_counts::cam_coupling_evaluated();
            }
            joints::coupling_values(doc, st, l)?.ok().filter(|(r, t)| *r != l.ratio || *t != l.lift).map(|v| (i, v))
        })
        .collect()
}

/// Where each cam link of a design (by its index) has its follower's guide, seen from the part its
/// cam turns on ([`joints::cam::seat`]): what a cam's table depends on where parts stand by.
pub(super) type CamSeats = BTreeMap<usize, Option<solidcraft_doc::Mat>>;

pub(super) fn cam_seats(doc: &Document) -> CamSeats {
    let cam = |l: &MotionLink| match &l.coupling {
        Some(joints::Coupling::Cam(c)) => Some(joints::cam::seat(doc, l, c)),
        _ => None,
    };
    doc.assembly.links.iter().enumerate().filter_map(|(i, l)| Some((i, cam(l)?))).collect()
}

/// The cam links of `doc` whose table a solve left behind, with their new ones: a table holds
/// where the follower stands seen from the part the cam turns on, so once the solve moves that
/// part against the follower's guide, it is another one (#41448). `seats` are the ones the tables
/// were worked out at, and are set to where the solve left them. The other cams' tables are not
/// worked out again: each takes about as long as a small assembly's solve.
pub(super) fn cams_left_behind(doc: &Document, st: &ModelState, seats: &mut CamSeats) -> Recoupled {
    /// The most a table worked out twice for the same places differs by (mm or radians).
    const ROUNDING: f64 = 1e-9;
    if seats.is_empty() {
        return Vec::new();
    }
    let was = std::mem::replace(seats, cam_seats(doc));
    let moved = |i: usize, now: &Option<solidcraft_doc::Mat>| now.is_none() || was.get(&i) != Some(now);
    seats
        .iter()
        .filter(|(i, now)| moved(**i, now))
        .filter_map(|(i, _)| {
            let l = doc.assembly.links.get(*i)?;
            #[cfg(test)]
            solve_counts::cam_coupling_evaluated();
            let (ratio, table) = joints::coupling_values(doc, st, l)?.ok()?;
            let other = table.len() != l.lift.len() || table.iter().zip(&l.lift).any(|(a, b)| (a - b).abs() > ROUNDING);
            other.then_some((*i, (ratio, table)))
        })
        .collect()
}

/// How many times a design is solved again for its cams at most: a cam may turn on a part that
/// another cam's follower carries, and so on through all of them.
pub(super) fn cam_rounds(seats: &CamSeats) -> usize {
    const MOST: usize = 16;
    seats.len().min(MOST)
}

/// Places the design of `s` by `solve`, its cam tables just worked out, and once more, with the
/// new table, where that moved the part a cam turns on.
fn settle_cams(s: &mut Session, mut solve: impl FnMut(&mut Session) -> joints::Solution) -> joints::Solution {
    let mut seats = cam_seats(&s.doc);
    let mut sol = solve(s);
    for _ in 0..cam_rounds(&seats) {
        let behind = cams_left_behind(&s.doc, &s.model.state(), &mut seats);
        if behind.is_empty() {
            break;
        }
        set_recoupled(s.doc_mut(), behind);
        // Of the design as this table was worked out at, so parts moved back later count as moved.
        s.cam_tables_recorded();
        sol = solve(s);
    }
    sol
}

/// [`settle_cams`] for `doc`, a drag's own copy of the design, which `solve` places.
fn settle_cams_doc(doc: &mut Document, st: &ModelState, mut solve: impl FnMut(&mut Document) -> joints::Solution) -> joints::Solution {
    let mut seats = cam_seats(doc);
    let mut sol = solve(doc);
    for _ in 0..cam_rounds(&seats) {
        let behind = cams_left_behind(doc, st, &mut seats);
        if behind.is_empty() {
            break;
        }
        set_recoupled(doc, behind);
        sol = solve(doc);
    }
    sol
}

/// Solves `doc`, a design no session holds, for its placements and moves it there, as [`place`]
/// does a session's: its cam tables just worked out, and once more, with the new table, where that
/// moved the part a cam turns on. Returns where its cam tables were worked out at, and the copies
/// a joint places.
fn place_in(doc: &mut Document, st: &ModelState) -> (CamSeats, BTreeSet<u64>) {
    place_in_by(doc, st, |doc| joints::solve_holding_with_analysis(doc, st, &joints::Held::new(), joints::Analysis::Placement))
}

/// [`place_in`] with each of its solves made by `solve`, which gives the solve of the design for
/// its placements.
fn place_in_by(doc: &mut Document, st: &ModelState, mut solve: impl FnMut(&Document) -> joints::Solution) -> (CamSeats, BTreeSet<u64>) {
    let mut seats = cam_seats(doc);
    let mut jointed_copies = BTreeSet::new();
    for round in 0..=cam_rounds(&seats) {
        if round > 0 {
            let behind = cams_left_behind(doc, st, &mut seats);
            if behind.is_empty() {
                break;
            }
            set_recoupled(doc, behind);
        }
        let sol = solve(doc);
        // As `apply_solution`, which writes nothing for a solve that places nothing.
        if !sol.world.is_empty() || !sol.placed.is_empty() {
            doc.apply_joint_solution(&sol);
        }
        jointed_copies = sol.jointed_copies;
    }
    (seats, jointed_copies)
}

/// Store the ratios and cam tables [`recoupled`] worked out.
pub(super) fn set_recoupled(doc: &mut Document, changed: Recoupled) {
    for (i, (r, t)) in changed {
        if let Some(l) = doc.assembly.links.get_mut(i) {
            l.ratio = r;
            l.lift = t;
        }
    }
}

/// Re-solve the joints, keeping the `held` values (the ones being driven, mapped to the values
/// they move from) where loops are closed.
pub fn resolve_holding(s: &mut Session, held: &joints::Held) -> joints::Solution {
    resolve_with_analysis(s, held, joints::Analysis::DegreesOfFreedom, true)
}

/// Contact and loop-search trials need placements and conflicts, not a DOF report.
pub(super) fn place_holding(s: &mut Session, held: &joints::Held) -> joints::Solution {
    resolve_with_analysis(s, held, joints::Analysis::Placement, false)
}

/// A drive applies only placements reached from ground. Keep the information about
/// floating chains so the caller can also leave their joint values alone.
pub(super) fn drive_solution(s: &Session, held: &joints::Held) -> joints::Solution {
    solution(s, held, joints::Analysis::Placement).grounded_placements()
}

/// [`drive_solution`] for a session whose design is the one `prepared` was laid out on with
/// `stored` as the values of those joints: solved on that layout ([`joints::Prepared`]), not laid
/// out again. Where the layout does not serve these values the design is solved as before.
pub(super) fn drive_solution_on(s: &Session, held: &joints::Held, prepared: &mut joints::Prepared, stored: &[(u64, Vec<f64>)]) -> joints::Solution {
    let Some(sol) = prepared.solve_stored(stored, held) else { return drive_solution(s, held) };
    #[cfg(test)]
    {
        solve_counts::record(joints::Analysis::Placement);
        solve_counts::solved_on_layout();
        same_as_a_solve_of_its_own(s, held, &sol);
    }
    sol.grounded_placements()
}

/// Every test that drives with contact sets on checks that each solve on a laid-out design is the
/// one a solve of the session's design gives, to the last bit.
#[cfg(test)]
fn same_as_a_solve_of_its_own(s: &Session, held: &joints::Held, sol: &joints::Solution) {
    let own = joints::solve_holding_with_analysis(&s.doc, &s.model.state(), held, joints::Analysis::Placement);
    assert_eq!(sol.world, own.world, "placements");
    assert_eq!(sol.values, own.values, "values");
    assert_eq!((&sol.conflicts, &sol.errors, &sol.fixed, &sol.ungrounded), (&own.conflicts, &own.errors, &own.fixed, &own.ungrounded));
    assert_eq!(
        (sol.dof.len(), sol.pair_dof.len(), sol.placed.len(), sol.conflict_details.len()),
        (own.dof.len(), own.pair_dof.len(), own.placed.len(), own.conflict_details.len())
    );
}

/// Refresh coupled links from the last recorded cam baseline when only joint values and
/// occurrence poses changed, or fall back to a full [`recouple`].
fn recouple_from_settled(s: &mut Session) {
    if let Some(settled) = s.settled_cam_doc()
        && only_values_and_poses_changed(&settled, &s.doc)
    {
        let moved = moved_occurrence_set(&settled, &s.doc);
        let changed = recoupled_for(&s.doc, &s.model.state(), &moved);
        if !changed.is_empty() {
            set_recoupled(s.doc_mut(), changed);
        }
        let offsets = relinked_offsets(&s.doc);
        if !offsets.is_empty() {
            set_relinked_offsets(s.doc_mut(), offsets);
        }
        s.cam_tables_recorded();
    } else {
        recouple(s);
    }
}

/// Re-solve after an uncaptured reach or revert without shifting captured occurrence baselines.
fn resolve_uncaptured(s: &mut Session, analysis: joints::Analysis) -> joints::Solution {
    settle_with(s, recouple_from_settled, |s| settle_cams(s, |s| resolve_with_analysis(s, &BTreeMap::new(), analysis, false)))
}

/// [`resolve_uncaptured`] solved on the joint graph `layout` laid out for this step, where it
/// serves the design ([`joints::SharedLayout`]).
fn resolve_uncaptured_on(s: &mut Session, analysis: joints::Analysis, layout: &mut joints::SharedLayout) -> joints::Solution {
    settle_with(s, recouple_from_settled, |s| {
        settle_cams(s, |s| {
            let sol = solution_on(&s.doc, &s.model.state(), &BTreeMap::new(), analysis, layout);
            apply_solution(s, &sol, false);
            sol
        })
    })
}

/// The solve of `doc` with the model `st` on the joint graph `layout` laid out for this step
/// ([`joints::solve_holding_on`]). Every test checks it is the solve of the design laid out
/// afresh, to the last bit.
fn solution_on(
    doc: &Document,
    st: &ModelState,
    held: &joints::Held,
    analysis: joints::Analysis,
    layout: &mut joints::SharedLayout,
) -> joints::Solution {
    #[cfg(test)]
    solve_counts::record(analysis);
    solved_on(doc, st, held, analysis, layout)
}

/// [`solution_on`], not counted as a solve by itself: for a placement that is counted once however
/// many times its cams have it solved.
fn solved_on(
    doc: &Document,
    st: &ModelState,
    held: &joints::Held,
    analysis: joints::Analysis,
    layout: &mut joints::SharedLayout,
) -> joints::Solution {
    let sol = joints::solve_holding_on(doc, st, held, analysis, layout);
    #[cfg(test)]
    same_solve(&sol, &joints::solve_holding_with_analysis(doc, st, held, analysis));
    sol
}

/// Every field of two solves the same, to the last bit.
#[cfg(test)]
fn same_solve(sol: &joints::Solution, own: &joints::Solution) {
    let bits = |m: &BTreeMap<u64, solidcraft_doc::Mat>| {
        m.iter().map(|(k, m)| (*k, m.iter().flatten().map(|v| v.to_bits()).collect::<Vec<_>>())).collect::<Vec<_>>()
    };
    let value_bits = |m: &BTreeMap<u64, Vec<f64>>| m.iter().map(|(k, q)| (*k, q.iter().map(|v| v.to_bits()).collect::<Vec<_>>())).collect::<Vec<_>>();
    assert_eq!(bits(&sol.world), bits(&own.world), "placements");
    assert_eq!(value_bits(&sol.values), value_bits(&own.values), "values");
    assert_eq!((&sol.conflicts, &sol.errors, &sol.fixed, &sol.ungrounded), (&own.conflicts, &own.errors, &own.fixed, &own.ungrounded));
    assert_eq!((&sol.dof, &sol.pair_dof, sol.loop_work_ran_out), (&own.dof, &own.pair_dof, own.loop_work_ran_out));
    assert_eq!(format!("{:?}", (&sol.placed, &sol.conflict_details)), format!("{:?}", (&own.placed, &own.conflict_details)));
}

fn solution(s: &Session, held: &joints::Held, analysis: joints::Analysis) -> joints::Solution {
    #[cfg(test)]
    solve_counts::record(analysis);
    joints::solve_holding_with_analysis(&s.doc, &s.model.state(), held, analysis)
}

/// Solves the joints with `held` kept, with the report `analysis` asks for, and moves the design
/// to the solution.
fn resolve_with_analysis(s: &mut Session, held: &joints::Held, analysis: joints::Analysis, adjust_base: bool) -> joints::Solution {
    let mut sol = solution(s, held, analysis);
    // (solved without waiting for the welds being built, and a part would move: again with what they hold)
    if s.tie_welds_late(&sol) {
        sol = solution(s, held, analysis);
    }
    apply_solution(s, &sol, adjust_base);
    sol
}

/// Moves the design to the solution's placements. The design and its revision change only when
/// something moved.
/// Applies the solve. A part it moves loses its move not captured, which would hide where the
/// joints put it; a shown exploded view's placement of a moved part follows it (#25873).
pub(super) fn apply_solution(s: &mut Session, sol: &joints::Solution, adjust_base: bool) {
    // `placed`: the copies flexible occurrences of linked subassemblies have of their parts.
    if !sol.world.is_empty() || !sol.placed.is_empty() {
        // Copied only once the solution writes to it: most solves (each joint `joint.rigid_group`
        // makes, as built) move nothing, and copying the whole design for each made the command
        // quadratic (#28896).
        if let Some(mut next) = s.doc.with_joint_solution(sol) {
            #[cfg(test)]
            solve_counts::copied();
            let before = s.doc.occurrences.iter().map(|o| (o.id, o.transform));
            let carried = if adjust_base { Default::default() } else { carried_along(&s.doc, sol) };
            let (moved, follow) = moved_by_solution(&mut next.occurrences, before, &carried, adjust_base, s);
            // Stored as is: `doc_mut` would first copy the shared design (its undo step holds it) to overwrite the copy.
            s.set_doc(next);
            after_solution_moved(s, &moved, follow);
        }
    }
}

/// [`apply_solution`] (without moving bases) to a design the session alone holds, in place: the
/// design is not copied first. One another holds too is copied, as `apply_solution` copies it.
pub(super) fn apply_solution_in_place(s: &mut Session, sol: &joints::Solution) {
    if sol.world.is_empty() && sol.placed.is_empty() {
        return;
    }
    let before: Vec<(u64, solidcraft_doc::Mat)> = s.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect();
    let Some(doc) = std::sync::Arc::get_mut(&mut s.doc) else { return apply_solution(s, sol, false) };
    if !doc.apply_joint_solution(sol) {
        return;
    }
    // Asked before the occurrences are taken out of the design.
    let carried = carried_along(doc, sol);
    let mut occurrences = std::mem::take(&mut doc.occurrences);
    let (moved, follow) = moved_by_solution(&mut occurrences, before.into_iter(), &carried, false, s);
    // Held by the session alone: no copy, and the design's caches are let go as `apply_solution`
    // lets them go.
    s.doc_mut().occurrences = occurrences;
    after_solution_moved(s, &moved, follow);
}

/// The parts the joints carry along with a captured one ([`solidcraft_doc::Document::carried_by_captures`]).
/// Looked for only when the solution has a group nothing fixed reaches: a drag solves many times.
fn carried_along(doc: &solidcraft_doc::Document, sol: &joints::Solution) -> std::collections::HashSet<u64> {
    if sol.ungrounded.is_empty() { Default::default() } else { doc.carried_by_captures() }
}

/// A move of an exploded view that follows a part the joints moved: the part, its shown placement,
/// and its placement before and after.
type Follow = (u64, solidcraft_doc::Mat, solidcraft_doc::Mat, solidcraft_doc::Mat);

/// The occurrences a solution moved (`next`, against where they were `before`), and the moves of
/// an exploded view that follow them. `carried`: the parts [`carried_along`] gives.
fn moved_by_solution(
    next: &mut [solidcraft_doc::Occurrence],
    before: impl Iterator<Item = (u64, solidcraft_doc::Mat)>,
    carried: &std::collections::HashSet<u64>,
    adjust_base: bool,
    s: &Session,
) -> (BTreeSet<u64>, Vec<Follow>) {
    let mut moved = BTreeSet::new();
    // A part an exploded view shows apart that the joints move keeps being shown apart:
    // the view's own shift, its shown placement over the design's in the parent's frame,
    // carries onto the part's new placement (#25873). Both maps move together, so the
    // entry still reads as the view's display-only one (#9736).
    let mut follow = Vec::new();
    for (n, (id, transform)) in next.iter_mut().zip(before) {
        if n.id == id && n.transform != transform {
            if adjust_base {
                let next_transform = n.transform;
                n.adjust_base_for_direct_move(&transform, &next_transform);
            } else if carried.contains(&n.id) {
                // Moved without its captured start, it keeps where it stood: that is all the
                // timeline's Capture Positions have to start it from (#32931).
                n.base_transform.get_or_insert(transform);
            }
            moved.insert(n.id);
            if let Some(m) = s.exploded.get(&n.id).filter(|m| s.pending_moves.get(&n.id) == Some(m)) {
                follow.push((n.id, *m, transform, n.transform));
            }
        } else if n.id != id {
            moved.insert(n.id);
        }
    }
    (moved, follow)
}

/// What the session keeps of the parts a solution moved, once its design is moved.
fn after_solution_moved(s: &mut Session, moved: &BTreeSet<u64>, follow: Vec<Follow>) {
    s.revision += 1;
    for (id, shown, before, after) in follow {
        let placed = solidcraft_doc::mat_inverse(&before)
            .map(|inv| solidcraft_doc::mat_mul(&solidcraft_doc::mat_mul(&shown, &inv), &after))
            .filter(solidcraft_doc::is_placement);
        if let Some(placed) = placed {
            s.pending_moves.insert(id, placed);
            s.exploded.insert(id, placed);
        }
    }
    let exploded = &s.exploded;
    s.pending_moves.retain(|id, m| !moved.contains(id) || exploded.get(id) == Some(m));
    s.pending_move_records.retain(|r| !moved.contains(&r.occurrence));
}

/// A quiet drive/reach does not publish DOF, so it needs only placement and constraint checks.
fn response_analysis(p: &Value) -> joints::Analysis {
    if bool_(p, "quiet").unwrap_or(false) { joints::Analysis::Placement } else { joints::Analysis::DegreesOfFreedom }
}

/// A solve's answer; `quiet: true` in the command's params leaves out the per-occurrence lists.
pub(super) fn solve_report(sol: &joints::Solution, p: &Value) -> SolveReport {
    let problems = |list: &[(u64, String, String)]| -> Vec<JointProblem> {
        list.iter().map(|(joint, name, why)| JointProblem::plain(*joint, name.clone(), why.clone())).collect()
    };
    let quiet = bool_(p, "quiet").unwrap_or(false);
    SolveReport {
        conflicts: conflict_problems(sol),
        errors: problems(&sol.errors),
        dof: (!quiet).then(|| sol.dof.iter().map(|(o, d)| OccurrenceDof { occurrence: *o, dof: *d }).collect()),
        fixed: (!quiet).then(|| sol.fixed.clone()),
    }
}

/// The solve's conflicts, each with the loop behind it (its joints, occurrences and origins by
/// name) when the solver kept it.
pub(super) fn conflict_problems(sol: &joints::Solution) -> Vec<JointProblem> {
    sol.conflicts.iter().map(|(joint, name, why)| conflict_problem(sol, *joint, name, why)).collect()
}

/// The conflicts of joint `id` that come with their loop (none for a placement-only solve).
pub(super) fn conflict_problems_of(sol: &joints::Solution, id: u64) -> Vec<JointProblem> {
    let found = sol.conflicts.iter().filter(|(joint, ..)| *joint == id);
    found.map(|(joint, name, why)| conflict_problem(sol, *joint, name, why)).filter(|p| p.kind.is_some()).collect()
}

fn conflict_problem(sol: &joints::Solution, joint: u64, name: &str, why: &str) -> JointProblem {
    let mut problem = JointProblem::plain(joint, name.to_string(), why.to_string());
    if let Some(d) = sol.conflict_details.iter().find(|d| d.joint == joint) {
        problem.kind = Some(d.kind.into());
        problem.message = Some(d.message.clone());
        problem.joints = d.joints.iter().map(|(id, name)| ConflictJoint { id: *id, name: name.clone() }).collect();
        problem.occurrences = d.occurrences.iter().map(|(id, name)| ConflictOccurrence { id: *id, name: name.clone() }).collect();
        problem.origins = d
            .origins
            .iter()
            .map(|o| ConflictOrigin {
                joint: o.joint,
                side: o.side.to_string(),
                occurrence: o.occurrence,
                occurrence_name: o.occurrence_name.clone(),
                references: o.references.clone(),
            })
            .collect();
    }
    problem
}

/// [`solve_report`] as JSON, for the commands that add to it.
fn sol_json(sol: &joints::Solution, p: &Value) -> Value {
    serde_json::to_value(solve_report(sol, p)).unwrap_or_default()
}

/// A command's reply as JSON: the joint commands that have output schemas build their replies from
/// the types those describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A joint's values as `joint.list` gives them: degrees for angles, mm for distances, each with
/// its name and limits. The numbers are rounded for reading (#10747); the joint keeps full
/// precision.
pub(crate) fn named_value_list(j: &Joint, q: &[f64]) -> Vec<NamedValue> {
    j.kind
        .dofs()
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let (v, angle) = (q.get(i).copied().unwrap_or(0.0), j.kind.is_angle(i));
            NamedValue {
                name: (*n).to_string(),
                value: expr::round_reported(if angle { v.to_degrees() } else { v }),
                unit: if angle { ValueUnit::Deg } else { ValueUnit::Mm },
                dynamics: j.dynamics.get(i).copied().flatten().map(|d| crate::schema::joints::ValueDynamics {
                    effort: d.effort,
                    velocity: d.velocity,
                    damping: d.damping,
                    friction: d.friction,
                    armature: d.armature,
                    drive: d.drive.map(|d| crate::schema::joints::JointDriveResult { stiffness: d.stiffness, damping: d.damping, target: d.target }),
                }),
                limits: j.limits.get(i).copied().flatten().map(|(a, b)| {
                    if angle {
                        [expr::round_reported(a.to_degrees()), expr::round_reported(b.to_degrees())]
                    } else {
                        [expr::round_reported(a), expr::round_reported(b)]
                    }
                }),
            }
        })
        .collect()
}

/// A joint's values as the solver places it (after motion links, so a screw's travel follows its
/// turn), named as `joint.list` gives them.
pub(crate) fn effective_values(s: &Session, id: u64) -> Option<Vec<Value>> {
    effective_value_list(s, id).map(|list| list.into_iter().map(|v| serde_json::to_value(v).unwrap_or_default()).collect())
}

/// The design's active assembly, also without the parts in a component that nothing places now
/// ([`Document::unplaced_occurrences`]) and the joints on them.
fn placed_assembly(doc: &Document) -> Cow<'_, Document> {
    let mut placed = doc.active_assembly();
    let unplaced = doc.unplaced_occurrences();
    if placed.occurrences.iter().any(|o| unplaced.contains(&o.id)) {
        placed.to_mut().remove_occurrences(&unplaced);
    }
    placed
}

/// The joints that place something in `placed`, a design's [`placed_assembly`]. One that is missing
/// though it isn't suppressed itself joins a part that is not placed now, or waits for a position
/// marker that is rolled back (#38976).
fn solved_joints(placed: &Document) -> BTreeSet<u64> {
    placed.assembly.joints.iter().filter(|j| !j.suppressed).map(|j| j.id).collect()
}

/// Values placed by the solver, including only motion links in the active assembly.
pub(super) fn active_joint_values(doc: &Document) -> BTreeMap<u64, Vec<f64>> {
    joints::joint_values(&doc.active_assembly().assembly)
}

/// [`effective_values`], typed.
fn effective_value_list(s: &Session, id: u64) -> Option<Vec<NamedValue>> {
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id)?;
    let vals = active_joint_values(&s.doc);
    Some(named_value_list(j, vals.get(&id).map(Vec::as_slice).unwrap_or(&j.values)))
}

/// The joints a preview posed: the ones its commands drove, and the ones whose values the
/// commands changed (a motion link's follower, a joint a closed loop moved). Their values are
/// as the solver placed them, after motion links and limits, as `joint.inspect` and
/// `joint.drive` give them.
pub fn posed_joints(before: &Document, after: &Document, driven: impl IntoIterator<Item = u64>) -> Vec<ReachedJoint> {
    let was = active_joint_values(before);
    let now = active_joint_values(after);
    let mut ids: std::collections::BTreeSet<u64> = driven.into_iter().collect();
    ids.extend(after.assembly.joints.iter().filter(|j| was.get(&j.id) != now.get(&j.id)).map(|j| j.id));
    after
        .assembly
        .joints
        .iter()
        .filter(|j| ids.contains(&j.id))
        .map(|j| ReachedJoint { joint: j.id, name: j.name.clone(), values: named_value_list(j, now.get(&j.id).unwrap_or(&j.values)) })
        .collect()
}

fn occurrence_name(s: &Session, id: u64) -> String {
    s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_else(|| id.to_string())
}

/// Why driving joint `id` moves nothing whatever its values (`None`: it places what it joins),
/// with the occurrence that is joined to nothing grounded when that is the reason.
pub(crate) fn cannot_move(s: &Session, sol: &joints::Solution, id: u64) -> Option<(String, Option<String>)> {
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id)?;
    // Its value carries through motion links to joints that may move (a suppressed dial too), but
    // the solve leaves out a joint on an inactive placement with its links.
    let left_out = j.uses_any_occurrence(&s.doc.inactive_pattern_occurrences());
    let linked = s.doc.assembly.links.iter().any(|l| l.a == id || l.b == id);
    if linked && !left_out {
        return None;
    }
    if j.suppressed {
        return Some((format!("{} is suppressed", j.name), None));
    }
    if let Some((_, _, why)) = sol.errors.iter().find(|e| e.0 == id) {
        return Some((why.clone(), None));
    }
    // An occurrence inside a linked subassembly is grounded or joined through the subassembly's
    // occurrence: that is what the solve reaches, and what is named.
    let top = |o: u64| s.doc.link_keeping_occurrence(o).and_then(|link| s.doc.occurrences.iter().find(|x| x.component == link)).map_or(o, |x| x.id);
    // A joint between two fixed parts holds both sides: nothing is left to move.
    let fixed = |o: u64| o == 0 || sol.fixed.contains(&o);
    if fixed(top(j.a.occurrence)) && fixed(top(j.b.occurrence)) && j.a.occurrence != j.b.occurrence {
        let held = |o: u64| if o == 0 { "the root".to_string() } else { occurrence_name(s, o) };
        return Some((format!("both sides are held by grounded parts: {}, {}", held(j.a.occurrence), held(j.b.occurrence)), None));
    }
    // Nor between two parts an import's rigid group holds together (#40329).
    if let Some(why) = s.doc.locked_together(j.a.occurrence, j.b.occurrence) {
        return Some((why, None));
    }
    // The solver places what it reaches from the root and grounded occurrences, and holds one of
    // each other joined group. A pair joined to nothing grounded is a floating chain however its
    // group's joints place it (afloat, #26373): driving the joint moves nothing but its own
    // group, and the reply says which part is joined to nothing.
    let afloat = !sol.reaches_ground(top(j.a.occurrence)) && !sol.reaches_ground(top(j.b.occurrence));
    let name = occurrence_name(s, top(j.a.occurrence));
    // Only a part inside another component can be unplaced and not `left_out`. For a joint between
    // top-level parts the walk over every placement is skipped: this runs for each joint asked about.
    let nested = || s.doc.occurrences.iter().any(|o| o.parent != 0 && j.a.occurrences().chain(j.b.occurrences()).any(|end| end == o.id));
    let why = if left_out {
        Some("a part it joins is not placed now (the active configuration or its pattern suppresses it, or the timeline is rolled back)")
    } else if nested() && j.uses_any_occurrence(&s.doc.unplaced_occurrences()) {
        Some("a part it joins is not placed now (nothing places the component it is in)")
    } else if s.doc.joints_waiting_for_marker().contains(&id) {
        Some("the position marker it is held from is rolled back, so it places nothing now (roll the timeline forward past the marker)")
    } else {
        None
    };
    if let Some(why) = why {
        // A study stores the value of a joint with a motion link as it does with its parts placed:
        // the joints it drives follow once they are again.
        return Some((format!("{}: {why}", j.name), (afloat && !linked).then_some(name)));
    }
    if !afloat {
        return None;
    }
    Some((format!("{name} is not connected to anything grounded (ground it, or join it to a grounded part)"), Some(name)))
}

/// Joint chains joined to nothing grounded, which the solver holds afloat: each chain's
/// occurrences and joints, by name.
///
/// `placed_now` is the design's [`placed_assembly`]: a joint on a part that is not placed now (the
/// active configuration suppresses it) holds nothing afloat (#38976).
fn floating_chains(s: &Session, placed_now: &Document, sol: &joints::Solution) -> Vec<(BTreeSet<u64>, FloatingChain)> {
    let placed = |o: u64| sol.reaches_ground(o);
    let errors: BTreeSet<u64> = sol.errors.iter().map(|e| e.0).collect();
    // A rigid group's parts join the chains through them, as its joints do in the solve; only
    // the design's own joints and the parts at their ends are listed.
    let held = placed_now.held_joints(&s.model.state());
    let held_ids: BTreeSet<u64> = held.iter().map(|h| h.id).collect();
    let own = |j: &Joint| !held_ids.contains(&j.id);
    let mut next: BTreeMap<u64, Vec<(u64, &Joint)>> = BTreeMap::new();
    for j in placed_now.assembly.joints.iter().chain(&held).filter(|j| !j.suppressed && !errors.contains(&j.id)) {
        if !placed(j.a.occurrence) && !placed(j.b.occurrence) {
            next.entry(j.a.occurrence).or_default().push((j.b.occurrence, j));
            next.entry(j.b.occurrence).or_default().push((j.a.occurrence, j));
        }
    }
    let ends: BTreeSet<u64> = placed_now.assembly.joints.iter().flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
    // As `occurrence_name` finds them, from one look at the design.
    let mut names = HashMap::new();
    for o in &s.doc.occurrences {
        names.entry(o.id).or_insert(o.name.as_str());
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &start in next.keys() {
        if !ends.contains(&start) || !seen.insert(start) {
            continue;
        }
        let (mut occs, mut js, mut todo) = (vec![start], BTreeSet::new(), vec![start]);
        while let Some(o) = todo.pop() {
            for (other, j) in next.get(&o).into_iter().flatten() {
                if own(j) {
                    js.insert((j.id, j.name.as_str()));
                }
                if seen.insert(*other) {
                    if ends.contains(other) {
                        occs.push(*other);
                    }
                    todo.push(*other);
                }
            }
        }
        if js.is_empty() {
            continue;
        }
        out.push((
            js.iter().map(|(id, _)| *id).collect(),
            FloatingChain {
                occurrences: occs.iter().map(|o| names.get(o).map_or_else(|| o.to_string(), |n| (*n).to_string())).collect(),
                joints: js.iter().map(|(_, n)| (*n).to_string()).collect(),
            },
        ));
    }
    out
}

pub(crate) fn occurrence_id(s: &Session, v: Option<&Value>, cmd: &str) -> Result<u64> {
    let key = match v {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, "an occurrence must be an id or a name")),
    };
    if key == "0" || key.eq_ignore_ascii_case("root") {
        return Ok(0);
    }
    if let Some(o) = s.doc.active_occurrences().find(|o| o.id.to_string() == key || o.name == key) {
        return Ok(o.id);
    }
    // A component name: its first occurrence.
    let named = s.doc.resolve_component(&key).map_err(|error| bad(cmd, error.to_string()))?.and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id);
    match named {
        Some(id) => Ok(id),
        None => occurrence_on_path(s, &key, cmd)?.ok_or_else(|| bad(cmd, no_occurrence(s, &key))),
    }
}

/// "no occurrence `key`", and when `key` is a body's name, that it is one and how it becomes an
/// occurrence: the commands that take an occurrence move a component, and a body of the top
/// level is in none (#31963).
fn no_occurrence(s: &Session, key: &str) -> String {
    if s.model.state().body(key).is_some() {
        return format!(
            "no occurrence `{key}`: `{key}` is a body; put it in a component (component.create, then component.move_bodies) and give that component's occurrence"
        );
    }
    format!("no occurrence `{key}`")
}

/// The occurrence a path from the top of the assembly names: occurrence names or ids with `/`
/// between, each placed in the one before (`Frame:1/Stop:1`), as replies spell a nested
/// occurrence. `None` when it is no such path. An occurrence id stands for its first placement,
/// so a path through another copy of a sub-assembly is refused rather than taken as the first.
fn occurrence_on_path(s: &Session, key: &str, cmd: &str) -> Result<Option<u64>> {
    if !key.contains('/') {
        return Ok(None);
    }
    let active: Vec<&solidcraft_doc::Occurrence> = s.doc.active_occurrences().collect();
    let (mut component, mut path) = (0, Vec::new());
    for step in key.split('/').map(str::trim) {
        if path.len() >= solidcraft_doc::MAX_PLACEMENT_DEPTH {
            return Ok(None);
        }
        let Some(o) = active.iter().find(|o| o.parent == component && (o.name == step || o.id.to_string() == step)) else { return Ok(None) };
        component = o.component;
        path.push(o.id);
    }
    let Some(&id) = path.last() else { return Ok(None) };
    if s.doc.occurrence_path(id).as_ref() != Some(&path) {
        return Err(bad(
            cmd,
            format!("`{key}` is inside another copy of its sub-assembly: name the part by its first placement, or the copy itself"),
        ));
    }
    Ok(Some(id))
}

/// Parent-scoped active occurrence lookup for path resolution (`Frame:1/Stop:1`).
struct PathLookup<'a> {
    by_id: HashMap<(u64, u64), (usize, &'a solidcraft_doc::Occurrence)>,
    by_name: HashMap<(u64, &'a str), (usize, &'a solidcraft_doc::Occurrence)>,
}

/// Indexed occurrence resolver matching [`occurrence_id`] for batch commands such as
/// `joint.rigid_group`, avoiding a linear scan of occurrences and components per entry.
struct OccurrenceLookup<'a> {
    session: &'a Session,
    doc: &'a Document,
    inactive: BTreeSet<u64>,
    active_by_id: HashMap<u64, (usize, u64)>,
    active_by_name: HashMap<&'a str, (usize, u64)>,
    comp_ids: std::collections::HashSet<u64>,
    comp_by_name: HashMap<&'a str, Vec<u64>>,
    first_occ_of_comp: HashMap<u64, &'a solidcraft_doc::Occurrence>,
    all_by_id: HashMap<u64, &'a solidcraft_doc::Occurrence>,
    path_lookup: std::cell::OnceCell<PathLookup<'a>>,
}

impl<'a> OccurrenceLookup<'a> {
    fn of(session: &'a Session) -> Self {
        let doc = &session.doc;
        let inactive = doc.inactive_pattern_occurrences();
        let mut active_by_id = HashMap::new();
        let mut active_by_name = HashMap::new();
        let mut first_occ_of_comp = HashMap::new();
        let mut all_by_id = HashMap::new();
        for (idx, o) in doc.occurrences.iter().enumerate() {
            all_by_id.entry(o.id).or_insert(o);
            first_occ_of_comp.entry(o.component).or_insert(o);
            if !inactive.contains(&o.id) {
                active_by_id.entry(o.id).or_insert((idx, o.id));
                active_by_name.entry(o.name.as_str()).or_insert((idx, o.id));
            }
        }
        let mut comp_ids = std::collections::HashSet::with_capacity(doc.components.len());
        let mut comp_by_name: HashMap<&'a str, Vec<u64>> = HashMap::new();
        for c in &doc.components {
            comp_ids.insert(c.id);
            comp_by_name.entry(c.name.as_str()).or_default().push(c.id);
        }
        Self {
            session,
            doc,
            inactive,
            active_by_id,
            active_by_name,
            comp_ids,
            comp_by_name,
            first_occ_of_comp,
            all_by_id,
            path_lookup: std::cell::OnceCell::new(),
        }
    }

    fn resolve_value(&self, v: &Value, cmd: &str) -> Result<u64> {
        let key = match v {
            Value::Number(n) => n.to_string(),
            Value::String(x) => x.clone(),
            _ => return Err(bad(cmd, "an occurrence must be an id or a name")),
        };
        self.resolve_key(&key, cmd)
    }

    fn resolve_u64(&self, id: u64, cmd: &str) -> Result<u64> {
        if id == 0 {
            return Ok(0);
        }
        let key = id.to_string();
        let by_name = self.active_by_name.get(key.as_str()).copied();
        let by_id = self.active_by_id.get(&id).copied();
        if let Some((_, found)) = match (by_name, by_id) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        } {
            return Ok(found);
        }
        self.resolve_key(&key, cmd)
    }

    fn resolve_key(&self, key: &str, cmd: &str) -> Result<u64> {
        if key == "0" || key.eq_ignore_ascii_case("root") {
            return Ok(0);
        }
        let parsed_id = key.parse::<u64>().ok().filter(|id| id.to_string() == key);
        let by_name = self.active_by_name.get(key).copied();
        let by_id = parsed_id.and_then(|id| self.active_by_id.get(&id).copied());
        if let Some((_, id)) = match (by_name, by_id) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        } {
            return Ok(id);
        }
        let comp = if let Some(id) = parsed_id.filter(|id| self.comp_ids.contains(id)) {
            Some(id)
        } else if let Some(ids) = self.comp_by_name.get(key) {
            if ids.len() > 1 {
                let mut sorted = ids.clone();
                sorted.sort_unstable();
                let list = sorted.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                return Err(bad(cmd, format!("ambiguous component `{key}`; matching IDs: {list}; use a numeric component ID")));
            }
            ids.first().copied()
        } else {
            (key == self.doc.name).then_some(0)
        };
        if let Some(id) = comp.and_then(|c| self.first_occ_of_comp.get(&c).map(|o| o.id)) {
            return Ok(id);
        }
        self.occurrence_on_path(key, cmd)?.ok_or_else(|| bad(cmd, no_occurrence(self.session, key)))
    }

    fn occurrence_on_path(&self, key: &str, cmd: &str) -> Result<Option<u64>> {
        if !key.contains('/') {
            return Ok(None);
        }
        let table = self.path_lookup.get_or_init(|| {
            let mut by_id = HashMap::new();
            let mut by_name = HashMap::new();
            for (idx, o) in self.doc.occurrences.iter().enumerate() {
                if !self.inactive.contains(&o.id) {
                    by_id.entry((o.parent, o.id)).or_insert((idx, o));
                    by_name.entry((o.parent, o.name.as_str())).or_insert((idx, o));
                }
            }
            PathLookup { by_id, by_name }
        });
        let (mut component, mut path) = (0, Vec::new());
        for step in key.split('/').map(str::trim) {
            if path.len() >= solidcraft_doc::MAX_PLACEMENT_DEPTH {
                return Ok(None);
            }
            let by_name = table.by_name.get(&(component, step)).copied();
            let by_id = step.parse::<u64>().ok().filter(|id| id.to_string() == step).and_then(|id| table.by_id.get(&(component, id)).copied());
            let Some((_, o)) = (match (by_name, by_id) {
                (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
                (a, b) => a.or(b),
            }) else {
                return Ok(None);
            };
            component = o.component;
            path.push(o.id);
        }
        let Some(&id) = path.last() else { return Ok(None) };
        if self.occurrence_path(id).as_ref() != Some(&path) {
            return Err(bad(
                cmd,
                format!("`{key}` is inside another copy of its sub-assembly: name the part by its first placement, or the copy itself"),
            ));
        }
        Ok(Some(id))
    }

    fn occurrence_path(&self, occurrence: u64) -> Option<Vec<u64>> {
        let mut path = Vec::new();
        let mut cur = occurrence;
        while let Some(o) = self.all_by_id.get(&cur).copied() {
            if path.len() >= 64 {
                return None;
            }
            path.push(o.id);
            if o.parent == 0 {
                path.reverse();
                return Some(path);
            }
            cur = self.first_occ_of_comp.get(&o.parent)?.id;
        }
        None
    }
}

/// The occurrence whose bodies are nearest a world point (0 = root bodies).
pub(crate) fn occurrence_at(s: &Session, p: Vec3) -> Option<u64> {
    placement_at(s, p).map(|path| path.last().copied().unwrap_or(0))
}

/// Distance from `p` to an imported mesh body's triangles (`0.0` inside a closed mesh's solid
/// material, keeping wall distance inside a hollow cavity), or `None` if past `limit`.
fn mesh_point_distance(body: &solidcraft_kernel::Body, p: Vec3, limit: f64) -> Option<f64> {
    if !p.is_finite() {
        return None;
    }
    let (positions, indices) = body.triangle_mesh()?;
    if body.is_closed_mesh()
        && body.exact_bounds().is_ok_and(|bb| bb.contains(p))
        && matches!(body.classify_point(p), Ok(solidcraft_kernel::PointClass::Inside | solidcraft_kernel::PointClass::OnBoundary))
    {
        return Some(0.0);
    }
    let set = solidcraft_geom::mesh_distance::TriangleSet::try_from_indexed(positions, indices, &[], None).ok()?;
    let probe = solidcraft_geom::mesh_distance::TriangleSet::try_from_indexed(&[p], &[[0, 0, 0]], &[], None).ok()?;
    set.closest(&probe, limit).map(|c| c.distance)
}

/// True when `outer` appears in `path` strictly before its last entry.
fn is_strictly_inside(path: &[u64], outer: u64) -> bool {
    path.split_last().is_some_and(|(_, ancestors)| ancestors.contains(&outer))
}

/// The placement (occurrence ids from the root; empty for the root) whose bodies are nearest a
/// world point. Each copy of a sub-assembly placed more than once is a placement of its own; on a
/// tie, the smaller path (the earlier occurrences) wins.
pub(crate) fn placement_at(s: &Session, p: Vec3) -> Option<Vec<u64>> {
    placement_of_body_at(s, p, None, None)
}

/// [`placement_at`] among the placements strictly inside occurrence `outer` (so `outer` appears
/// in `path` before its last entry).
fn placement_inside(s: &Session, outer: u64, p: Vec3) -> Option<Vec<u64>> {
    placement_of_body_at(s, p, None, Some(outer))
}

/// [`placement_at`] among the placements of the body called `body` (its own name) alone, and
/// optionally only those strictly inside occurrence `inside`.
fn placement_of_body_at(s: &Session, p: Vec3, body: Option<&str>, inside: Option<u64>) -> Option<Vec<u64>> {
    let st = s.model.state();
    let placements = s.doc.placements_moved(&s.pending_moves);
    let mut of: BTreeMap<u64, Vec<&(u64, Vec<u64>, solidcraft_doc::Mat)>> = BTreeMap::new();
    for placement in &placements {
        of.entry(placement.0).or_default().push(placement);
    }
    let mut candidates = Vec::new();
    for b in st.bodies.iter().filter(|b| body.is_none_or(|name| b.name == name)) {
        // Which body a pick is on is a model decision: its exact box, not its display mesh's.
        let Ok(bb) = b.body.exact_bounds() else { continue };
        let offset = s.doc.model_body_offset(b);
        for (_, path, t) in of
            .get(&s.doc.model_body_component(b))
            .into_iter()
            .flatten()
            .filter(|(_, path, _)| inside.is_none_or(|outer| is_strictly_inside(path, outer)))
        {
            let bm = match offset {
                Some(o) => solidcraft_doc::mat_mul(t, o),
                None => *t,
            }; // A placement that can't be undone (a hand-edited file) is skipped, not every pick.
            let Some(inv) = solidcraft_doc::mat_inverse(&bm) else { continue };
            let q = solidcraft_doc::apply_point(&inv, p);
            let c = Vec3::new(q.x.clamp(bb.min.x, bb.max.x), q.y.clamp(bb.min.y, bb.max.y), q.z.clamp(bb.min.z, bb.max.z));
            candidates.push((c.dist(q), path, b, q));
        }
    }
    if candidates.len() <= 1 {
        return candidates.into_iter().next().map(|(_, path, _, _)| path.clone());
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    let mut best: Option<(f64, &Vec<u64>)> = None;
    for (bb_d, path, b, q) in candidates {
        // The exact box distance is a lower bound on the body's exact surface distance.
        if best.is_some_and(|(bd, _)| bb_d > bd + 1e-9) {
            break;
        }
        let d = if b.body.is_mesh() {
            match best {
                Some((bd, _)) => match mesh_point_distance(&b.body, q, bd + 1e-9) {
                    Some(d) => d,
                    None => continue,
                },
                None => mesh_point_distance(&b.body, q, f64::INFINITY).unwrap_or(bb_d),
            }
        } else if b.body.contains(q) {
            // The point is inside this part, so it is on it, however far its nearest face is:
            // a part of a linked subassembly is built where the linked design has it, away from
            // its component's frame, so its own face can be as near a point as another part's.
            0.0
        } else {
            match best {
                Some((bd, _)) => match b.body.face_and_dist_at(q, bd + 1e-9) {
                    Some((d, _)) => d,
                    None => continue,
                },
                None => b.body.nearest_face(q).map_or(bb_d, |(d, _)| d),
            }
        };
        if best.is_none_or(|(bd, bp)| d < bd || (d == bd && path < bp)) {
            best = Some((d, path));
        }
    }
    best.map(|(_, path)| path.clone())
}

/// The source body name and placement path resolved from an origin's `body` parameter.
struct BodyPlacement {
    source_name: String,
    path: Vec<u64>,
}

/// The body an origin's `body` names, and the placement it is on. `body` is a placed body's name
/// as `model.bodies` lists it (a copy's name says which copy), or a body's own name, which is also
/// its first placement's. With `on` (the placement `path` or `occurrence` names), `body` must be a
/// body of that placement or of a part inside it, and the placement stays `on`.
fn body_placement(s: &Session, name: &str, on: Option<&[u64]>, cmd: &str) -> Result<BodyPlacement> {
    let st = s.model.state();
    let owners = s.doc.model_body_components(&st);
    let found = |source: &str, path: &[u64]| BodyPlacement { source_name: source.to_string(), path: path.to_vec() };
    if let Some(on) = on {
        // The occurrence's own bodies by their own names, without naming every placed body.
        let component = component_of(s, on.last().copied().unwrap_or(0));
        if let Some((b, _)) = st.bodies.iter().zip(&owners).find(|(b, c)| **c == component && b.name == name) {
            return Ok(found(&b.name, on));
        }
        if let Some((source, _)) = placed_body_named(s, &st, &owners, name, Some(on)) {
            return Ok(found(&source, on));
        }
        if st.body(name).is_some() || placed_body_named(s, &st, &owners, name, None).is_some() {
            return Err(bad(cmd, format!("body `{name}` is not on that occurrence")));
        }
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    if let Some((source, path)) = placed_body_named(s, &st, &owners, name, None) {
        return Ok(found(&source, &path));
    }
    // A body's own name whose first placement the walk did not reach.
    let Some(b) = st.body(name) else { return Err(bad(cmd, format!("no body `{name}`"))) };
    match s.doc.model_body_component(b) {
        0 => Ok(found(name, &[])),
        component if s.doc.occurrence_of(component).is_some() => Ok(found(name, &s.doc.first_path(component))),
        _ => Err(bad(cmd, format!("body `{name}` is on a component with no occurrence"))),
    }
}

/// The placed body called `name` (its source name and placement path): by its placed name as
/// `model.bodies` lists it, or with `within`, also by its own name, on a placement at or under
/// `within`. `owners` is each model body's component.
fn placed_body_named(s: &Session, st: &ModelState, owners: &[u64], name: &str, within: Option<&[u64]>) -> Option<(String, Vec<u64>)> {
    let names = solidcraft_doc::WorldNames::new(&s.doc, st);
    let mut by_component: BTreeMap<u64, Vec<&solidcraft_doc::ModelBody>> = BTreeMap::new();
    for (b, owner) in st.bodies.iter().zip(owners) {
        by_component.entry(*owner).or_default().push(b);
    }
    for (component, path, _) in s.doc.placements_moved(&s.pending_moves) {
        if within.is_some_and(|on| !path.starts_with(on)) {
            continue;
        }
        for b in by_component.get(&component).into_iter().flatten() {
            if (within.is_some() && b.name == name) || names.name(&b.name, component, &path) == name {
                return Some((b.name.clone(), path));
            }
        }
    }
    None
}

/// The placement an origin is on, and the own name of its `body` when one is given: a face given
/// by its name is looked up on that body, whichever of its names `body` used.
struct PickedPlacement {
    path: Vec<u64>,
    source_body: Option<String>,
}

/// The placement a world pick was made on, for an origin: its `path` (checked, ending at its
/// `occurrence`), the placement of its `body` (even where another part's body is as near the pick;
/// by the body's own name, its placement nearest the pick), or with neither given, the placement
/// nearest the pick. A `body` given with `path` or `occurrence` must be on it. `None` when the
/// origin names its occurrence alone, or a face by its name with no `body`.
fn picked_placement(s: &Session, v: &Value, world: Option<Vec3>, cmd: &str) -> Result<Option<PickedPlacement>> {
    let body = v.get("body").filter(|b| !b.is_null()).and_then(Value::as_str);
    // A `null` path is left out, as for the other optional keys. A `null` occurrence is not: it
    // is refused as an occurrence that is neither an id nor a name, as it always was.
    match (v.get("path").filter(|p| !p.is_null()), v.get("occurrence"), body, world) {
        (Some(path), occurrence, body, _) => {
            let last = path.as_array().and_then(|ids| ids.last()).cloned();
            let id = occurrence_id(s, occurrence.or(last.as_ref()), cmd)?;
            let path = super::component::occurrence_path(s, v, id, cmd)?;
            let source_body = body.map(|name| body_placement(s, name, Some(&path), cmd).map(|bp| bp.source_name)).transpose()?;
            Ok(Some(PickedPlacement { path, source_body }))
        }
        (None, Some(occurrence), Some(name), _) => {
            let id = occurrence_id(s, Some(occurrence), cmd)?;
            let path = occurrence_path(s, id);
            let bp = body_placement(s, name, Some(&path), cmd)?;
            Ok(Some(PickedPlacement { path: bp.path, source_body: Some(bp.source_name) }))
        }
        (None, None, Some(name), world) => {
            let bp = body_placement(s, name, None, cmd)?;
            // A body's own name stands for any of its placements: the one nearest the pick, as
            // before, but among that body's alone. A copy's name says which copy.
            let near = world.filter(|_| bp.source_name == name).and_then(|world| placement_of_body_at(s, world, Some(name), None));
            Ok(Some(PickedPlacement { path: near.unwrap_or(bp.path), source_body: Some(bp.source_name) }))
        }
        (None, None, None, Some(world)) => {
            placement_at(s, world).map(|path| Some(PickedPlacement { path, source_body: None })).ok_or_else(|| bad(cmd, "no body there"))
        }
        (None, ..) => Ok(None),
    }
}

/// The placement an origin's `path` names (checked, ending at its `occurrence`), for a side that
/// is not picked on a body (a plane, an axis or a sketch point). `None` with no `path`.
fn given_path(s: &Session, v: &Value, cmd: &str) -> Result<Option<Vec<u64>>> {
    let Some(path) = v.get("path").filter(|p| !p.is_null()) else { return Ok(None) };
    let last = path.as_array().and_then(|ids| ids.last()).cloned();
    let id = occurrence_id(s, v.get("occurrence").or(last.as_ref()), cmd)?;
    super::component::occurrence_path(s, v, id, cmd).map(Some)
}

/// An origin's parameters with their world points and directions moved from the placement
/// `path` to its last occurrence's first placement, where [`origin_param`] reads them (a part in
/// a sub-assembly placed more than once is found there).
pub(crate) fn in_first_placement(s: &Session, v: &Value, path: &[u64], cmd: &str) -> Result<Value> {
    let placed = s.doc.path_placement(path).map(|(_, m)| m).ok_or_else(|| bad(cmd, "that occurrence path is not in the design"))?;
    let first = joints::occurrence_world(&s.doc, path.last().copied().unwrap_or(0));
    let to_first = solidcraft_doc::mat_inverse(&placed)
        .map(|inv| solidcraft_doc::mat_mul(&first, &inv))
        .ok_or_else(|| bad(cmd, "invalid occurrence placement"))?;
    let point = |v: &mut Value| {
        if let Some(p) = vec3(v) {
            let p = solidcraft_doc::apply_point(&to_first, p);
            *v = json!([p.x, p.y, p.z]);
        }
    };
    let dir = |v: &mut Value| {
        if let Some(d) = direction3(v) {
            let d = solidcraft_doc::apply_vector(&to_first, d);
            *v = json!([d.x, d.y, d.z]);
        }
    };
    let mut out = v.clone();
    for key in ["face", "circle", "edge", "point", "corner", "on"] {
        out.get_mut(key).map(point);
    }
    if let Some(faces) = out.get_mut("faces").and_then(Value::as_array_mut) {
        faces.iter_mut().take(2).for_each(point);
    }
    if let Some(snap) = out.get("snap").filter(|v| v.is_object() && v.get("snap").is_none()).cloned() {
        out["snap"] = in_first_placement(s, &snap, path, cmd)?;
    }
    out.get_mut("z").map(dir);
    out.get_mut("x").map(dir);
    out.get_mut("x").and_then(|x| x.get_mut("face")).map(point);
    if let Some(frame) = out.get_mut("frame") {
        frame.get_mut("origin").map(point);
        frame.get_mut("z").map(dir);
        frame.get_mut("x").map(dir);
    }
    Ok(out)
}

/// The occurrence path of an occurrence id, root first (the ids `Document::placement_frame`
/// walks; the first occurrence stands in for a parent component, as `occurrence_world` does).
fn occurrence_path(s: &Session, occurrence: u64) -> Vec<u64> {
    let mut path = Vec::new();
    let mut cur = s.doc.occurrences.iter().find(|o| o.id == occurrence);
    for _ in 0..64 {
        let Some(o) = cur else { break };
        path.insert(0, o.id);
        if o.parent == 0 {
            break;
        }
        cur = s.doc.occurrence_of(o.parent);
    }
    path
}

/// The side's own origin plane: the root keeps `PlaneRef::Origin` ("XY" of the design, as
/// before), a placement saves its exact datum, re-resolved at every solve.
fn own_plane(s: &Session, occurrence: u64, name: &str) -> solidcraft_doc::PlaneRef {
    match solidcraft_doc::construct::DatumItem::parse(name).filter(|_| occurrence != 0) {
        Some(item) => solidcraft_doc::PlaneRef::Datum { datum: solidcraft_doc::construct::DatumRef { path: occurrence_path(s, occurrence), item } },
        None => solidcraft_doc::PlaneRef::Origin { name: name.to_string() },
    }
}

/// The construction plane or axis named exactly `name`, by the one rule every name lookup follows
/// (#11258, #28953): `component`'s own first, then any; a name several share is refused with
/// their feature ids.
fn construct_named<'a>(
    s: &Session,
    st: &'a solidcraft_doc::ModelState,
    name: &str,
    component: u64,
    cmd: &str,
) -> Result<Option<&'a solidcraft_doc::construct::Construct>> {
    let named: Vec<&solidcraft_doc::construct::Construct> = st.construct.iter().filter(|c| c.name == name).collect();
    let own: Vec<&solidcraft_doc::construct::Construct> =
        named.iter().copied().filter(|c| s.doc.feature(c.feature).is_some_and(|f| f.component == component)).collect();
    match (&own[..], &named[..]) {
        ([c], _) | ([], [c]) => Ok(Some(*c)),
        ([], []) => Ok(None),
        ([], several) | (several, _) => {
            let ids = several.iter().map(|c| c.feature.to_string()).collect::<Vec<_>>().join(", ");
            Err(bad(cmd, format!("several planes or axes are called `{name}` (features {ids}): give the occurrence it is on")))
        }
    }
}

/// A side's plane from a name, in the order every resolver shares: the feature named exactly,
/// then the datum key, then the origin planes. A bare "XY"/"XZ"/"YZ" is the side's own
/// component's datum (the root's own when `occurrence` is 0).
fn plane_side(s: &Session, name: &str, occurrence: u64, cmd: &str) -> Result<solidcraft_doc::PlaneRef> {
    let trimmed = name.trim();
    let st = s.model.state();
    if let Some(c) = construct_named(s, &st, trimmed, component_of(s, occurrence), cmd)? {
        if matches!(c.geom, solidcraft_doc::construct::ConstructGeom::Plane(_)) {
            return Ok(solidcraft_doc::PlaneRef::Construction { feature: c.feature.into(), placement: None });
        }
        return Err(bad(cmd, format!("`{trimmed}` is not a construction plane")));
    }
    if let Some(datum) = solidcraft_doc::construct::DatumRef::parse_key(trimmed) {
        return Ok(solidcraft_doc::PlaneRef::Datum { datum });
    }
    let upper = trimmed.to_ascii_uppercase();
    if matches!(upper.as_str(), "XY" | "XZ" | "YZ") {
        return Ok(own_plane(s, occurrence, &upper));
    }
    Err(bad(cmd, format!("no plane `{trimmed}`")))
}

/// A side's axis from a name, in the same order: the feature named exactly, then the datum key,
/// then the origin axes. A bare "X"/"Y"/"Z" is the side's own component's axis.
fn axis_side(s: &Session, name: &str, occurrence: u64, cmd: &str) -> Result<solidcraft_doc::joints::AxisRef> {
    let trimmed = name.trim();
    let st = s.model.state();
    if let Some(c) = construct_named(s, &st, trimmed, component_of(s, occurrence), cmd)? {
        if matches!(c.geom, solidcraft_doc::construct::ConstructGeom::Axis { .. }) {
            return Ok(solidcraft_doc::joints::AxisRef::construction(c.feature));
        }
        return Err(bad(cmd, format!("`{trimmed}` is not a construction axis")));
    }
    if let Some(datum) = solidcraft_doc::construct::DatumRef::parse_key(trimmed) {
        return Ok(solidcraft_doc::joints::AxisRef::datum(datum));
    }
    let upper = trimmed.to_ascii_uppercase();
    if matches!(upper.as_str(), "X" | "Y" | "Z") {
        return Ok(solidcraft_doc::joints::AxisRef::origin(upper));
    }
    Err(bad(cmd, format!("no axis `{trimmed}`")))
}

/// The occurrence a string side sits on when none is given, in the order every resolver shares:
/// the named construction feature's component, then its datum key's own placement, the root for
/// a bare origin name, else where the pick is.
fn side_occurrence(s: &Session, name: &str, world_pick: Option<Vec3>, cmd: &str) -> Result<u64> {
    let trimmed = name.trim();
    let st = s.model.state();
    // A name several components share is refused here: an occurrence settled on for it would
    // pick the root's own plane or axis.
    if let Some(c) = construct_named(s, &st, trimmed, s.active_component, cmd)? {
        let comp = s.doc.feature(c.feature).map(|f| f.component).unwrap_or(0);
        return Ok(if comp == 0 { 0 } else { s.doc.occurrence_of(comp).map(|o| o.id).unwrap_or(0) });
    }
    if let Some(datum) = solidcraft_doc::construct::DatumRef::parse_key(trimmed) {
        return Ok(datum.path.last().copied().unwrap_or(0));
    }
    let upper = trimmed.to_ascii_uppercase();
    if matches!(upper.as_str(), "XY" | "XZ" | "YZ" | "X" | "Y" | "Z") {
        return Ok(0);
    }
    Ok(world_pick.map_or(0, |w| occurrence_at(s, w).unwrap_or(0)))
}

/// Resolve an origin from a name, in the order every resolver shares: a construction plane or
/// axis named exactly (bound to its component), then the origin planes ("XY", "XZ", "YZ") and
/// axes ("X", "Y", "Z"). A named joint origin is the caller's.
fn origin_from_name(s: &Session, name: &str, occurrence: Option<u64>, cmd: &str) -> Result<Option<JointOrigin>> {
    let name_trim = name.trim();
    // A construction plane or axis feature, by name, bound to its component: the side sits on
    // that component's first occurrence unless an explicit one is given.
    let st = s.model.state();
    let component = occurrence.map_or(s.active_component, |occ| component_of(s, occ));
    if let Some(c) = construct_named(s, &st, name_trim, component, cmd)? {
        let occ = occurrence.unwrap_or_else(|| {
            let comp = s.doc.feature(c.feature).map(|f| f.component).unwrap_or(0);
            if comp == 0 { 0 } else { s.doc.occurrence_of(comp).map(|o| o.id).unwrap_or(0) }
        });
        let snap = match &c.geom {
            solidcraft_doc::construct::ConstructGeom::Plane(_) => Snap::Plane {
                plane: Box::new(solidcraft_doc::PlaneRef::Construction { feature: c.feature.into(), placement: None }),
                pick: None,
                x: None,
            },
            solidcraft_doc::construct::ConstructGeom::Axis { .. } => {
                Snap::Axis { axis: Box::new(solidcraft_doc::joints::AxisRef::construction(c.feature)), pick: None, x: None }
            }
            _ => return Ok(None),
        };
        return settle(s, JointOrigin::new(occ, snap), &json!({}), cmd).map(Some);
    }
    let upper = name_trim.to_ascii_uppercase();
    let occ = occurrence.unwrap_or(0);
    if matches!(upper.as_str(), "XY" | "XZ" | "YZ") {
        let snap = Snap::Plane { plane: Box::new(own_plane(s, occ, &upper)), pick: None, x: None };
        return settle(s, JointOrigin::new(occ, snap), &json!({}), cmd).map(Some);
    }
    if matches!(upper.as_str(), "X" | "Y" | "Z") {
        let snap = Snap::Axis { axis: Box::new(solidcraft_doc::joints::AxisRef::origin(upper)), pick: None, x: None };
        return settle(s, JointOrigin::new(occ, snap), &json!({}), cmd).map(Some);
    }
    Ok(None)
}

/// A joint origin on a plane: a construction plane by name, a placement's datum key
/// ("o:2/origin/XY"), the root's origin planes ("XY"), or a plane definition object. Optional
/// `pick: [x,y,z]` sets the origin along the plane; `x` sets the turn.
fn plane_origin(s: &Session, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let p_val = v.get("plane").ok_or_else(|| bad(cmd, "`plane` parameter required"))?;
    let world_pick = ["pick", "at", "point"].iter().find_map(|k| v.get(*k).and_then(vec3));
    let occurrence = match v.get("occurrence") {
        Some(o) => occurrence_id(s, Some(o), cmd)?,
        None => p_val
            .as_str()
            .map(|name| side_occurrence(s, name, world_pick, cmd))
            .unwrap_or_else(|| Ok(world_pick.map_or(0, |w| occurrence_at(s, w).unwrap_or(0))))?,
    };
    let key = p_val.as_str().and_then(|name| solidcraft_doc::construct::DatumRef::parse_key(name.trim())).map(|datum| datum.path);
    let (placement, t) = datum_placement(s, v, occurrence, key, cmd)?;
    let inv = solidcraft_doc::mat_inverse(&t).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let local = |p: Vec3| solidcraft_doc::apply_point(&inv, p);
    let component = component_of(s, occurrence);

    let plane_ref = match p_val {
        Value::String(name) => plane_side(s, name, occurrence, cmd)?,
        Value::Object(_) => serde_json::from_value(p_val.clone()).map_err(|e| bad(cmd, format!("invalid plane definition: {e}")))?,
        _ => return Err(bad(cmd, "`plane` must be a plane name (e.g. \"XY\", \"o:2/origin/XY\", \"Plane1\") or a plane definition object")),
    };

    let pick = world_pick.map(local);
    let x = x_param(s, v, component, &inv, cmd)?;
    let snap = Snap::Plane { plane: Box::new(plane_ref), pick, x };
    on_placement(s, snap, occurrence, placement, v, cmd)
}

/// The placement a plane or axis side is on, and that placement's frame in the world: the
/// `path` given, else the one the side's own datum key names, else the first placement of its
/// occurrence. The path is `None` for the first placement, where an occurrence alone says it.
fn datum_placement(s: &Session, v: &Value, occurrence: u64, key: Option<Vec<u64>>, cmd: &str) -> Result<(Option<Vec<u64>>, solidcraft_doc::Mat)> {
    let first = occurrence_path(s, occurrence);
    let given = given_path(s, v, cmd)?;
    if let Some(path) = given.as_ref().filter(|path| path.last() != Some(&occurrence)) {
        return Err(super::component::path_disagrees(cmd, path));
    }
    let path = given.or(key.filter(|path| path.last() == Some(&occurrence))).filter(|path| *path != first);
    let world = match &path {
        Some(path) => s.doc.path_placement(path).map(|(_, m)| m).ok_or_else(|| bad(cmd, "that occurrence path is not in the design"))?,
        None if occurrence == 0 => solidcraft_doc::IDENTITY,
        None => joints::occurrence_world(&s.doc, occurrence),
    };
    Ok((path, world))
}

/// The placement path a plane or axis snap's datum names, when it names one.
pub(super) fn datum_path(snap: &mut Snap) -> Option<&mut Vec<u64>> {
    match snap {
        Snap::Plane { plane, .. } => match plane.as_mut() {
            solidcraft_doc::PlaneRef::Datum { datum } => Some(&mut datum.path),
            _ => None,
        },
        Snap::Axis { axis, .. } => axis.datum_mut().map(|datum| &mut datum.path),
        _ => None,
    }
}

/// A plane or axis origin on `occurrence`, read on that occurrence's first placement as every
/// origin is, then put on the placement it was given on (`placement`): the copy of a part in a
/// sub-assembly placed more than once, as a face origin picked there is. The part's own datum
/// goes with it: named on the placement the side is on, it is the same on the part wherever a
/// joint moves that copy.
fn on_placement(s: &Session, mut snap: Snap, occurrence: u64, placement: Option<Vec<u64>>, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let first = occurrence_path(s, occurrence);
    let own = match datum_path(&mut snap).filter(|path| path.last() == Some(&occurrence)) {
        Some(path) => {
            path.clone_from(&first);
            true
        }
        None => false,
    };
    let o = settle(s, JointOrigin::new(occurrence, snap), v, cmd)?;
    let Some(path) = placement else { return Ok(o) };
    let (anchor, inside) = joints::origin_anchor(&s.doc, &path);
    if inside.is_empty() {
        return Ok(o);
    }
    let mut snap = o.snap;
    if own && let Some(datum) = datum_path(&mut snap) {
        *datum = path;
    }
    Ok(JointOrigin { occurrence: anchor, inside, snap })
}

/// A joint origin on an axis: a construction axis by name, a placement's datum key
/// ("o:2/origin/X"), the root's origin axes ("X"), or an axis definition object. Optional
/// `pick: [x,y,z]` sets the origin along the line; `x` sets the turn.
fn axis_origin(s: &Session, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let a_val = v.get("axis").ok_or_else(|| bad(cmd, "`axis` parameter required"))?;
    let world_pick = ["pick", "at", "point"].iter().find_map(|k| v.get(*k).and_then(vec3));
    let occurrence = match v.get("occurrence") {
        Some(o) => occurrence_id(s, Some(o), cmd)?,
        None => a_val
            .as_str()
            .map(|name| side_occurrence(s, name, world_pick, cmd))
            .unwrap_or_else(|| Ok(world_pick.map_or(0, |w| occurrence_at(s, w).unwrap_or(0))))?,
    };
    let key = a_val.as_str().and_then(|name| solidcraft_doc::construct::DatumRef::parse_key(name.trim())).map(|datum| datum.path);
    let (placement, t) = datum_placement(s, v, occurrence, key, cmd)?;
    let inv = solidcraft_doc::mat_inverse(&t).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let local = |p: Vec3| solidcraft_doc::apply_point(&inv, p);
    let component = component_of(s, occurrence);

    let axis_ref = match a_val {
        Value::String(name) => axis_side(s, name, occurrence, cmd)?,
        // A construction axis by name, as designs and scripts wrote it before it was kept by id
        // (#28953).
        Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("construction") && o.get("feature").is_none() => {
            let name = o.get("name").and_then(Value::as_str).ok_or_else(|| bad(cmd, "a construction axis needs its `feature` id"))?;
            axis_side(s, name, occurrence, cmd)?
        }
        Value::Object(_) => serde_json::from_value(a_val.clone()).map_err(|e| bad(cmd, format!("invalid axis definition: {e}")))?,
        _ => return Err(bad(cmd, "`axis` must be an axis name (e.g. \"Z\", \"o:2/origin/X\", \"Axis1\") or an axis definition object")),
    };

    let pick = world_pick.map(local);
    let x = x_param(s, v, component, &inv, cmd)?;
    let snap = Snap::Axis { axis: Box::new(axis_ref), pick, x };
    on_placement(s, snap, occurrence, placement, v, cmd)
}

/// A joint origin on a sketch point (`{sketch: id|name, point: "c1.center" | curve: "c1", occurrence?, path?, x?}`).
/// Handles `path` for parts inside repeated sub-assemblies the same way [`read_origin_param`] does.
fn sketch_origin_with_path(s: &Session, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let Some(path) = given_path(s, v, cmd)? else {
        return sketch_origin(s, v, cmd);
    };
    let (occurrence, inside) = joints::origin_anchor(&s.doc, &path);
    let mut on_part = if inside.is_empty() { v.clone() } else { in_first_placement(s, v, &path, cmd)? };
    if let Some(m) = on_part.as_object_mut() {
        m.remove("path");
        m.insert("occurrence".into(), json!(path.last().copied().unwrap_or(0)));
    }
    let o = sketch_origin(s, &on_part, cmd)?;
    Ok(if inside.is_empty() { o } else { JointOrigin { occurrence, inside, snap: o.snap } })
}

/// [`sketch_origin_with_path`] on one occurrence's own component.
fn sketch_origin(s: &Session, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let explicit_occ = match v.get("occurrence") {
        Some(o) if !o.is_null() => Some(occurrence_id(s, Some(o), cmd)?),
        _ => None,
    };
    let sk_val = v.get("sketch").ok_or_else(|| bad(cmd, "`sketch` parameter required"))?;
    let feat = match sk_val {
        Value::Number(n) => {
            let id = n.as_u64().ok_or_else(|| bad(cmd, "`sketch` must be a sketch id or name"))?;
            s.doc.feature(id).ok_or_else(|| bad(cmd, format!("no sketch feature {id}")))?
        }
        Value::String(name) if !name.is_empty() => {
            // By the one rule every name lookup follows (#11258, #28953): the occurrence's own
            // sketch, else the active component's; a name several sketches share is refused.
            let want_comp = explicit_occ.map(|occ| component_of(s, occ)).unwrap_or(s.active_component);
            let is_sketch = |f: &solidcraft_doc::Feature| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. });
            let named = s.doc.find_one_feature_in(name, Some(want_comp), is_sketch).map_err(|ids| {
                let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                bad(cmd, format!("several sketches are called `{name}` (ids {ids}): give the sketch's id or its occurrence"))
            })?;
            named.or_else(|| s.doc.find_feature(name)).ok_or_else(|| bad(cmd, format!("no sketch `{name}`")))?
        }
        _ => return Err(bad(cmd, "`sketch` must be a sketch id or name")),
    };
    if !matches!(feat.kind, solidcraft_doc::FeatureKind::Sketch { .. }) {
        return Err(bad(cmd, format!("feature `{}` is not a sketch", feat.name)));
    }
    let sketch = feat.id;
    let occurrence = match explicit_occ {
        Some(occ) => occ,
        None => {
            if feat.component == 0 {
                0
            } else {
                s.doc
                    .occurrence_of(feat.component)
                    .map(|o| o.id)
                    .ok_or_else(|| bad(cmd, format!("no occurrence for sketch `{}`'s component", feat.name)))?
            }
        }
    };
    let has_point = v.get("point").is_some_and(|p| !p.is_null());
    let has_curve = v.get("curve").is_some_and(|c| !c.is_null());
    if has_point && has_curve {
        return Err(bad(cmd, "a sketch origin takes `point` or `curve`, not both"));
    }
    let point = if let Some(p) = v.get("point").and_then(Value::as_str) {
        if p.is_empty() || p.len() > 512 {
            return Err(bad(cmd, "`point` must be a sketch point id (1 to 512 characters)"));
        }
        p.to_string()
    } else if let Some(c) = v.get("curve").and_then(Value::as_str) {
        if c.is_empty() || c.len() > 512 {
            return Err(bad(cmd, "`curve` must be a sketch curve id (1 to 512 characters)"));
        }
        let st = s.model.state();
        let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, format!("sketch `{}` has no solved geometry", feat.name)))?;
        let kind = ss
            .sketch
            .curve_index(c)
            .and_then(|i| ss.sketch.curves.get(i))
            .map(|cv| &cv.kind)
            .ok_or_else(|| bad(cmd, format!("sketch `{}` has no curve `{c}`", feat.name)))?;
        if !matches!(
            kind,
            solidcraft_doc::sketch::CurveKind::Circle { .. }
                | solidcraft_doc::sketch::CurveKind::Arc { .. }
                | solidcraft_doc::sketch::CurveKind::Ellipse { .. }
        ) {
            return Err(bad(cmd, format!("sketch curve `{c}` is not a circle, arc or ellipse")));
        }
        format!("{c}.center")
    } else {
        return Err(bad(cmd, "a sketch origin needs `point` (e.g. \"c1.center\", \"p1\") or `curve` (a circle, arc or ellipse id)"));
    };
    let t = if occurrence == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&s.doc, occurrence) };
    let inv = solidcraft_doc::mat_inverse(&t).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let component = component_of(s, occurrence);
    let x = x_param(s, v, component, &inv, cmd)?;
    let snap = Snap::SketchPoint { sketch, point, x };
    settle(s, JointOrigin::new(occurrence, snap), v, cmd)
}

/// A joint origin from parameters: a named origin, or a snap given in world coordinates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CircleOriginMode {
    End,
    EitherFacing,
    Axis,
}

pub(crate) fn origin_param(s: &Session, v: Option<&Value>, cmd: &str) -> Result<JointOrigin> {
    origin_param_with_options(s, v, cmd, CircleOriginMode::End)
}

/// [`origin_param`] for assembly constraints: when a `circle` origin is given with a `z` hint
/// (for example a 180° slot arc or blind-hole rim whose flat face normal points opposite the
/// cylinder's outward end axis), still keep a coaxial round face or exact circular edge axis
/// instead of degrading to a static point.
pub(crate) fn constraint_origin_param(s: &Session, v: Option<&Value>, cmd: &str) -> Result<JointOrigin> {
    origin_param_with_options(s, v, cmd, CircleOriginMode::EitherFacing)
}

fn origin_param_with_options(s: &Session, v: Option<&Value>, cmd: &str, circle_mode: CircleOriginMode) -> Result<JointOrigin> {
    let origin = read_origin_param(s, v, cmd, circle_mode)?;
    if persistent_alignment(&origin).is_some() {
        check_alignment_path(s, &origin, cmd)?;
    }
    Ok(origin)
}

fn read_origin_param(s: &Session, v: Option<&Value>, cmd: &str, circle_mode: CircleOriginMode) -> Result<JointOrigin> {
    let v = v.ok_or_else(|| bad(cmd, "joint origins `a` and `b` are required"))?;
    if let Some(m) = v.as_object() {
        crate::schema::joints::check_slot_faces(m).map_err(|e| bad(cmd, e))?;
    }
    if let Value::String(name) = v {
        if let Some(o) = s.doc.assembly.origins.iter().find(|o| &o.name == name) {
            return Ok(o.origin.clone());
        }
        if let Some(o) = origin_from_name(s, name, None, cmd)? {
            return Ok(o);
        }
        return Err(bad(cmd, format!("no joint origin `{name}`")));
    }
    let faces = crate::schema::joints::faces_param(v).map_err(|e| bad(cmd, e))?;
    // A sketch point origin given in object form.
    if v.get("sketch").is_some() {
        return sketch_origin_with_path(s, v, cmd);
    }
    // A plane or axis origin given in object form.
    if v.get("plane").is_some() {
        return plane_origin(s, v, cmd);
    }
    if v.get("axis").is_some() && v.get("edge").is_none() && v.get("point").is_none() {
        return axis_origin(s, v, cmd);
    }
    let world = ["face", "circle", "edge", "point"].iter().find_map(|k| v.get(*k).and_then(vec3));
    let world = world.or_else(|| v.get("frame").and_then(|f| f.get("origin")).and_then(vec3));
    // A between-faces origin is placed by its first face's point.
    let world = world.or_else(|| faces.map(|[at, _]| at));
    let Some(PickedPlacement { path, source_body }) = picked_placement(s, v, world, cmd)? else {
        // A part given by its occurrence alone, with a pick on a later copy of the sub-assembly
        // it is in (#31387): the pick is read where the part's first placement has it, and the
        // origin is kept with the copy's path.
        if let (Some(named), Some(world)) = (v.get("occurrence"), world) {
            let id = occurrence_id(s, Some(named), cmd)?;
            let later = |path: &Vec<u64>| path.last() == Some(&id) && !joints::origin_anchor(&s.doc, path).1.is_empty();
            if let Some(path) = placement_at(s, world).filter(later) {
                let on_part = in_first_placement(s, v, &path, cmd)?;
                let o = origin_on_part(s, &on_part, cmd, circle_mode)?;
                // Kept with the copy's path, as a pick that names its placement is, so it resolves
                // on the copy picked, not on the part's first placement.
                let (occurrence, inside) = joints::origin_anchor(&s.doc, &path);
                return Ok(JointOrigin { occurrence, inside, snap: o.snap });
            }
        }
        return origin_on_part(s, v, cmd, circle_mode).map_err(|e| nested_pick_hint(s, v, world, e, cmd, circle_mode));
    };
    let (occurrence, inside) = joints::origin_anchor(&s.doc, &path);
    // Validate and resolve any `snap` on a between-faces origin whose placement is a repeated
    // sub-assembly copy before projecting points into the part's first placement.
    let mut named_inner_snap: Option<Snap> = None;
    if faces.is_some()
        && let Some(snap_val) = v.get("snap").filter(|val| !val.is_null())
    {
        match snap_val {
            Value::String(name) if !inside.is_empty() => {
                if let Some(found) = s.doc.assembly.origins.iter().find(|o| &o.name == name) {
                    if found.origin.occurrence != occurrence || found.origin.inside != inside {
                        return Err(bad(cmd, "between-faces `snap` must be on the same occurrence"));
                    }
                    if matches!(found.origin.snap, Snap::BetweenFaces { .. }) {
                        return Err(bad(cmd, "between-faces `snap` cannot nest another `faces` origin"));
                    }
                    named_inner_snap = Some(found.origin.snap.clone());
                }
            }
            Value::Object(m) => {
                if let Some(snap_path) = m.get("path").filter(|p| !p.is_null()) {
                    let last = snap_path.as_array().and_then(|ids| ids.last()).cloned();
                    let id = occurrence_id(s, m.get("occurrence").or(last.as_ref()), cmd)?;
                    if super::component::occurrence_path(s, snap_val, id, cmd)? != path {
                        return Err(bad(cmd, "between-faces `snap` must be on the same occurrence"));
                    }
                }
            }
            _ => {}
        }
    }
    let mut on_part = if inside.is_empty() { v.clone() } else { in_first_placement(s, v, &path, cmd)? };
    if let Some(m) = on_part.as_object_mut() {
        m.remove("path");
        m.insert("occurrence".into(), json!(path.last().copied().unwrap_or(0)));
        if let Some(src) = source_body {
            m.insert("body".into(), json!(src));
        }
        if named_inner_snap.is_some() {
            m.remove("snap");
        } else if let Some(sm) = m.get_mut("snap").and_then(Value::as_object_mut) {
            sm.remove("path");
        }
    }
    // A part in a sub-assembly placed more than once is found on its first placement, then the
    // origin goes on the copy it was picked on (#11426).
    let mut o = origin_on_part(s, &on_part, cmd, circle_mode)?;
    if let Some(inner) = named_inner_snap
        && let Snap::BetweenFaces { snap, .. } = &mut o.snap
    {
        *snap = Some(Box::new(inner));
        joints::resolve_origin(&s.doc, &s.model.state(), &o).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(if inside.is_empty() { o } else { JointOrigin { occurrence, inside, snap: o.snap } })
}

/// An origin refused on the `occurrence` it names, picked on a part placed inside that
/// occurrence (a sub-assembly's part): the refusal names that part and the `occurrence` and
/// `path` it is found by, once that origin is checked to be read there. Nothing else changes: the
/// origin is still refused, not put on the part inside.
fn nested_pick_hint(s: &Session, v: &Value, world: Option<Vec3>, e: EngineError, cmd: &str, circle_mode: CircleOriginMode) -> EngineError {
    let EngineError::BadParams { msg, .. } = &e else { return e };
    let (Some(world), Some(given)) = (world, v.get("occurrence")) else { return e };
    let Ok(given) = occurrence_id(s, Some(given), cmd) else { return e };
    let Some(path) = placement_at(s, world).filter(|path| is_strictly_inside(path, given)).or_else(|| placement_inside(s, given, world)) else {
        return e;
    };
    let Some(&inner) = path.last() else { return e };
    let mut on_inner = v.clone();
    if let Some(m) = on_inner.as_object_mut() {
        m.insert("occurrence".into(), json!(inner));
        m.insert("path".into(), json!(path));
    }
    if origin_param_with_options(s, Some(&on_inner), cmd, circle_mode).is_err() {
        return e;
    }
    let ids = path.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
    bad(
        cmd,
        format!(
            "{msg}; the pick [{}, {}, {}] is on occurrence {inner} ({}), placed inside occurrence {given}: pass `occurrence: {inner}, path: [{ids}]`",
            world.x,
            world.y,
            world.z,
            occurrence_name(s, inner),
        ),
    )
}

/// Resolve the optional inner `snap` of a between-faces origin on `occurrence`, forbidding
/// nested between-faces references and references on another occurrence.
fn read_inner_snap(s: &Session, snap_val: &Value, occurrence: u64, cmd: &str) -> Result<Snap> {
    if let Value::String(name) = snap_val {
        if name.is_empty() {
            return Err(bad(cmd, "`snap` must not be empty"));
        }
        let inner = if let Some(o) = s.doc.assembly.origins.iter().find(|o| &o.name == name) {
            o.origin.clone()
        } else if let Some(o) = origin_from_name(s, name, Some(occurrence), cmd)? {
            o
        } else {
            return Err(bad(cmd, format!("no joint origin `{name}`")));
        };
        if !inner.inside.is_empty() || inner.occurrence != occurrence {
            return Err(bad(cmd, "between-faces `snap` must be on the same occurrence"));
        }
        if matches!(inner.snap, Snap::BetweenFaces { .. }) {
            return Err(bad(cmd, "between-faces `snap` cannot nest another `faces` origin"));
        }
        return Ok(inner.snap);
    }
    let Some(map) = snap_val.as_object() else {
        return Err(bad(cmd, "`snap` must be a joint origin name or an origin object"));
    };
    if map.contains_key("faces") || map.contains_key("snap") {
        return Err(bad(cmd, "between-faces `snap` cannot nest another `faces` origin"));
    }
    if let Some(snap_path) = map.get("path").filter(|p| !p.is_null()) {
        let last = snap_path.as_array().and_then(|ids| ids.last()).cloned();
        let id = occurrence_id(s, map.get("occurrence").or(last.as_ref()), cmd)?;
        let resolved = super::component::occurrence_path(s, snap_val, id, cmd)?;
        let (anchor, inner_inside) = joints::origin_anchor(&s.doc, &resolved);
        if !inner_inside.is_empty() || anchor != occurrence {
            return Err(bad(cmd, "between-faces `snap` must be on the same occurrence"));
        }
    }
    if let Some(occ_val) = map.get("occurrence").filter(|o| !o.is_null())
        && occurrence_id(s, Some(occ_val), cmd)? != occurrence
    {
        return Err(bad(cmd, "between-faces `snap` must be on the same occurrence"));
    }
    let mut inner_val = snap_val.clone();
    if let Some(m) = inner_val.as_object_mut() {
        m.remove("path");
        m.insert("occurrence".into(), json!(occurrence));
    }
    let inner = read_origin_param(s, Some(&inner_val), cmd, CircleOriginMode::End)?;
    if !inner.inside.is_empty() || inner.occurrence != occurrence {
        return Err(bad(cmd, "between-faces `snap` must be on the same occurrence"));
    }
    if matches!(inner.snap, Snap::BetweenFaces { .. }) {
        return Err(bad(cmd, "between-faces `snap` cannot nest another `faces` origin"));
    }
    Ok(inner.snap)
}

/// [`origin_param`] for a snap on one occurrence's own component, read at its first placement.
fn origin_on_part(s: &Session, v: &Value, cmd: &str, circle_mode: CircleOriginMode) -> Result<JointOrigin> {
    let allow_opposite_circle_axis = circle_mode == CircleOriginMode::EitherFacing;
    // A face given by its name, as `model.faces` lists it.
    if let Some((what, name)) = ["face", "circle"].iter().find_map(|k| v.get(*k).and_then(Value::as_str).map(|n| (*k, n))) {
        return origin_by_name(s, v, what, name, cmd, circle_mode);
    }
    let faces = crate::schema::joints::faces_param(v).map_err(|e| bad(cmd, e))?;
    let pick = ["face", "circle", "edge", "point"].iter().find_map(|k| v.get(*k).and_then(vec3).map(|p| (*k, p)));
    let (what, world) = match (pick, faces, v.get("frame")) {
        (Some(x), _, _) => x,
        (None, Some([at, _]), _) => ("faces", at),
        (None, None, Some(f)) => ("frame", f.get("origin").and_then(vec3).ok_or_else(|| bad(cmd, "`frame` needs origin and z"))?),
        (None, None, None) => {
            return Err(bad(cmd, "a joint origin needs face, circle, edge, point, plane, axis or frame [x, y, z], or a face's name"));
        }
    };
    if matches!(what, "edge" | "frame" | "point" | "faces")
        && v.get("x").is_some_and(|x| x.get("reference").is_some() || x.get("planar_face").is_some())
    {
        return Err(bad(cmd, "secondary axis alignment requires a face, circle, plane or axis origin"));
    }
    let occurrence = match v.get("occurrence") {
        Some(o) => occurrence_id(s, Some(o), cmd)?,
        None => occurrence_at(s, world).ok_or_else(|| bad(cmd, "no body there"))?,
    };
    // World → the component's own coordinates.
    let t = if occurrence == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&s.doc, occurrence) };
    let inv = solidcraft_doc::mat_inverse(&t).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let local = |p: Vec3| solidcraft_doc::apply_point(&inv, p);
    let local_dir = |d: Vec3| solidcraft_doc::apply_vector(&inv, d);
    let component = component_of(s, occurrence);
    let st = s.model.state();
    let mut rim_centre: Option<Vec3> = None;
    let snap = match what {
        "face" | "circle" => {
            let pick = local(world);
            if what == "circle" {
                rim_centre = joints::torus_flat_rim_centre(&s.doc, &st, component, pick);
            }
            let x = x_param(s, v, component, &inv, cmd)?;
            if let Some(centre) = rim_centre {
                let z = given_z(v, &local_dir, cmd)?;
                if let Some(Snap::CircleCenter { pick, face, end, past_chamfer, .. }) =
                    joints::round_ends_at(&s.doc, &st, component, centre, z).into_iter().next()
                {
                    Snap::CircleCenter { pick, face, end, past_chamfer, x }
                } else if let Some(Snap::Axis { axis, pick, .. }) = joints::round_edge_axis_at(&s.doc, &st, component, centre, z) {
                    Snap::Axis { axis, pick, x }
                } else {
                    Snap::CircleCenter { pick: centre, face: None, end: None, past_chamfer: false, x }
                }
            } else {
                // The face's name, which it is found by from then on (a circle's is its wall's).
                let mut face = joints::face_name_at(&s.doc, &st, component, pick, what == "circle");
                if what == "circle" && face.as_deref().is_some_and(|n| joints::face_is_off_surface_torus(&s.doc, &st, component, pick, n)) {
                    face = None;
                }
                let face_is_round = face.as_deref().is_some_and(|n| joints::face_is_round(&s.doc, &st, component, pick, n));
                if circle_mode == CircleOriginMode::Axis && (what == "circle" || face_is_round) {
                    let axis = given_z(v, &local_dir, cmd)?;
                    // A wall pick takes its own axis directly. A circular rim or centre pick may
                    // identify a wall by its end, but the joint keeps the wall, not the end.
                    let wall = face.filter(|_| face_is_round).or_else(|| {
                        joints::round_ends_at(&s.doc, &st, component, pick, axis)
                            .into_iter()
                            .find_map(|snap| if let Snap::CircleCenter { face, .. } = snap { face } else { None })
                    });
                    let snap = if let Some(wall) = wall {
                        joints::round_face_axis(&s.doc, &st, component, pick, &wall, x).map_err(|e| bad(cmd, e.to_string()))?
                    } else {
                        let mut snap = joints::round_edge_axis_at(&s.doc, &st, component, pick, axis)
                            .ok_or_else(|| bad(cmd, "pick a cylindrical wall or a circular edge"))?;
                        if let Snap::Axis { x: alignment, .. } = &mut snap {
                            *alignment = x;
                        }
                        snap
                    };
                    return settle(s, JointOrigin::new(occurrence, snap), v, cmd);
                }
                // A circle given by its centre, where no round face lies (#393): the round end centred
                // there, by its face's name and its end's, before the nearest wall (or a flat face
                // holding the rim) could take it and keep only the pick (which would not follow the
                // hole as the part changes).
                let centred = if what == "circle" && !face_is_round {
                    let z = given_z(v, &local_dir, cmd)?;
                    joints::round_ends_at(&s.doc, &st, component, pick, z).into_iter().next()
                } else {
                    None
                };
                match centred {
                    Some(Snap::CircleCenter { pick, face, end, past_chamfer, .. }) => Snap::CircleCenter { pick, face, end, past_chamfer, x },
                    _ => {
                        let round = what == "circle" || face_is_round;
                        if round {
                            Snap::CircleCenter { pick, face, end: None, past_chamfer: false, x }
                        } else {
                            Snap::FaceCenter { pick, face, x, mesh_centre: false }
                        }
                    }
                }
            }
        }
        "faces" => {
            let [wa, wb] = faces.ok_or_else(|| bad(cmd, "`faces` must be two points, one on each face: [[x, y, z], [x, y, z]]"))?;
            let (la, lb) = (local(wa), local(wb));
            let picked = |at| joints::between_face_pick(&s.doc, &st, component, at).map_err(|err| bad(cmd, err.to_string()));
            let inner = match v.get("snap") {
                None | Some(Value::Null) => None,
                Some(snap_val) => Some(Box::new(read_inner_snap(s, snap_val, occurrence, cmd)?)),
            };
            let (a, b) = (picked(la)?, picked(lb)?);
            // The two flat ends of a round part: centred on its axis, not at the picks' midpoint,
            // which lies off the axis wherever the ends were clicked (#29653).
            let inner = inner.or_else(|| joints::between_round_axis(&s.doc, &st, component, &a, &b).map(Box::new));
            // The two flat ends of any other extruded profile: at their centre (#32214).
            let inner = inner.or_else(|| joints::between_prism_ends(&s.doc, &st, component, &a, &b).map(Box::new));
            Snap::BetweenFaces { a, b, snap: inner }
        }
        "edge" => {
            let (on, corner) = (v.get("on").and_then(vec3).map(local), v.get("corner").and_then(vec3).map(local));
            let snap = joints::edge_snap(&s.doc, &st, component, local(world), on, corner);
            match given_z(v, &local_dir, cmd)? {
                None => snap.map_err(|e| bad(cmd, e.to_string()))?,
                // An edge or a corner picked as it is (z given): it follows the edge by name with
                // that z, or, where it can't be (no planar face beside it, no names), stays a
                // point there as before.
                Some(z) => {
                    let at = corner.unwrap_or(local(world));
                    let point = Snap::Point { point: at, z: Some(z), x: None, slot_faces: None };
                    let followed = snap.ok().map(|snap| joints::edge_axis(&s.doc, &st, component, snap, z));
                    let o = followed.map(|snap| JointOrigin::new(occurrence, snap)).filter(|o| same_frame(s, o, at, z, false));
                    return Ok(o.unwrap_or(JointOrigin::new(occurrence, point)));
                }
            }
        }
        "point" => {
            let z = v.get("z").and_then(direction3).map(local_dir);
            let x = match v.get("x") {
                None | Some(Value::Null) => None,
                Some(x) => Some(direction3(x).map(local_dir).ok_or_else(|| bad(cmd, "a point origin's `x` is a direction [x, y, z]"))?),
            };
            // An x along z (or no direction at all) would leave the frame's turn to chance.
            if let Some(x) = x
                && (!x.is_finite() || x.cross(z.unwrap_or(Vec3::Z)).len() <= 1e-9 * x.len().max(1.0))
            {
                return Err(bad(cmd, "a point origin's `x` must be a direction off its z axis"));
            }
            let slot_faces = v
                .get("slot_faces")
                .filter(|f| !f.is_null())
                .map(|f| serde_json::from_value(f.clone()).map_err(|_| bad(cmd, "`slot_faces` needs three face names")))
                .transpose()?;
            Snap::Point { point: local(world), z, x, slot_faces }
        }
        _ => {
            let f = v.get("frame").cloned().unwrap_or_default();
            let z = f.get("z").and_then(direction3).ok_or_else(|| bad(cmd, "`frame` needs a z axis"))?;
            Snap::Frame { origin: local(world), z: local_dir(z), x: f.get("x").and_then(direction3).map(local_dir) }
        }
    };
    let o = JointOrigin::new(occurrence, snap);
    // A round edge's centre with the z it was picked with: its end, by name, where that is the
    // frame it shows; else a point there as before. A pick on the rim or the wall stands for the
    // centre of that end, as it does without z: the frame is looked for there, not at the pick.
    if what == "circle"
        && let Some(z) = given_z(v, &local_dir, cmd)?
    {
        let picked = local(world);
        let at = rim_centre.or_else(|| picked_end_centre(s, &o, picked, z)).unwrap_or(picked);
        if let Snap::CircleCenter { x: Some(x @ (XRef::Reference { .. } | XRef::Planar { .. })), .. } = &o.snap {
            // This reference cannot become a point or a captured direction during centre recovery.
            let settled_wall = settle(s, o.clone(), v, cmd).ok();
            if let Some(kept) = settled_wall.as_ref().filter(|kept| same_frame(s, kept, at, z, false)) {
                return Ok(kept.clone());
            }
            let candidates: Vec<JointOrigin> = joints::round_ends_at(&s.doc, &st, component, at, Some(z))
                .into_iter()
                .filter_map(|snap| match snap {
                    Snap::CircleCenter { pick, face: Some(face), end, past_chamfer, .. } => {
                        let snap = Snap::CircleCenter { pick, face: Some(face), end, past_chamfer, x: Some(x.clone()) };
                        settle(s, JointOrigin::new(occurrence, snap), v, cmd).ok()
                    }
                    _ => None,
                })
                .collect();
            if let Some(kept) = candidates.iter().find(|kept| same_frame(s, kept, at, z, false)) {
                return Ok(kept.clone());
            }
            if allow_opposite_circle_axis
                && let Some(kept) = settled_wall
                    .filter(|kept| same_frame(s, kept, at, z, true))
                    .or_else(|| candidates.into_iter().find(|kept| same_frame(s, kept, at, z, true)))
            {
                return Ok(kept);
            }
            let Some(Snap::CircleCenter { pick, face: Some(face), end, past_chamfer, .. }) =
                joints::round_ends_at(&s.doc, &st, component, at, Some(z)).into_iter().next()
            else {
                return Err(bad(cmd, "secondary axis alignment needs a persistent round origin"));
            };
            let snap = Snap::CircleCenter { pick, face: Some(face), end, past_chamfer, x: Some(x.clone()) };
            let kept = settle(s, JointOrigin::new(occurrence, snap), v, cmd)?;
            if !same_frame(s, &kept, at, z, allow_opposite_circle_axis) {
                return Err(bad(cmd, "the round origin does not keep the requested axis and centre"));
            }
            return Ok(kept);
        }
        // The turn the point gave, kept.
        let explicit_x = match &o.snap {
            Snap::CircleCenter { x, .. } => x.clone(),
            _ => None,
        };
        let point = Snap::Point { point: at, z: Some(z), x: None, slot_faces: None };
        let px = joints::resolve_origin(&s.doc, &st, &JointOrigin::new(occurrence, point.clone())).ok().map(|m| Vec3::new(m[0][0], m[0][1], m[0][2]));
        let turn = |snap: Snap| match (snap, px) {
            (Snap::CircleCenter { pick, face, end, past_chamfer, x: None }, Some(x)) => {
                Snap::CircleCenter { pick, face, end, past_chamfer, x: Some(XRef::Dir(x)) }
            }
            (Snap::Axis { axis, pick, x: None }, Some(x)) => Snap::Axis { axis, pick, x: Some(XRef::Dir(x)) },
            (snap, _) => snap,
        };
        let by_wall = settle(s, JointOrigin::new(occurrence, turn(o.snap.clone())), v, cmd).ok();
        let by_centres: Vec<JointOrigin> = joints::round_ends_at(&s.doc, &st, component, at, Some(z))
            .into_iter()
            .filter_map(|snap| settle(s, JointOrigin::new(occurrence, turn(snap)), v, cmd).ok())
            .collect();
        let exact = by_wall
            .as_ref()
            .filter(|o| same_frame(s, o, at, z, false))
            .cloned()
            .or_else(|| by_centres.iter().find(|o| same_frame(s, o, at, z, false)).cloned());
        if let Some(found) = exact {
            return Ok(found);
        }
        if allow_opposite_circle_axis {
            let coaxial = by_wall
                .filter(|o| same_frame(s, o, at, z, true))
                .or_else(|| by_centres.into_iter().find(|o| same_frame(s, o, at, z, true)))
                .or_else(|| {
                    let Snap::Axis { axis, pick, .. } = joints::round_edge_axis_at(&s.doc, &st, component, at, Some(z))? else { return None };
                    let snap = Snap::Axis { axis, pick, x: explicit_x.clone().or_else(|| px.map(XRef::Dir)) };
                    settle(s, JointOrigin::new(occurrence, snap), v, cmd).ok().filter(|o| same_frame(s, o, at, z, true))
                });
            if let Some(found) = coaxial {
                return Ok(found);
            }
        }
        return Ok(JointOrigin::new(occurrence, point));
    }
    let secondary_axis = matches!(&o.snap, Snap::CircleCenter { x: Some(XRef::Reference { .. } | XRef::Planar { .. }), .. });
    match settle(s, o, v, cmd) {
        Ok(o) => Ok(o),
        // A circle given by its centre, where no face lies (#393): that end of the cylinder, by
        // its face's name and its end's (a face without a name: the point and axis there).
        Err(e) if what == "circle" => {
            let at = rim_centre.unwrap_or_else(|| local(world));
            let x = x_param(s, v, component, &inv, cmd)?;
            for snap in joints::round_ends_at(&s.doc, &st, component, at, None) {
                let Snap::CircleCenter { pick, face, end, past_chamfer, .. } = snap else { continue };
                let candidate = Snap::CircleCenter { pick, face, end, past_chamfer, x: x.clone() };
                if let Ok(settled) = settle(s, JointOrigin::new(occurrence, candidate), v, cmd) {
                    return Ok(settled);
                }
            }
            // A hole that opens into a cross bore has a circle at one end only: that end, by name,
            // so the origin follows the hole and not a point (#34468). Only when that end is the
            // circle asked for: under a curved mouth the one circle is the hole's floor.
            if let Some(face) = joints::face_name_at(&s.doc, &st, component, at, true)
                && let Some(Snap::CircleCenter { pick, face, end, past_chamfer, .. }) = joints::single_rim_end(&s.doc, &st, component, at, &face)
                && let Ok(settled) =
                    settle(s, JointOrigin::new(occurrence, Snap::CircleCenter { pick, face, end, past_chamfer, x: x.clone() }), v, cmd)
                && same_place(s, &settled, at)
            {
                return Ok(settled);
            }
            if secondary_axis {
                return Err(e);
            }
            if allow_opposite_circle_axis
                && let Some(Snap::Axis { axis, pick, .. }) = joints::round_edge_axis_at(&s.doc, &st, component, at, None)
                && let Ok(settled) = settle(s, JointOrigin::new(occurrence, Snap::Axis { axis, pick, x: x.clone() }), v, cmd)
            {
                return Ok(settled);
            }
            let snap = circle_centre(s, occurrence, at).ok_or(e)?;
            settle(s, JointOrigin::new(occurrence, snap), v, cmd)
        }
        Err(e) => Err(e),
    }
}

/// An origin's `z` (world), in its component's coordinates.
fn given_z(v: &Value, local_dir: &dyn Fn(Vec3) -> Vec3, cmd: &str) -> Result<Option<Vec3>> {
    match v.get("z") {
        None | Some(Value::Null) => Ok(None),
        Some(z) => direction3(z)
            .filter(|z| z.is_finite() && z.len() > 1e-9)
            .map(|z| Some(local_dir(z)))
            .ok_or_else(|| bad(cmd, "`z` is a direction [x, y, z]")),
    }
}

/// The centre of the round end a `circle` pick on a round face's rim or wall stands for (the end
/// nearer the pick, component coordinates). `None` where the pick is an end's centre already, or
/// not on a round face.
fn picked_end_centre(s: &Session, o: &JointOrigin, pick: Vec3, z: Vec3) -> Option<Vec3> {
    let Snap::CircleCenter { face: Some(face), end, past_chamfer, .. } = &o.snap else { return None };
    let st = s.model.state();
    let component = component_of(s, o.occurrence);
    if !joints::face_is_round(&s.doc, &st, component, pick, face) || !joints::round_ends_at(&s.doc, &st, component, pick, Some(z)).is_empty() {
        return None;
    }
    let wall = Snap::CircleCenter { pick, face: Some(face.clone()), end: end.clone(), past_chamfer: *past_chamfer, x: None };
    let m = joints::resolve_origin(&s.doc, &st, &JointOrigin::new(o.occurrence, wall)).ok()?;
    Some(Vec3::new(m[3][0], m[3][1], m[3][2]))
}

/// Whether origin `o` resolves, now, to a frame at `at` (component coordinates).
pub(super) fn same_place(s: &Session, o: &JointOrigin, at: Vec3) -> bool {
    joints::resolve_origin(&s.doc, &s.model.state(), o).is_ok_and(|m| Vec3::new(m[3][0], m[3][1], m[3][2]).dist(at) <= 1e-6 * at.len().max(100.0))
}

/// Whether origin `o` resolves, now, to the frame at `at` with z along `z` (component coordinates;
/// or opposite `z` when `allow_opposite` is true) that its pick showed.
fn same_frame(s: &Session, o: &JointOrigin, at: Vec3, z: Vec3, allow_opposite: bool) -> bool {
    let Ok(m) = joints::resolve_origin(&s.doc, &s.model.state(), o) else { return false };
    let (o, oz) = (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]));
    o.dist(at) <= 1e-6 * at.len().max(100.0)
        && z.normalized().is_some_and(|z| {
            let d = oz.dot(z);
            if allow_opposite { d.abs() > 1.0 - 1e-9 } else { d > 1.0 - 1e-9 }
        })
}

/// What a reply says of a `face` pick (`v`, given as the parameter `key`) that lies on the border of
/// the face its origin `o` took: the other faces there, whose origins are elsewhere or face another
/// way, and how to name the one meant. A point there names none of them, and which one is taken says
/// nothing of the one meant (#18255). `None` for a pick inside its face, or where every face there
/// gives the same origin (a disc's wall and its flat end).
fn border_pick(s: &Session, key: &str, v: Option<&Value>, o: &JointOrigin) -> Option<String> {
    let given = v?.get("face").and_then(vec3)?;
    let (Snap::FaceCenter { pick, face: Some(face), .. } | Snap::CircleCenter { pick, face: Some(face), .. }) = &o.snap else { return None };
    // The pick and its face are the part's, which a sub-assembly may place (`JointOrigin::inside`).
    let (st, component) = (s.model.state(), component_of(s, o.part()));
    let mut others = joints::face_names_holding(&s.doc, &st, component, *pick);
    if !others.contains(face) {
        return None;
    }
    let m = joints::resolve_origin(&s.doc, &st, o).ok()?;
    let (at, z) = (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]));
    others.retain(|name| name != face);
    others.retain(|name| {
        let (pick, face) = (*pick, Some(name.clone()));
        let round = joints::face_is_round(&s.doc, &st, component, pick, name);
        let snap = if round {
            Snap::CircleCenter { pick, face, end: None, past_chamfer: false, x: None }
        } else {
            Snap::FaceCenter { pick, face, x: None, mesh_centre: false }
        };
        let other = JointOrigin { snap, ..o.clone() };
        joints::resolve_origin(&s.doc, &st, &other).is_ok() && !same_frame(s, &other, at, z, false)
    });
    if others.is_empty() {
        return None;
    }
    let others = others.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    Some(format!(
        "{key}: the point [{}, {}, {}] is on the border between faces: `{face}` was taken, but it is on {others} too; pick inside the face you \
         mean, or give its name",
        given.x, given.y, given.z
    ))
}

/// [`border_pick`] for each side a joint command was given, `a` and `b`.
fn border_picks(s: &Session, p: &Value, a: Option<&JointOrigin>, b: Option<&JointOrigin>) -> Vec<String> {
    [("a", a), ("b", b)].into_iter().filter_map(|(key, o)| border_pick(s, key, p.get(key), o?)).collect()
}

/// The longest face name a joint origin takes. A face that cuts split and merged keeps the names
/// of the faces around it (`<name>#[<name>,…]`): several hundred characters on a part a text or
/// a pattern of holes was cut through.
pub(crate) const MAX_FACE_NAME: usize = 16_384;

/// The component an occurrence places (0 for the root, or an unknown occurrence).
pub(crate) fn component_of(s: &Session, occurrence: u64) -> u64 {
    if occurrence == 0 { 0 } else { s.doc.occurrences.iter().find(|o| o.id == occurrence).map_or(0, |o| o.component) }
}

/// A joint origin on a face given by its name (`face: "<name>"`: its centre; `circle: "<name>"`:
/// a round end of it), on `body?`, of `occurrence?` (default: the first occurrence of the
/// face's component).
fn origin_by_name(s: &Session, v: &Value, what: &str, name: &str, cmd: &str, circle_mode: CircleOriginMode) -> Result<JointOrigin> {
    if name.is_empty() || name.len() > MAX_FACE_NAME {
        return Err(bad(cmd, format!("a face name is 1…{MAX_FACE_NAME} characters")));
    }
    let st = s.model.state();
    let (component, pick) = joints::named_face_spot(&s.doc, &st, str_(v, "body"), name).map_err(|why| {
        if s.doc.assembly.origins.iter().any(|o| o.name == name) {
            bad(cmd, format!("`{name}` is a joint origin: pass it as the whole origin, not as a `{what}` name"))
        } else {
            bad(cmd, why)
        }
    })?;
    let occurrence = match v.get("occurrence") {
        Some(o) => occurrence_id(s, Some(o), cmd)?,
        None if component == 0 => 0,
        None => {
            s.doc.occurrence_of(component).map(|o| o.id).ok_or_else(|| bad(cmd, format!("face `{name}` is on a component with no occurrence")))?
        }
    };
    if component_of(s, occurrence) != component {
        return Err(bad(cmd, format!("face `{name}` is not on that occurrence's component")));
    }
    let t = if occurrence == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&s.doc, occurrence) };
    let inv = solidcraft_doc::mat_inverse(&t).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let x = x_param(s, v, component, &inv, cmd)?;
    let face = Some(name.to_string());
    let round = what == "circle" || joints::face_is_round(&s.doc, &st, component, pick, name);
    let snap = if circle_mode == CircleOriginMode::Axis && round {
        joints::round_face_axis(&s.doc, &st, component, pick, name, x).map_err(|e| bad(cmd, e.to_string()))?
    } else if round {
        Snap::CircleCenter { pick, face, end: None, past_chamfer: false, x }
    } else {
        Snap::FaceCenter { pick, face, x, mesh_centre: false }
    };
    settle(s, JointOrigin::new(occurrence, snap), v, cmd)
}

/// A new joint origin checked: `end?` (a circle's end, by the name of the face across its rim
/// there) set, and the end it takes named so it keeps it; refused when it doesn't resolve.
fn settle(s: &Session, mut o: JointOrigin, v: &Value, cmd: &str) -> Result<JointOrigin> {
    let st = s.model.state();
    let component = component_of(s, o.occurrence);
    if let Some(value) = v.get("past_chamfer") {
        let flag = value.as_bool().ok_or_else(|| bad(cmd, "`past_chamfer` must be true or false"))?;
        let Snap::CircleCenter { past_chamfer, .. } = &mut o.snap else {
            return Err(bad(cmd, "`past_chamfer` is for a round origin (`circle`)"));
        };
        *past_chamfer = flag;
    }
    if let Some(want) = v.get("end") {
        let want = want
            .as_str()
            .filter(|n| !n.is_empty() && n.len() <= MAX_FACE_NAME)
            .ok_or_else(|| bad(cmd, "`end` is the name of a face a round end lies on"))?;
        let Snap::CircleCenter { end, .. } = &mut o.snap else { return Err(bad(cmd, "`end` is for a round origin (`circle`)")) };
        *end = Some(want.to_string());
        let names = joints::end_faces(&s.doc, &st, component, &o.snap);
        if !names.iter().any(|n| n == want) {
            let msg = if names.is_empty() {
                format!("the round face doesn't end on face `{want}` (it has no circular end face)")
            } else {
                format!("the round face doesn't end on face `{want}` (its ends lie on: {})", names.join(", "))
            };
            return Err(bad(cmd, msg));
        }
    }
    let m = joints::resolve_origin(&s.doc, &st, &o).map_err(|e| bad(cmd, e.to_string()))?;
    // A replay may supply the original point after the slot changed. Save the current
    // rim's position and outward normal for readers that only understand a fixed point.
    if let Snap::Point { slot_faces: Some(_), point, z, .. } = &mut o.snap {
        *point = Vec3::new(m[3][0], m[3][1], m[3][2]);
        *z = Some(Vec3::new(m[2][0], m[2][1], m[2][2]));
    }
    // A named wall is initially picked at its surface spot, which can be halfway down the
    // bore. Keep the selected flat seat as the fallback pick if its named end later goes away.
    if let Snap::CircleCenter { pick, past_chamfer: true, .. } = &mut o.snap {
        *pick = Vec3::new(m[3][0], m[3][1], m[3][2]);
    }
    joints::pin_end(&s.doc, &st, component, &mut o.snap);
    // A face or circle given no `x` keeps the x it has now, so its frame doesn't turn as the face
    // tilts.
    o.snap = o.snap.with_frame_x(Vec3::new(m[0][0], m[0][1], m[0][2]));
    // A datum side given no pick keeps the origin it took now: the solve re-lays it onto the
    // datum as the datum is then, instead of mapping the datum through the side's own current
    // frame, which would move the side again on every solve.
    o.snap = o.snap.with_datum_pick(Vec3::new(m[3][0], m[3][1], m[3][2]));
    Ok(o)
}

/// A joint origin's x reference (its turn about z): `x: [x, y, z]` (a direction, world), `x:
/// "<face name>"`, or `x: {face: [x, y, z]}` (the face of the origin's component there, world).
fn x_param(s: &Session, v: &Value, component: u64, inv: &solidcraft_doc::Mat, cmd: &str) -> Result<Option<XRef>> {
    let st = s.model.state();
    let named = |name: &str| -> Result<Option<XRef>> {
        joints::named_face_spot(&s.doc, &st, None, name).map_err(|why| bad(cmd, format!("`x`: {why}")))?;
        Ok(Some(XRef::Face { face: name.to_string(), pick: None }))
    };
    let wrong = || bad(cmd, "`x` is a direction [x, y, z], a face's name, or {face: [x, y, z]}");
    match v.get("x") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) if !name.is_empty() && name.len() <= MAX_FACE_NAME => named(name),
        Some(o @ Value::Object(_)) if o.get("reference").is_some() || o.get("planar_face").is_some() => {
            let x = serde_json::from_value::<XRef>(o.clone()).map_err(|e| bad(cmd, format!("`x`: {e}")))?;
            if !x.is_finite() {
                return Err(bad(cmd, "invalid secondary alignment reference"));
            }
            Ok(Some(x))
        }
        Some(o @ Value::Object(_)) => match o.get("face") {
            Some(Value::String(name)) if !name.is_empty() && name.len() <= MAX_FACE_NAME => named(name),
            Some(p) => {
                let pick = vec3(p).map(|p| solidcraft_doc::apply_point(inv, p)).ok_or_else(wrong)?;
                let face = joints::face_name_at(&s.doc, &st, component, pick, false).ok_or_else(|| bad(cmd, "`x`: no named face there"))?;
                Ok(Some(XRef::Face { face, pick: Some(pick) }))
            }
            None => Err(wrong()),
        },
        Some(d) => {
            let d = direction3(d).filter(|d| d.is_finite() && d.len() > 1e-9).ok_or_else(wrong)?;
            Ok(Some(XRef::Dir(solidcraft_doc::apply_vector(inv, d))))
        }
    }
}

/// The round end of a cylindrical or conical face of the occurrence's bodies centred at `pick`: a
/// point on its axis there, pointing out of that end (as picking its circular edge gives).
fn circle_centre(s: &Session, occurrence: u64, pick: Vec3) -> Option<Snap> {
    let component = if occurrence == 0 { 0 } else { s.doc.occurrences.iter().find(|o| o.id == occurrence)?.component };
    let st = s.model.state();
    if let Some(c) =
        st.bodies.iter().filter(|b| s.doc.model_body_component(b) == component).find_map(|b| solidcraft_doc::kernel::cylinder_end_at(&b.body, pick))
    {
        let along = (pick - c.axis_point).dot(c.axis);
        let (at, dir) = if (along - c.start).abs() <= (c.end - along).abs() { (c.start, -1.0) } else { (c.end, 1.0) };
        return Some(Snap::Point { point: c.axis_point + c.axis * at, z: Some(c.axis * dir), x: None, slot_faces: None });
    }
    let mut best: Option<(f64, Vec3, Vec3)> = None;
    for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == component && !b.body.is_mesh()) {
        let size = b.body.size();
        let tol = (size * 1e-3).max(1e-3);
        let rim_tol = (size * 1e-6).max(1e-6);
        for f in 0..b.body.face_count() {
            let Some((c, half_angle)) = solidcraft_doc::kernel::cone_face(&b.body, f) else { continue };
            let tan_h = half_angle.det_tan();
            let v = pick - c.axis_point;
            let along = v.dot(c.axis);
            let radial = (v - c.axis * along).len();
            for (at, dir) in [(c.start, -1.0), (c.end, 1.0)] {
                if at * tan_h <= rim_tol || (dir < 0.0 && (c.end - c.start).abs() <= rim_tol) {
                    continue;
                }
                let off = radial + (along - at).abs();
                if off <= tol && best.is_none_or(|(bo, ..)| off < bo) {
                    best = Some((off, c.axis_point + c.axis * at, c.axis * dir));
                }
            }
        }
    }
    best.map(|(_, point, z)| Snap::Point { point, z: Some(z), x: None, slot_faces: None })
}

pub(crate) fn joint_id(s: &Session, v: Option<&Value>, cmd: &str) -> Result<u64> {
    let key = match v {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, "`joint` must be an id or a name")),
    };
    let id = if let Some(Value::Number(number)) = v {
        number.as_u64().filter(|id| s.doc.assembly.joints.iter().any(|joint| joint.id == *id))
    } else {
        joint_id_by_text(s, &key, cmd)?
    };
    id.ok_or_else(|| bad(cmd, format!("no joint `{key}`")))
}

/// Only a missing joint lets the Browser try a joint origin of the same name. An ambiguous reference stays an error.
pub(super) fn joint_id_by_text(s: &Session, key: &str, cmd: &str) -> Result<Option<u64>> {
    unique_reference(
        cmd,
        "joint",
        key,
        s.doc.assembly.joints.iter().filter(|joint| joint.id.to_string() == key || joint.name == key).map(|joint| (joint.id, joint.id)),
    )
}

/// A joint value: numbers are degrees for angles and mm for distances; text is an expression.
pub(crate) fn value(s: &Session, v: &Value, angle: bool, cmd: &str) -> Result<f64> {
    let kind = if angle { Kind::Angle } else { Kind::Length };
    // A number out of range says so, rather than that it is not a number (#9625).
    let e = match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9).map(|x| x.to_string()),
        Value::String(t) => Some(t.clone()),
        _ => None,
    }
    .ok_or_else(|| bad(cmd, format!("a joint value {}", crate::params::expr_problem(Some(v)))))?;
    let x = crate::cmd::features::typed_value(&s.doc, &e, kind).map_err(|e| bad(cmd, e.to_string()))?;
    // An expression gets the bound a number has, or the design would save and not open again.
    if x.abs() >= solidcraft_doc::format::MAX_REAL {
        return Err(bad(cmd, "values must be within ±1e9"));
    }
    Ok(x)
}

/// What `p` gives for `key`, or `None` when it is left out or is blank text: a field emptied in a
/// dialog means its default, not an expression to refuse (#28018).
fn filled<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| !matches!(v, Value::String(t) if t.trim().is_empty()))
}

/// Lateral offsets are evaluated once and stored as finite distances, like the dialog's X/Y.
fn lateral_value(s: &Session, v: &Value, cmd: &str) -> Result<f64> {
    let distance = value(s, v, false, cmd)?;
    if distance.is_finite() && distance.abs() < 1e9 { Ok(distance) } else { Err(bad(cmd, "lateral offsets must be finite and smaller than 1e9 mm")) }
}

/// The expression a number was typed as, kept so the joint follows the parameters it names
/// (`None` for a plain number, or for text that names no parameter, such as `"5 mm"`).
pub(super) fn typed(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(t)) if !solidcraft_doc::expr::references(t).is_empty() => Some(t.trim().to_string()),
        _ => None,
    }
}

/// The expressions among `values` (or `value`), by index.
fn value_exprs(p: &Value) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = match (p.get("values"), p.get("value")) {
        (Some(Value::Array(a)), _) => a.iter().map(|v| typed(Some(v))).collect(),
        (_, Some(v)) => vec![typed(Some(v))],
        _ => Vec::new(),
    };
    while out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    out
}

/// The expressions among `limits`' minimums and maximums, by value index (#20242).
fn limit_exprs(p: &Value) -> Vec<[Option<String>; 2]> {
    let mut out: Vec<[Option<String>; 2]> = match p.get("limits") {
        // A pair given one end sets no limit (limits_param leaves it out), so it keeps no expression.
        Some(Value::Array(a)) => a
            .iter()
            .map(|l| match (l.get(0), l.get(1)) {
                (Some(_), Some(_)) => [typed(l.get(0)), typed(l.get(1))],
                _ => [None, None],
            })
            .collect(),
        _ => Vec::new(),
    };
    while out.last().is_some_and(|l| l == &[None, None]) {
        out.pop();
    }
    out
}

/// `values` as given: a `null` says the same as leaving it out.
fn given_values(p: &Value) -> Option<&Value> {
    p.get("values").filter(|v| !v.is_null())
}

fn values_param(s: &Session, p: &Value, kind: JointKind, cmd: &str) -> Result<Vec<f64>> {
    let n = kind.dofs().len();
    // `values` is a list, or a lone number or text read as a list of one; `null` is left out. A
    // `value` beside a `values` that is no list (and no single value) wins, as it always did. What
    // cannot be read as a value (`""`, a boolean, an object) is refused when there is no `value`.
    let list: Vec<Value> = match given_values(p) {
        Some(Value::Array(a)) => a.clone(),
        // A `value` beside a `values` that is no list wins, as it always did: both a lone number
        // and `""`, a boolean or an object go to the value.
        Some(_) if p.get("value").is_some() => vec![p.get("value").cloned().unwrap_or(Value::Null)],
        // A lone number or non-blank text is read as a list of one.
        Some(v @ (Value::Number(_) | Value::String(_))) if !filled_text(v) => vec![v.clone()],
        // What cannot be read as a value, with no `value` to fall back on.
        Some(v) => {
            return Err(bad(
                cmd,
                format!("`values` must be a list, a number or text; a single value can go in `value` ({})", crate::params::expr_problem(Some(v))),
            ));
        }
        None => match p.get("value") {
            Some(v) => vec![v.clone()],
            None => Vec::new(),
        },
    };
    if list.len() > n {
        return Err(bad(cmd, format!("a {kind:?} joint has {n} values ({})", kind.dofs().join(", "))));
    }
    let mut out = vec![0.0; n];
    for (i, v) in list.iter().enumerate() {
        if let Some(slot) = out.get_mut(i) {
            *slot = value(s, v, kind.is_angle(i), cmd)?;
        }
    }
    Ok(out)
}

/// Whether `v` is blank text (`""`), which is not a value: `values: ""` alone is refused, while a
/// `value` beside it wins (as any `values` that is not a list does).
fn filled_text(v: &Value) -> bool {
    matches!(v, Value::String(t) if t.trim().is_empty())
}

fn limit_pair(s: &Session, lo: &Value, hi: &Value, angle: bool, cmd: &str) -> Result<(f64, f64)> {
    let lo = value(s, lo, angle, cmd)?;
    let hi = value(s, hi, angle, cmd)?;
    if lo > hi {
        return Err(bad(cmd, "joint limit minimum must not exceed maximum"));
    }
    Ok((lo, hi))
}

fn limits_param(s: &Session, p: &Value, kind: JointKind, cmd: &str) -> Result<Vec<Option<(f64, f64)>>> {
    let n = kind.dofs().len();
    let mut out = vec![None; n];
    if let Some(Value::Array(a)) = p.get("limits") {
        if a.len() > n {
            return Err(bad(cmd, "more limits than values"));
        }
        for (i, l) in a.iter().enumerate() {
            if let (Some(lo), Some(hi)) = (l.get(0), l.get(1))
                && let Some(slot) = out.get_mut(i)
            {
                *slot = Some(limit_pair(s, lo, hi, kind.is_angle(i), cmd)?);
            }
        }
    }
    Ok(out)
}

/// Refuses a joint side on a mirrored occurrence, or on a part reached through one.
fn not_placed_by_mirror(s: &Session, side: &JointOrigin, cmd: &str) -> Result<()> {
    for id in std::iter::once(side.occurrence).chain(side.inside.iter().copied()) {
        super::component::mirror::placed_by_mirror(s, id, cmd)?;
    }
    Ok(())
}

/// A joint's two origins on different occurrences (joint.create and joint.edit). Several parts as
/// bodies of one component (a multi-body STEP import, #1239) say how to get two components.
fn check_sides(s: &Session, a: &JointOrigin, b: &JointOrigin, cmd: &str) -> Result<()> {
    use joints::Inside;
    // Where each side is in a linked subassembly, as the solver takes it.
    let inside = if s.doc.links.is_empty() { Vec::new() } else { s.doc.sides_inside(&[a, b]) };
    let (on_a, on_b) = (inside.first().copied().unwrap_or(Inside::Outside), inside.get(1).copied().unwrap_or(Inside::Outside));
    check_sides_inside(&s.doc, a, b, on_a, on_b, cmd)
}

fn check_sides_inside(doc: &Document, a: &JointOrigin, b: &JointOrigin, on_a: joints::Inside, on_b: joints::Inside, cmd: &str) -> Result<()> {
    use joints::Inside;
    let named = |occurrence: u64| doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.name.clone()).unwrap_or_default();
    if let Some(top) = [on_a, on_b].into_iter().find_map(|on| match on {
        Inside::Elsewhere { top } => Some(top),
        _ => None,
    }) {
        return Err(bad(
            cmd,
            format!(
                "an origin is on a second place of a component that the joints of the flexible occurrence `{}` move: a joint here can be made to its first place only",
                named(top)
            ),
        ));
    }
    if a.occurrence == b.occurrence {
        // Two occurrences inside one occurrence of a linked subassembly: the joints a flexible
        // one has from its linked design can move them apart; what those joints do not move, and
        // everything inside a rigid one, moves with the occurrence as one.
        match (on_a, on_b) {
            (Inside::Moved { copy: x, .. }, Inside::Moved { copy: y, .. }) if x != y => return Ok(()),
            (Inside::Moved { .. }, Inside::With { .. }) | (Inside::With { .. }, Inside::Moved { .. }) => return Ok(()),
            (Inside::Moved { .. }, Inside::Moved { .. }) => {
                return Err(bad(
                    cmd,
                    "both origins are on components that one joint of the linked subassembly moves together: they can't move against each other",
                ));
            }
            (Inside::With { top }, Inside::With { .. }) => {
                let flexible = doc.links.values().filter_map(|link| link.tree.as_ref()).any(|tree| tree.flexible.contains_key(&top));
                return Err(bad(
                    cmd,
                    if flexible {
                        "both origins are on components that the joints of this flexible occurrence do not move: they move with it as one"
                    } else {
                        "both origins are inside one rigid occurrence of a linked subassembly, which moves as one: make it flexible (component.link_mode) to join them"
                    },
                ));
            }
            _ => {}
        }
        return Err(bad(
            cmd,
            "a joint needs two different occurrences: both origins are on one component; give each part a component of its own first \
             (component.from_bodies)",
        ));
    }
    Ok(())
}

/// A path already joins the two sides, including paths through grounded occurrences.
fn closes_loop(s: &Session, j: &Joint) -> bool {
    let mut at: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for joint in s.doc.assembly.joints.iter().filter(|j| !j.suppressed).take(joints::MAX_JOINTS) {
        at.entry(joint.a.occurrence).or_default().push(joint.b.occurrence);
        at.entry(joint.b.occurrence).or_default().push(joint.a.occurrence);
    }
    // The solver fixes the root and every grounded occurrence in the same world frame.
    for o in s.doc.occurrences.iter().filter(|o| o.grounded) {
        at.entry(0).or_default().push(o.id);
        at.entry(o.id).or_default().push(0);
    }
    let mut seen = BTreeSet::from([j.a.occurrence]);
    let mut pending = vec![j.a.occurrence];
    while let Some(occ) = pending.pop() {
        if occ == j.b.occurrence {
            return true;
        }
        for other in at.get(&occ).into_iter().flatten() {
            if seen.insert(*other) {
                pending.push(*other);
            }
        }
    }
    false
}

/// Either side sits on a plane or axis snap (a datum, a construction feature, an origin alias):
/// the joint anchors its part to that geometry.
fn datum_sided(j: &Joint) -> bool {
    matches!(j.a.snap, Snap::Plane { .. } | Snap::Axis { .. }) || matches!(j.b.snap, Snap::Plane { .. } | Snap::Axis { .. })
}

/// Adds joint `j` to the design and solves, for `joint.create` and the other commands that make
/// a joint. Its sides and its starting values are settled here, and the reply is
/// `joint.create`'s whichever command made it, its warnings starting with `picked`, those of its
/// picks ([`border_pick`]).
fn add_joint(s: &mut Session, mut j: Joint, p: &Value, picked: Vec<String>, cmd: &str) -> Result<Value> {
    if s.doc.assembly.joints.len() >= 10_000 {
        return Err(EngineError::Other("too many joints".into()));
    }
    // A side on an occurrence inside a linked subassembly names it through the subassembly's
    // occurrence: the occurrence inside is every occurrence's of the subassembly.
    j.a = s.doc.through_subassembly(&j.a);
    j.b = s.doc.through_subassembly(&j.b);
    check_sides(s, &j.a, &j.b, cmd)?;
    // A mirror places its occurrence after the joints are solved, so a joint to one would not hold.
    for side in [&j.a, &j.b] {
        not_placed_by_mirror(s, side, cmd)?;
    }
    let match_kind = if cmd == "joint.create" {
        match (
            bool_(p, "match_planar_faces") == Some(true),
            bool_(p, "match_round_faces") == Some(true),
            bool_(p, "match_tangent_faces") == Some(true),
        ) {
            (true, false, false) => Some(JointKind::Planar),
            (false, true, false) => Some(JointKind::Cylindrical),
            (false, false, true) => Some(JointKind::LineOnPlane),
            (false, false, false) => None,
            _ => return Err(bad(cmd, "choose one face matching mode")),
        }
    } else {
        None
    };
    let match_faces = match_kind.is_some();
    let fixed_face = match_kind.map(|kind| match_face_origins(s, &mut j, p, kind, cmd)).transpose()?;
    // Relations, constraints and loop-closing typed joints start where their parts are. A typed joint in
    // an open chain keeps its usual initial values; explicitly supplied values also keep theirs.
    // A joint on a plane or axis side anchors its part to that geometry: it starts where its
    // parts are too, so the part keeps its place on the plane (or along the axis) instead of
    // jumping to the geometry's origin.
    if given_values(p).is_none() && p.get("value").is_none() && (match_faces || j.starts_where_it_is() || closes_loop(s, &j) || datum_sided(&j)) {
        if let Some(q) = joints::relation_values(&s.doc, &s.model.state(), &j) {
            j.values = q;
        } else if match_faces {
            return Err(bad(cmd, "the selected faces could not be matched"));
        }
    }
    // It starts at its values inside its limits. A value moved to a limit moves the part as it
    // is joined, which the answer says.
    let mut q = j.values.clone();
    q.resize(j.kind.dofs().len(), 0.0);
    joints::clamp(&j, &mut q);
    let round = |v: f64| (v * 1e6).round() / 1e6;
    // As the reply shows them: a value that is not a number reads as null, and null is null.
    let same = |a: f64, b: f64| a == b || (a.is_nan() && b.is_nan());
    let mut warnings = picked;
    let clamped: Vec<String> = named_value_list(&j, &q)
        .iter()
        .zip(named_value_list(&j, &j.values))
        .filter(|(now, was)| !same(now.value, was.value))
        .map(|(now, was)| {
            let unit = match now.unit {
                ValueUnit::Deg => "deg",
                ValueUnit::Mm => "mm",
            };
            let [lo, hi] = now.limits.unwrap_or([f64::NAN; 2]);
            format!(
                "{} {} starts at {} {unit}, inside its limits [{}, {}], not at {} {unit}: the part moved there as it was joined",
                j.name,
                now.name,
                round(now.value),
                round(lo),
                round(hi),
                round(was.value)
            )
        })
        .collect();
    warnings.extend(clamped);
    j.values = q;
    let id = j.id;
    let name = j.name.clone();
    // A new joint starts shown, even if a stale visibility entry came from an older design.
    s.visibility.hidden_joints.retain(|h| *h != id);
    // Where every part stood before the joint, and started the timeline, for the capture of the
    // move it makes.
    let before: Vec<(u64, solidcraft_doc::Mat)> = s.doc.occurrences.iter().map(|o| (o.id, o.transform)).collect();
    let starts: BTreeMap<u64, solidcraft_doc::Mat> = s.doc.occurrences.iter().filter_map(|o| Some((o.id, o.base_transform?))).collect();
    s.doc_mut().assembly.joints.push(j);
    let mut sol = if let Some((origin, _)) = &fixed_face
        && match_kind == Some(JointKind::LineOnPlane)
    {
        // Line on plane stores the plane first. The selected stationary side may instead
        // be the cylinder; prefer that occurrence when solving its floating group.
        reexpress(s);
        recouple(s);
        #[cfg(test)]
        solve_counts::record(joints::Analysis::DegreesOfFreedom);
        let sol = joints::solve_preferring_anchor(&s.doc, &s.model.state(), origin.occurrence);
        apply_solution(s, &sol, true);
        sol
    } else {
        resolve(s)
    };
    if !match_faces && sol.conflicts.iter().any(|(c, ..)| *c == id) && close_by_half_turn(s, id, &sol) {
        sol = resolve(s);
    }
    if let Some((origin, before)) = fixed_face {
        let after = s.doc.origin_world(&s.model.state(), &origin).map_err(|e| bad(cmd, e.to_string()))?;
        let conflicts = sol.conflicts.iter().any(|(c, ..)| *c == id)
            || sol.conflict_details.iter().any(|detail| detail.joints.iter().any(|(joint, _)| *joint == id))
            || sol.errors.iter().any(|(joint, ..)| *joint == id);
        if conflicts || after.iter().flatten().zip(before.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-8) {
            return Err(bad(cmd, "the selected faces cannot be matched while the fixed component stays in place"));
        }
    }
    // Welded parts are fixed to each other: a joint whose loop through a weld can't close would
    // pull them apart, and is refused (the design goes back as after any failed command).
    if let Some(weld) = pulled_apart_weld(s, &sol, id) {
        return Err(EngineError::Other(format!(
            "{name} would pull apart the parts {weld} welds, which are fixed to each other: suppress or delete {weld} first"
        )));
    }
    // Between two grounded parts it can't hold unless they already meet: say so, and how to let
    // it place one of them (#12867). Parts that already meet where it puts them list nothing.
    if sol.conflicts.iter().any(|(c, ..)| *c == id)
        && let Some(why) = s.doc.assembly.joints.iter().find(|j| j.id == id).and_then(|j| joints::both_held(&s.doc, j))
    {
        warnings.push(format!("{name}: {why}; unground one to let the joint place it"));
    }
    // Between two parts of one import it moves nothing until they are unlocked (#40329). A rigid
    // joint asks for no motion.
    if let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id && j.kind != JointKind::Rigid)
        && let Some(why) = s.doc.locked_together(j.a.occurrence, j.b.occurrence)
    {
        warnings.push(format!("{name}: {why}"));
    }
    // A joint that moved parts captures the move at once and holds from that point of the
    // timeline: the features before it keep the parts where they were (#26617).
    let moved: Vec<(u64, solidcraft_doc::Mat)> = before
        .into_iter()
        .filter(|(occ, was)| {
            s.doc
                .occurrences
                .iter()
                .any(|o| o.id == *occ && o.transform.iter().flatten().zip(was.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-9))
        })
        .collect();
    let marker = if !moved.is_empty() && bool_(p, "capture").unwrap_or(false) {
        // The solve moved each part's start along with it. The marker records that move, so a
        // part an earlier marker placed starts where it did, or the move would count twice. A move
        // a marker can't record stays in the start, or it would be kept nowhere.
        for (id, was) in &moved {
            if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == *id)
                && crate::occurrences::captured_delta_move(*id, was, &o.transform).is_some()
            {
                o.base_transform = starts.get(id).copied();
            }
        }
        super::component::capture_now(s, &moved, &[id], &[id])?
    } else {
        None
    };
    reply(cmd, JointAddedResult { solved: solve_report(&sol, p), joint: id, name, marker, warnings, param_warnings: Vec::new() })
}

/// A line whose supporting geometry is a named cylindrical wall, not its rim.
fn is_model_round_wall_axis(snap: &Snap) -> bool {
    matches!(snap, Snap::Axis { axis, .. } if matches!(axis.as_ref(),
        joints::AxisRef::Target(joints::AxisTarget::Geo { geo: solidcraft_doc::construct::GeoRef::Face { name: Some(_), .. } })))
}

/// A line taken from the round geometry itself (not a named datum or an explicit frame).
fn is_model_round_axis(snap: &Snap) -> bool {
    matches!(
        snap,
        Snap::Axis { axis, .. } if matches!(
            axis.as_ref(),
            joints::AxisRef::Target(joints::AxisTarget::Geo {
                geo: solidcraft_doc::construct::GeoRef::Face { .. } | solidcraft_doc::construct::GeoRef::Edge { .. }
            })
        )
    )
}

/// Set the facing for the nearest match of two face origins and the signed gap for planar
/// faces. Keep the reference frame to check that the solve does not move the fixed side.
fn match_face_origins(s: &Session, j: &mut Joint, p: &Value, kind: JointKind, cmd: &str) -> Result<(JointOrigin, solidcraft_doc::Mat)> {
    let planar = kind == JointKind::Planar;
    let tangent = kind == JointKind::LineOnPlane;
    let is_plane = |snap: &Snap| matches!(snap, Snap::FaceCenter { .. });
    let fits = match kind {
        JointKind::Planar => is_plane(&j.a.snap) && is_plane(&j.b.snap),
        JointKind::Cylindrical => is_model_round_axis(&j.a.snap) && is_model_round_axis(&j.b.snap),
        JointKind::LineOnPlane => {
            (is_plane(&j.a.snap) && is_model_round_wall_axis(&j.b.snap)) || (is_plane(&j.b.snap) && is_model_round_wall_axis(&j.a.snap))
        }
        _ => false,
    };
    if j.kind != kind || !fits {
        return Err(bad(
            cmd,
            match kind {
                JointKind::Planar => "`match_planar_faces` needs a planar joint between two planar faces",
                JointKind::LineOnPlane => "`match_tangent_faces` needs a line on plane joint between a planar face and a cylindrical wall",
                _ => "`match_round_faces` needs a cylindrical joint between two round references",
            },
        ));
    }
    if ["offset_x", "offset_y", "angle"].iter().any(|key| filled(p, key).is_some())
        || persistent_alignment(&j.a).is_some()
        || persistent_alignment(&j.b).is_some()
        || (!planar && ["a", "b"].iter().any(|side| p[*side].get("x").is_some_and(|x| !x.is_null())))
    {
        return Err(bad(cmd, "face matching uses only a normal offset and the two face references"));
    }
    let st = s.model.state();
    let fixed = (j.a.clone(), s.doc.origin_world(&st, &j.a).map_err(|e| bad(cmd, e.to_string()))?);
    if tangent && !is_plane(&j.a.snap) {
        std::mem::swap(&mut j.a, &mut j.b);
    }
    let a = s.doc.origin_world(&st, &j.a).map_err(|e| bad(cmd, e.to_string()))?;
    let b = s.doc.origin_world(&st, &j.b).map_err(|e| bad(cmd, e.to_string()))?;
    // Express B in A's resolved frame: its Z direction and position along A's normal
    // determine the closest facing and which side receives a positive gap.
    let inverse = solidcraft_doc::mat_inverse(&a).ok_or_else(|| bad(cmd, "joint origin transform"))?;
    let relative = solidcraft_doc::mat_mul(&inverse, &b);
    if tangent {
        // The axis sits one radius plus the surface gap from the plane. Choose its current
        // side; Flip picks the other side. Store the gap, so radius changes stay tangent.
        let radius = s.doc.origin_radius(&st, &j.b).map_err(|e| bad(cmd, e.to_string()))?;
        j.constraint = Some(joints::Constraint::Tangent);
        j.exprs.offset.get_or_insert_with(|| format!("{} mm", j.offset));
        j.flip ^= relative[3][2] < -1e-9;
        j.offset = if j.flip { -(radius + j.offset) } else { radius + j.offset };
        j.angle = 0.0;
        return Ok(fixed);
    }
    // Two axis origins mate aligned, whereas two face origins mate opposed.
    j.flip ^= if planar { relative[2][2] > 0.0 } else { relative[2][2] < 0.0 };
    j.angle = 0.0;
    if planar && relative[3][2] < -1e-9 {
        j.offset = -j.offset;
        j.exprs.offset = j.exprs.offset.take().map(|expr| format!("-({})", solidcraft_doc::expr::without_formula_marker(&expr)));
    }
    Ok(fixed)
}

/// The weld (`W1`, from its joint's name `W1 weld`) on a loop through joint `id` that does not close, if
/// any. Either may close the loop, whichever the solve reaches last: the weld's joint conflicting
/// with `id` on its loop, or `id` conflicting on a loop that steps across a weld (the loop's
/// details list the design's own joints only, so the weld is found by the two parts it joins
/// standing side by side on the loop).
fn pulled_apart_weld(s: &Session, sol: &joints::Solution, id: u64) -> Option<String> {
    if s.doc.welds.is_empty() || sol.conflicts.is_empty() {
        return None;
    }
    let welds = s.doc.weld_joints(&s.model.state(), &s.doc.rigid_group_joints());
    let weld = |w: &joints::Joint| w.name.strip_suffix(" weld").unwrap_or(&w.name).to_owned();
    for d in sol.conflict_details.iter().filter(|d| d.joint == id || d.joints.iter().any(|(j, _)| *j == id)) {
        if let Some(w) = welds.iter().find(|w| w.id == d.joint) {
            return Some(weld(w));
        }
        let ring = d.occurrences.iter().map(|(o, _)| *o);
        let steps: Vec<(u64, u64)> = ring.clone().zip(ring.cycle().skip(1)).collect();
        let crosses =
            |w: &&joints::Joint| steps.iter().any(|&(x, y)| (x, y) == (w.a.occurrence, w.b.occurrence) || (y, x) == (w.a.occurrence, w.b.occurrence));
        if let Some(w) = welds.iter().find(crosses) {
            return Some(weld(w));
        }
    }
    None
}

/// Sets of angle values a new loop-closing joint tries a half turn round, at most.
const HALF_TURN_TRIALS: usize = 16;

/// A new joint that closes a loop is met from where the loop's parts sit. Where its parts only
/// meet with one of them turned a half turn about a joint on the way between them (a second
/// planar joint mating two faces that point the same way, #10331), the loop solve starts at a
/// pose turned exactly away and sees no way round, and the joint is left as a conflict. As the
/// first joint of a chain moves its part into place, turn the new joint's own angle, each angle
/// on the shortest joint path between its two parts, or one of each, a half turn, and keep the
/// first that meets it with no new conflict or error elsewhere than `before` had (stored, for
/// the caller's resolve). False, and nothing changed, when none does. Values a motion link or an
/// expression sets, and turns their limits stop short, are left alone. `joint.edit` does the same
/// for a joint it places again (#9687).
fn close_by_half_turn(s: &mut Session, id: u64, before: &joints::Solution) -> bool {
    let asm = &s.doc.assembly;
    let Some(new) = asm.joints.iter().find(|j| j.id == id) else { return false };
    let (from, to) = (new.a.occurrence, new.b.occurrence);
    // Breadth first over the other joints, from A's occurrence to B's.
    let mut reached: BTreeMap<u64, Option<usize>> = BTreeMap::from([(from, None)]);
    let mut frontier = vec![from];
    while !frontier.is_empty() && !reached.contains_key(&to) {
        let mut next = Vec::new();
        for at in frontier {
            for (k, j) in asm.joints.iter().enumerate().filter(|(_, j)| j.id != id && !j.suppressed) {
                let other = if j.a.occurrence == at {
                    j.b.occurrence
                } else if j.b.occurrence == at {
                    j.a.occurrence
                } else {
                    continue;
                };
                if let std::collections::btree_map::Entry::Vacant(e) = reached.entry(other) {
                    e.insert(Some(k));
                    next.push(other);
                }
            }
        }
        frontier = next;
    }
    let mut path = Vec::new();
    let mut at = to;
    while let Some(Some(k)) = reached.get(&at).copied() {
        let Some(j) = asm.joints.get(k) else { break };
        path.push(k);
        at = if j.a.occurrence == at { j.b.occurrence } else { j.a.occurrence };
    }
    let linked: BTreeSet<(u64, usize)> = asm.links.iter().map(|l| (l.b, l.ib)).collect();
    // The angle values that may turn: on the path, and the new joint's own (turned exactly
    // away about its axis, its own value sees no way round either).
    let angles = |ks: &[usize]| -> Vec<(usize, usize)> {
        ks.iter()
            .filter_map(|k| asm.joints.get(*k).map(|j| (*k, j)))
            .flat_map(|(k, j)| (0..j.kind.dofs().len()).filter(move |i| j.kind.is_angle(*i)).map(move |i| (k, j, i)))
            .filter(|(_, j, i)| j.exprs.value(*i).is_none() && !linked.contains(&(j.id, *i)))
            .map(|(k, _, i)| (k, i))
            .collect()
    };
    let own = asm.joints.iter().position(|j| j.id == id).map(|k| angles(&[k])).unwrap_or_default();
    let mut trials: Vec<Vec<(usize, usize)>> = own.iter().map(|v| vec![*v]).collect();
    for v in angles(&path) {
        trials.push(vec![v]);
        trials.extend(own.iter().map(|w| vec![v, *w]));
    }
    trials.truncate(HALF_TURN_TRIALS);
    let st = s.model.state();
    'trial: for turns in trials {
        let mut doc = (*s.doc).clone();
        for (k, i) in turns {
            let Some(j) = doc.assembly.joints.get_mut(k) else { continue 'trial };
            j.values.resize(j.kind.dofs().len(), 0.0);
            let Some(q) = j.values.get(i).copied() else { continue 'trial };
            let mut turned = j.values.clone();
            if let Some(slot) = turned.get_mut(i) {
                *slot = q + std::f64::consts::PI;
            }
            joints::clamp(j, &mut turned);
            if turned.get(i).is_none_or(|v| (v - q - std::f64::consts::PI).abs() > 1e-9) {
                continue 'trial;
            }
            j.values = turned;
        }
        let sol = joints::solve_holding_with_analysis(&doc, &st, &BTreeMap::new(), joints::Analysis::Placement);
        if sol.conflicts.len() < before.conflicts.len() && !sol.conflicts.iter().any(|(c, ..)| *c == id) && sol.errors.len() <= before.errors.len() {
            s.doc_mut().assembly.joints = doc.assembly.joints;
            return true;
        }
    }
    false
}

fn joint_origin(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.origin";
    let export_frame = match p.get("export_frame") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`export_frame` must be true or false")),
    };
    let origin = origin_param(s, Some(p), cmd)?;
    let warnings = border_pick(s, "face", Some(p), &origin).into_iter().collect();
    let name = match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => (1..).map(|k| format!("Joint Origin{k}")).find(|n| !s.doc.assembly.origins.iter().any(|o| &o.name == n)).unwrap_or_default(),
    };
    if s.doc.assembly.origins.iter().any(|o| o.name == name) {
        return Err(bad(cmd, format!("there is already a joint origin `{name}`")));
    }
    // An earlier placement may have taken its origin with it, leaving the name free again.
    s.visibility.hidden_joint_origins.retain(|hidden| *hidden != name);
    s.doc_mut().assembly.origins.push(NamedOrigin { name: name.clone(), origin, export_frame });
    reply(cmd, MakeJointOriginResult { origin: name, warnings, param_warnings: Vec::new() })
}

fn kind_param(p: &Value, cmd: &str) -> Result<JointKind> {
    str_(p, "type")
        .and_then(JointKind::parse)
        .ok_or_else(|| bad(cmd, "`type` must be rigid, revolute, slider, cylindrical, pin_slot, planar, ball, parallel, perpendicular, angle, point_on_plane, point_on_line or line_on_plane"))
}

fn new_joint_name(s: &Session, p: &Value, kind: JointKind) -> String {
    str_(p, "name").map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| automatic_joint_name(&s.doc, kind), str::to_string)
}

/// What an automatic name of a joint of this type has in front of its number: `Rigid Joint`.
const fn automatic_name_prefix(kind: JointKind) -> &'static str {
    match kind {
        JointKind::Rigid => "Rigid Joint",
        JointKind::Revolute => "Revolute Joint",
        JointKind::Slider => "Slider Joint",
        JointKind::Cylindrical => "Cylindrical Joint",
        JointKind::PinSlot => "Pin_slot Joint",
        JointKind::Planar => "Planar Joint",
        JointKind::Ball => "Ball Joint",
        JointKind::Parallel => "Parallel Joint",
        JointKind::Perpendicular => "Perpendicular Joint",
        JointKind::Angle => "Angle Joint",
        JointKind::PointOnPlane => "Point_on_plane Joint",
        JointKind::PointOnLine => "Point_on_line Joint",
        JointKind::LineOnPlane => "Line_on_plane Joint",
    }
}

/// The name a joint of this type gets when none is given: its type and the first number no joint
/// has behind it (`Rigid Joint1`).
pub fn automatic_joint_name(doc: &Document, kind: JointKind) -> String {
    let prefix = automatic_name_prefix(kind);
    let names: std::collections::BTreeSet<_> = doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    let number = (1..=doc.assembly.joints.len().saturating_add(1)).find(|n| !names.contains(format!("{prefix}{n}").as_str())).unwrap_or(1);
    format!("{prefix}{number}")
}

/// The number and any copy suffixes in the automatic name for this particular joint or rule.
/// The Browser can translate the prefix without changing the name scripts and designs use.
pub fn automatic_joint_suffix(name: &str, kind: JointKind, rule: Option<joints::Constraint>) -> Option<&str> {
    let rest = match rule {
        Some(c) => name.strip_prefix(constraint::default_name_prefix(c).as_str())?,
        None => name.strip_prefix(automatic_name_prefix(kind))?,
    };
    let digits = |t: &str| !t.is_empty() && !t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit());
    let (number, copies) = rest.split_once(" (").map_or((rest, None), |(number, copies)| (number, Some(copies)));
    let automatic = digits(number) && copies.is_none_or(|c| c.split('(').all(|copy| copy.strip_suffix(')').is_some_and(digits)));
    automatic.then_some(rest)
}

/// The name `joint` takes when its type becomes `kind`: a joint that still has the automatic name
/// of its own type, or of a copy of such a joint (`Rigid Joint1 (2)`), gets the new type's (#36080).
/// None when the name stays: the type is the same, or somebody named the joint.
pub fn joint_name_for_kind(doc: &Document, joint: &Joint, kind: JointKind) -> Option<String> {
    if joint.kind == kind {
        return None;
    }
    automatic_joint_suffix(&joint.name, joint.kind, None)?;
    Some(automatic_joint_name(doc, kind))
}

/// Change only a secondary reference; retain the primary face, round end and occurrence.
/// `None` leaves it alone, `null` clears it, an object selects a named planar face.
pub(crate) fn alignment_param(s: &Session, mut origin: JointOrigin, alignment: Option<&Value>, cmd: &str) -> Result<JointOrigin> {
    let Some(v) = alignment else { return Ok(origin) };
    crate::schema::joints::AlignmentArg::read(v).map_err(|e| bad(cmd, e))?;
    let x = if v.is_null() {
        // Clearing a valid reference keeps the current turn without following that face.
        // A missing reference can still be cleared and returns to the default frame.
        joints::resolve_origin(&s.doc, &s.model.state(), &origin).ok().map(|m| XRef::Dir(Vec3::new(m[0][0], m[0][1], m[0][2])))
    } else {
        check_alignment_path(s, &origin, cmd)?;
        let reverse = match v.get("reverse") {
            None => false,
            Some(Value::Bool(b)) => *b,
            _ => return Err(bad(cmd, "alignment reverse must be a boolean")),
        };
        if let Some(occ) = v.get("occurrence")
            && occurrence_id(s, Some(occ), cmd)? != origin.occurrence
        {
            return Err(bad(cmd, "alignment must be picked on the origin's occurrence"));
        }
        if let Some(reference) = v.get("reference") {
            if v.get("face").is_some() {
                return Err(bad(cmd, "select one alignment reference"));
            }
            let reference = serde_json::from_value::<joints::AlignmentRef>(reference.clone()).map_err(|e| bad(cmd, e.to_string()))?;
            Some(XRef::Reference { reference, reverse })
        } else {
            let name = v
                .get("face")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty() && n.len() <= 512)
                .ok_or_else(|| bad(cmd, "alignment takes a named face or typed persistent reference"))?;
            Some(XRef::Planar { planar_face: name.into(), reverse })
        }
    };
    match &mut origin.snap {
        Snap::FaceCenter { x: slot, .. } | Snap::CircleCenter { x: slot, .. } | Snap::Plane { x: slot, .. } | Snap::Axis { x: slot, .. } => *slot = x,
        Snap::SketchPoint { x: slot, .. } if v.is_null() => {
            if slot.is_some() {
                *slot = x;
            } else {
                return Ok(origin);
            }
        }
        _ if v.is_null() => return Ok(origin),
        _ => return Err(bad(cmd, "secondary alignment needs a face, circle, plane or axis origin")),
    }
    let st = s.model.state();
    joints::resolve_origin(&s.doc, &st, &origin).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(origin)
}

fn persistent_alignment_snap(snap: &Snap) -> Option<&XRef> {
    let x = match snap {
        Snap::FaceCenter { x, .. } | Snap::CircleCenter { x, .. } | Snap::Plane { x, .. } | Snap::Axis { x, .. } | Snap::SketchPoint { x, .. } => {
            x.as_ref()
        }
        Snap::BetweenFaces { snap: Some(inner), .. } => return persistent_alignment_snap(inner),
        _ => None,
    };
    x.filter(|x| matches!(x, XRef::Reference { .. } | XRef::Planar { .. }))
}

fn persistent_alignment(origin: &JointOrigin) -> Option<&XRef> {
    persistent_alignment_snap(&origin.snap)
}

fn check_alignment_path(s: &Session, origin: &JointOrigin, cmd: &str) -> Result<()> {
    if !origin.inside.is_empty() || s.doc.occurrences.iter().any(|o| o.id == origin.occurrence && o.parent != 0) {
        return Err(bad(cmd, "secondary alignment on nested occurrence paths is not supported yet"));
    }
    Ok(())
}

fn check_alignment_offsets(a: &JointOrigin, b: &JointOrigin, offset_xy: [f64; 2], cmd: &str) -> Result<()> {
    if offset_xy != [0.0; 2] && (persistent_alignment(a).is_some() || persistent_alignment(b).is_some()) {
        return Err(bad(cmd, "secondary alignment on lateral-offset joint frames is not supported yet"));
    }
    Ok(())
}

fn retain_alignment(
    s: &Session,
    replacement: Option<JointOrigin>,
    saved: &JointOrigin,
    input: Option<&Value>,
    cmd: &str,
) -> Result<Option<JointOrigin>> {
    let Some(origin) = replacement else { return Ok(None) };
    if origin.occurrence != saved.occurrence
        || origin.inside != saved.inside
        || input.is_some_and(|v| v.is_string() || v.get("x").is_some())
        || persistent_alignment(&origin).is_some()
    {
        return Ok(Some(origin));
    }
    let alignment = match persistent_alignment(saved) {
        Some(XRef::Reference { reference, reverse }) => json!({"reference":reference,"reverse":reverse}),
        Some(XRef::Planar { planar_face, reverse }) => json!({"face":planar_face,"reverse":reverse}),
        _ => return Ok(Some(origin)),
    };
    alignment_param(s, origin, Some(&alignment), cmd).map(Some)
}

fn joint(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.create";
    let kind = kind_param(p, cmd)?;
    let circle_mode = if bool_(p, "match_round_faces") == Some(true) || bool_(p, "match_tangent_faces") == Some(true) {
        CircleOriginMode::Axis
    } else {
        CircleOriginMode::End
    };
    let a = alignment_param(s, origin_param_with_options(s, p.get("a"), cmd, circle_mode)?, p.get("a_alignment"), cmd)?;
    let b = alignment_param(s, origin_param_with_options(s, p.get("b"), cmd, circle_mode)?, p.get("b_alignment"), cmd)?;
    let picked = border_picks(s, p, Some(&a), Some(&b));
    let j = new_joint(s, p, kind, a, b, cmd)?;
    add_joint(s, j, p, picked, cmd)
}

/// The `reverse` of joint.create and joint.edit (#33564), for a joint of `kind`: only a revolute
/// joint turns one way, so `true` for any other type is refused rather than kept and not used.
fn reverse_param(p: &Value, kind: JointKind, cmd: &str) -> Result<Option<bool>> {
    let reverse = bool_(p, "reverse");
    if reverse == Some(true) && kind != JointKind::Revolute {
        return Err(bad(cmd, "`reverse` takes a revolute joint"));
    }
    Ok(reverse)
}

/// A joint of `kind` between origins `a` and `b`, with the values, limits, flip, offset, angle and
/// name `p` gives (as joint.create reads them), not yet added.
fn new_joint(s: &mut Session, p: &Value, kind: JointKind, a: JointOrigin, b: JointOrigin, cmd: &str) -> Result<Joint> {
    let name = new_joint_name(s, p, kind);
    let offset = match filled(p, "offset") {
        Some(v) => value(s, v, false, cmd)?,
        None => 0.0,
    };
    let offset_xy = [
        filled(p, "offset_x").map(|v| lateral_value(s, v, cmd)).transpose()?.unwrap_or(0.0),
        filled(p, "offset_y").map(|v| lateral_value(s, v, cmd)).transpose()?.unwrap_or(0.0),
    ];
    check_alignment_offsets(&a, &b, offset_xy, cmd)?;
    let id = s.doc_mut().allocate_id()?;
    let angle = match filled(p, "angle") {
        Some(v) => Some(value(s, v, true, cmd)?),
        None => None,
    };
    let mut j = Joint {
        id,
        name,
        kind,
        a,
        b,
        values: values_param(s, p, kind, cmd)?,
        limits: limits_param(s, p, kind, cmd)?,
        flip: bool_(p, "flip").unwrap_or(false),
        offset,
        angle: angle.unwrap_or(0.0),
        suppressed: false,
        exprs: JointExprs {
            offset_x: typed(p.get("offset_x")),
            offset_y: typed(p.get("offset_y")),
            offset: typed(p.get("offset")),
            angle: typed(p.get("angle")),
            values: value_exprs(p),
            limits: limit_exprs(p),
        },
        offset_xy,
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: reverse_param(p, kind, cmd)?.unwrap_or(false),
    };
    // No angle given: B keeps its turn about the joint's axis where a half turn would otherwise
    // come only from how its origin's x was chosen. (An angle relation's angle is its tilt.)
    let aligned = |origin: &JointOrigin| persistent_alignment(origin).is_some();
    if angle.is_none() && !j.kind.is_relation() && !aligned(&j.a) && !aligned(&j.b) {
        j.angle = joints::least_turn_angle(&s.doc, &s.model.state(), &j);
    }
    Ok(j)
}

fn as_built(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.as_built";
    let kind = kind_param(p, cmd)?;
    let (oa, ob) = (occurrence_id(s, p.get("a"), cmd)?, occurrence_id(s, p.get("b"), cmd)?);
    // The joint's frame in the world: the given origin, or B's component origin.
    let at = p.get("at").map(|v| origin_param(s, Some(v), cmd)).transpose()?;
    let picked = at.as_ref().and_then(|o| border_pick(s, "at", p.get("at"), o)).into_iter().collect();
    let w = match &at {
        Some(o) => s.doc.origin_world(&s.model.state(), o).map_err(|e| bad(cmd, e.to_string()))?,
        None => joints::occurrence_world(&s.doc, ob),
    };
    // An origin on A or B is kept as it is on that side, so the joint follows its face or hole
    // as the design changes; the other side holds the frame where it is now.
    let held = |occ: u64| -> Result<JointOrigin> {
        let frame = s.doc.frame_in_occurrence(occ, &w).ok_or_else(|| bad(cmd, "occurrence transform"))?;
        Ok(JointOrigin::new(occ, frame))
    };
    let side = |occ: u64| -> Result<JointOrigin> {
        match &at {
            Some(o) if o.occurrence == occ => Ok(o.clone()),
            _ => held(occ),
        }
    };
    let (mut a, mut b) = (side(oa)?, side(ob)?);
    // A round origin on one side: the other side's own hole or pin centred there on the same
    // axis is kept too, so the joint follows the holes of both parts.
    let mut turn = None;
    if let Some(o) = at.as_ref().filter(|o| matches!(o.snap, Snap::CircleCenter { .. }) && oa != ob) {
        let other = if o.occurrence == oa { Some((ob, false)) } else { (o.occurrence == ob).then_some((oa, true)) };
        if let Some((occ, on_a)) = other
            && let Some((snap, flip, angle)) = coaxial_end(s, kind, occ, &w, on_a)
        {
            if on_a {
                a = JointOrigin::new(occ, snap);
            } else {
                b = JointOrigin::new(occ, snap);
            }
            turn = Some((flip, angle));
        }
    }
    let id = s.doc_mut().allocate_id()?;
    let name = new_joint_name(s, p, kind);
    let n = kind.dofs().len();
    let (flip, angle) = turn.unwrap_or((true, 0.0));
    let j = Joint {
        id,
        name,
        kind,
        a,
        b,
        values: vec![0.0; n],
        limits: limits_param(s, p, kind, cmd)?,
        flip, // as built (true): the origins coincide as they are, not mated
        offset: 0.0,
        angle,
        suppressed: false,
        exprs: JointExprs { limits: limit_exprs(p), ..Default::default() },
        offset_xy: [0.0; 2],
        captured: None,
        base_values: None,
        base_exprs: Vec::new(),
        starts_at: None,
        constraint: None,
        center_faces: false,
        dynamics: Vec::new(),
        value_params: Vec::new(),
        reverse: false,
    };
    add_joint(s, j, p, picked, cmd)
}

/// For an as-built joint whose round origin, at world frame `w`, is on the other side: the round
/// end of occurrence `occ`'s own part centred at `w` on the same axis (its hole or pin there),
/// with the flip and angle that keep both parts where they are. None when there is none, or
/// when it would change how the joint moves: the motion runs in A's frame, so a new A side
/// must leave it as it was (any for a rigid joint; one turned about z for a revolute, slider
/// or cylindrical joint).
fn coaxial_end(s: &Session, kind: JointKind, occ: u64, w: &solidcraft_doc::Mat, on_a: bool) -> Option<(Snap, bool, f64)> {
    if kind.is_relation() {
        return None;
    }
    let st = s.model.state();
    let t = solidcraft_doc::mat_inverse(&joints::occurrence_world(&s.doc, occ))?;
    let centre = solidcraft_doc::apply_point(&t, Vec3::new(w[3][0], w[3][1], w[3][2]));
    let snap = joints::round_end_at(&s.doc, &st, component_of(s, occ), centre)?;
    let found = s.doc.origin_world(&st, &JointOrigin::new(occ, snap.clone())).ok()?;
    // B's joint frame in A's, as the parts sit now: a turn about z, mated or not.
    let (fa, fb) = if on_a { (&found, w) } else { (w, &found) };
    let r = solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(fa)?, fb);
    let flip = r[2][2] > 0.0;
    let angle = r[0][1].det_atan2(r[0][0]);
    // What the joint's flip and angle give (`joints::flip_of`), against what the parts have.
    let (sn, c) = angle.det_sin_cos();
    let z = if flip { 1.0 } else { -1.0 };
    let want = [[c, sn, 0.0], [-sn * z, c * z, 0.0], [0.0, 0.0, z]];
    let turned = want.iter().zip(&r).all(|(col, got)| col.iter().zip(got).all(|(a, b)| (a - b).abs() < 1e-8));
    let at_centre = r[3].iter().take(3).all(|v| v.abs() < 1e-6);
    let keeps_motion =
        !on_a || kind == JointKind::Rigid || (flip && matches!(kind, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical));
    (turned && at_centre && keeps_motion).then_some((snap, flip, angle))
}

fn rigid_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.rigid_group";
    let list = p.get("occurrences").and_then(Value::as_array).cloned().unwrap_or_default();
    if list.len() < 2 || list.len() > 1000 {
        return Err(bad(cmd, "`occurrences` must list 2…1000 occurrences"));
    }
    let lookup = OccurrenceLookup::of(s);
    let ids: Vec<u64> = list.iter().map(|v| lookup.resolve_value(v, cmd)).collect::<Result<_>>()?;
    let first = ids.first().copied().unwrap_or(0);

    // Precompute every occurrence's world transform once so building the N - 1 as-built rigid
    // joints stays linear in the assembly size instead of scanning occurrences and solving per pair.
    let mut worlds = HashMap::with_capacity(s.doc.occurrences.len());
    for (o, world) in s.doc.occurrences.iter().zip(joints::occurrence_worlds(&s.doc)) {
        worlds.entry(o.id).or_insert(world);
    }
    let world_of = |occ: u64| if occ == 0 { solidcraft_doc::IDENTITY } else { worlds.get(&occ).copied().unwrap_or(solidcraft_doc::IDENTITY) };

    let count = ids.len().saturating_sub(1);
    let mut names: Vec<String> = Vec::with_capacity(count);
    let mut sides: Vec<JointOrigin> = Vec::with_capacity(count * 2);
    let mut inv_a_cached: Option<(u64, solidcraft_doc::Mat)> = None;
    for &other in ids.iter().skip(1) {
        let oa = lookup.resolve_u64(first, "joint.as_built")?;
        let ob = lookup.resolve_u64(other, "joint.as_built")?;
        let w = world_of(ob);
        let inv_a = match inv_a_cached {
            Some((id, inv)) if id == oa => inv,
            _ => {
                let ta = world_of(oa);
                let inv = solidcraft_doc::mat_inverse(&ta).ok_or_else(|| bad("joint.as_built", "occurrence transform"))?;
                inv_a_cached = Some((oa, inv));
                inv
            }
        };
        let inv_b = solidcraft_doc::mat_inverse(&w).ok_or_else(|| bad("joint.as_built", "occurrence transform"))?;
        let a = JointOrigin::new(oa, joints::frame_snap(&solidcraft_doc::mat_mul(&inv_a, &w)));
        let b = JointOrigin::new(ob, joints::frame_snap(&solidcraft_doc::mat_mul(&inv_b, &w)));
        names.push(format!("Rigid Group {first}:{other}"));
        sides.push(a);
        sides.push(b);
    }
    drop(lookup);

    s.doc.through_subassemblies(&mut sides);
    let inside = if s.doc.links.is_empty() {
        Vec::new()
    } else {
        let refs: Vec<&JointOrigin> = sides.iter().collect();
        s.doc.sides_inside(&refs)
    };
    let mirrored: std::collections::HashSet<u64> = s.doc.assembly.mirrors.iter().map(|m| m.occurrence).collect();
    let existing = s.doc.assembly.joints.len();
    for (k, [a, b]) in sides.as_chunks::<2>().0.iter().enumerate() {
        if existing + k >= 10_000 {
            return Err(EngineError::Other("too many joints".into()));
        }
        let on_a = inside.get(2 * k).copied().unwrap_or(joints::Inside::Outside);
        let on_b = inside.get(2 * k + 1).copied().unwrap_or(joints::Inside::Outside);
        check_sides_inside(&s.doc, a, b, on_a, on_b, "joint.create")?;
        if !mirrored.is_empty() {
            for side in [a, b] {
                for id in std::iter::once(side.occurrence).chain(side.inside.iter().copied()) {
                    if mirrored.contains(&id) {
                        super::component::mirror::placed_by_mirror(s, id, "joint.create")?;
                    }
                }
            }
        }
    }

    let mut made = Vec::with_capacity(count);
    {
        let doc = s.doc_mut();
        let first_id = doc.allocate_ids(count)?;
        doc.assembly.joints.reserve(count);
        let mut side_iter = sides.into_iter();
        for (k, name) in names.into_iter().enumerate() {
            let Some(a) = side_iter.next() else { break };
            let Some(b) = side_iter.next() else { break };
            let id = first_id + k as u64;
            made.push(id);
            doc.assembly.joints.push(Joint {
                id,
                name,
                kind: JointKind::Rigid,
                a,
                b,
                values: Vec::new(),
                limits: Vec::new(),
                flip: true,
                offset: 0.0,
                angle: 0.0,
                suppressed: false,
                exprs: JointExprs::default(),
                offset_xy: [0.0; 2],
                captured: None,
                base_values: None,
                base_exprs: Vec::new(),
                starts_at: None,
                constraint: None,
                center_faces: false,
                dynamics: Vec::new(),
                value_params: Vec::new(),
                reverse: false,
            });
        }
    }
    if !s.visibility.hidden_joints.is_empty() {
        let made_set: std::collections::HashSet<u64> = made.iter().copied().collect();
        s.visibility.hidden_joints.retain(|h| !made_set.contains(h));
    }

    let rev = s.revision;
    let solve = |s: &mut Session| resolve_with_analysis(s, &BTreeMap::new(), joints::Analysis::Placement, true);
    let mut sol = settle_solve(s, solve);
    if !sol.conflicts.is_empty() {
        for &id in &made {
            if sol.conflicts.iter().any(|(c, ..)| *c == id) && close_by_half_turn(s, id, &sol) {
                sol = settle_solve(s, solve);
            }
        }
    }
    if s.revision == rev {
        s.record_joints_placed(&sol);
    }
    reply(cmd, RigidGroupResult { joints: made, param_warnings: Vec::new() })
}

/// `joint.drive`: on the window's run of an agent's request, the drive a copy of the session
/// computed ahead from the same start, if it did ([`drive_kept`], #32462); else solved here.
fn drive(s: &mut Session, p: &Value) -> Result<Value> {
    drive_kept::drive(s, p, solve_drive)
}

fn solve_drive(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.drive";
    let id = joint_id(s, p.get("joint"), cmd)?;
    let joint = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    if joint.uses_any_occurrence(&s.doc.inactive_pattern_occurrences()) {
        return Err(bad(
            cmd,
            "the joint refers to an occurrence that is not placed now (a suppressed or rolled-back pattern's copy, or one the active configuration suppresses)",
        ));
    }
    let active = s.doc.active_assembly();
    let kind = joint.kind;
    if kind == JointKind::Rigid {
        return Err(bad(cmd, "a rigid joint does not move: joint.edit can make it revolute (turns), slider (slides) or cylindrical (both)"));
    }
    let index = match p.get("index") {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .filter(|i| *i < kind.dofs().len())
                .ok_or_else(|| bad(cmd, "index is outside this joint's coordinates"))?,
        ),
    };
    let mut q = if let Some(index) = index {
        if p.get("values").is_some() {
            return Err(bad(cmd, "index goes with value, not values"));
        }
        let mut q = joints::joint_values(&active.assembly).remove(&id).unwrap_or_else(|| vec![0.0; kind.dofs().len()]);
        if let Some(slot) = q.get_mut(index) {
            *slot = value(s, p.get("value").ok_or_else(|| bad(cmd, "give value"))?, kind.is_angle(index), cmd)?;
        }
        q
    } else {
        values_param(s, p, kind, cmd)?
    };
    if given_values(p).is_none() && p.get("value").is_none() {
        return Err(bad(cmd, "give `value` or `values`"));
    }
    // Values not given (after `value`'s first, or past the end of `values`) keep theirs.
    let given = match p.get("values") {
        Some(Value::Array(a)) => a.len(),
        _ => 1,
    };
    if index.is_none() {
        for (i, v) in q.iter_mut().enumerate().skip(given) {
            *v = joint.values.get(i).copied().unwrap_or(*v);
        }
    }
    // What was asked for, before limits and motion links have their say.
    let requested = q.clone();
    let driven: Vec<usize> = match index {
        Some(index) => vec![index],
        None => (0..given.min(kind.dofs().len())).collect(),
    };
    // A suppressed joint places nothing: a value stored now would move the part only when the
    // joint is unsuppressed, and leave an undo step for a drive whose reply says nothing moved
    // (#9742). A joint in a motion link still carries its value to the joints it drives.
    let hold = joint.suppressed && !active.assembly.links.iter().any(|l| l.a == id || l.b == id);
    drop(active);
    let kept = kept_values(s, p, id, cmd)?;
    // What the other joints of its loops stand at, to say which of them followed. Not for a drag's
    // frames: nobody reads their replies.
    let was = (!hold && bool_(p, "continuous") != Some(true)).then(|| active_joint_values(&s.doc));
    let before_vals: Vec<(u64, Vec<f64>, Vec<Option<String>>)> = if hold {
        Vec::new()
    } else {
        s.doc
            .assembly
            .joints
            .iter()
            .filter(|j| j.kind != JointKind::Rigid && (j.captured.is_none() || j.base_values.is_none()))
            .map(|j| (j.id, j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, j.kind.dofs().len())))
            .collect()
    };
    let before = super::motion::positions(s);
    let (r, drive_sol) = if hold {
        (json!({"stopped_by_contact": null, "stopped_by_loop": null}), None)
    } else {
        joints::clamp(joint, &mut q);
        let stop_at_budget = bool_(p, "stop_at_budget").unwrap_or(false);
        let (r, sol) = if let Some(index) = index {
            super::motion::drive_joint_index(s, id, q, index, &kept, stop_at_budget)?
        } else {
            super::motion::drive_joint(s, id, q, given, &kept, stop_at_budget)?
        };
        // That solve placed every occurrence for this model: the refresh after the command keeps it.
        s.joints_placed();
        // Unless an expression or a link reads a named joint value: the value just changed, so
        // the refresh places the followers again (`place` settles them).
        // (Not in the frames of a drag, which leave the readers as they were: its last command
        // places them.)
        if s.doc.has_joint_value_params() && s.joint_value_hold.is_none() {
            s.joints_settled = None;
        }
        (r, Some(sol))
    };
    if !hold {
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
    }
    let analysis = response_analysis(p);
    let sol = match drive_sol {
        Some(sol) if analysis == joints::Analysis::Placement => sol,
        // The drive leaves the joined groups nothing fixed reaches where the design has them: the
        // solve behind the reply places them the same way, so the refresh after the command does
        // not move them either (#26373).
        _ => solution(s, &BTreeMap::new(), analysis).grounded_placements(),
    };
    // How motion stopped, as `motion::drive_with_contact` says: an object, or null.
    let stop = |key: &str| r.get(key).filter(|v| v.is_object()).cloned();
    let stopped_by_contact =
        stop("stopped_by_contact").map(serde_json::from_value::<ContactStop>).transpose().map_err(|e| bad(cmd, e.to_string()))?;
    let stopped_by_loop = stop("stopped_by_loop").map(serde_json::from_value::<LoopStop>).transpose().map_err(|e| bad(cmd, e.to_string()))?;
    let stopped_by_budget = stop("stopped_by_budget").map(serde_json::from_value::<BudgetStop>).transpose().map_err(|e| bad(cmd, e.to_string()))?;
    let mut out = DriveJointResult {
        solved: solve_report(&sol, p),
        joint: id,
        values: effective_value_list(s, id),
        continuous: (bool_(p, "continuous") == Some(true)).then_some(true),
        stopped_by_contact,
        stopped_by_loop,
        stopped_by_budget,
        moved: super::motion::moved(&before, &super::motion::positions(s)).next().is_some(),
        requested: None,
        held: None,
        followed: Vec::new(),
        followed_omitted: None,
        reason: None,
        unconnected: None,
        warnings: Vec::new(),
        param_warnings: Vec::new(),
    };
    if let Some(was) = was {
        let mut followed = followed_values(s, id, &was);
        out.followed_omitted = followed.len().checked_sub(MAX_FOLLOWED).filter(|n| *n > 0);
        followed.truncate(MAX_FOLLOWED);
        out.followed = followed;
    }
    if let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id) {
        // The solver closes an import's rigid group as a loop. The lock is what stopped the drive,
        // and `reason` says so: no loop the user made did (#40329).
        if !out.moved && out.stopped_by_loop.is_some() && s.doc.locked_together(j.a.occurrence, j.b.occurrence).is_some() {
            out.stopped_by_loop = None;
        }
        out.requested = Some(named_value_list(j, &requested));
        if let Some((why, unconnected)) = cannot_move(s, &sol, id) {
            out.reason = Some(why);
            out.unconnected = unconnected;
            if out.unconnected.is_some() {
                // A refused drive did not reach a limit, even if asked to go past one.
                return reply(cmd, out);
            }
        }
        // A value asked for beyond a limit is held at it: say so (#24243).
        for &i in &driven {
            if let Some(past) = requested.get(i).and_then(|v| super::limit_warnings::beyond(j, i, *v)) {
                out.warnings.push(format!(
                    "joint `{}`: the requested {} is {}; the value is held at the limit (joint.limits changes it)",
                    j.name,
                    past.name,
                    past.phrase()
                ));
            }
        }
        out.warnings.extend(links_at_limits(s));
        let held = if hold { Vec::new() } else { held_values(s, j, &requested, &driven, &r) };
        if let Some(first) = held.first()
            && !out.moved
            && out.reason.is_none()
        {
            out.reason = Some(first.why.clone());
        }
        if !held.is_empty() {
            out.held = Some(held);
        }
    }
    reply(cmd, out)
}

/// The most values `joint.drive` lists in `followed`.
const MAX_FOLLOWED: usize = 100;

/// The values of the joints `joint.drive`'s `keep` names, each where it is now: the solve of a
/// closed loop leaves them there. The driven joint `id`, and a value a motion link sets, cannot be
/// kept.
fn kept_values(s: &Session, p: &Value, id: u64, cmd: &str) -> Result<joints::Held> {
    let mut kept = joints::Held::new();
    let Some(list) = p.get("keep").filter(|v| !v.is_null()) else { return Ok(kept) };
    let list = list
        .as_array()
        .filter(|list| list.len() <= MAX_REACH_JOINTS)
        .ok_or_else(|| bad(cmd, format!("`keep` must be a list of joints (ids or names), at most {MAX_REACH_JOINTS}")))?;
    let vals = active_joint_values(&s.doc);
    for key in list {
        let other = joint_id(s, Some(key), cmd)?;
        let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == other) else { continue };
        if other == id {
            return Err(bad(cmd, format!("`{}` is the joint driven: `keep` names other joints of its loop", j.name)));
        }
        for i in 0..j.kind.dofs().len() {
            if let Some((why, _)) = link_sets(s, j, i) {
                return Err(bad(cmd, format!("`{}` cannot be kept where it is: its {why}", j.name)));
            }
            let at = vals.get(&other).and_then(|q| q.get(i)).copied().unwrap_or(0.0);
            kept.insert((other, i), at);
        }
    }
    Ok(kept)
}

/// The values of joints other than `id` that differ from `was`, in the order of the design's joints:
/// the ones a closed loop moved with the driven joint. A value a motion link sets is left out, as it
/// follows its driver by design.
fn followed_values(s: &Session, id: u64, was: &BTreeMap<u64, Vec<f64>>) -> Vec<FollowedValue> {
    let active = s.doc.active_assembly();
    let now = joints::joint_values(&active.assembly);
    let linked: BTreeSet<(u64, usize)> = active.assembly.links.iter().map(|l| (l.b, l.ib)).collect();
    let mut out = Vec::new();
    for j in s.doc.assembly.joints.iter().filter(|j| j.id != id) {
        let (Some(from), Some(to)) = (was.get(&j.id), now.get(&j.id)) else { continue };
        for (i, name) in j.kind.dofs().iter().enumerate() {
            let (Some(&a), Some(&b)) = (from.get(i), to.get(i)) else { continue };
            // A loop is closed to nanometres: less than this is the solve's own rounding.
            if (a - b).abs() <= 1e-6 || linked.contains(&(j.id, i)) {
                continue;
            }
            let angle = j.kind.is_angle(i);
            let shown = |v: f64| expr::round_reported(if angle { v.to_degrees() } else { v });
            out.push(FollowedValue {
                joint: j.id,
                joint_name: j.name.clone(),
                name: (*name).to_string(),
                from: shown(a),
                to: shown(b),
                unit: if angle { ValueUnit::Deg } else { ValueUnit::Mm },
            });
        }
    }
    out
}

/// A warning for each motion link whose joint is held at a limit while the link asks for more:
/// the driver goes on and the follower stays, which the reply said nothing of (#29578).
fn links_at_limits(s: &Session) -> Vec<String> {
    let active = s.doc.active_assembly();
    let asm = &active.assembly;
    let vals = joints::joint_values(asm);
    let joint = |id: u64| asm.joints.iter().find(|j| j.id == id);
    asm.links
        .iter()
        .filter_map(|l| {
            let (a, b) = (joint(l.a)?, joint(l.b)?);
            let asked = l.follow(*vals.get(&l.a)?.get(l.ia)?);
            let past = super::limit_warnings::beyond(b, l.ib, asked)?;
            Some(format!(
                "joint `{}`: its motion link from `{}` asks for {}; the value is held at the limit while `{}` goes on (joint.limits changes it)",
                b.name,
                a.name,
                past.phrase(),
                a.name
            ))
        })
        .collect()
}

/// What a motion link is, as the replies say it after "motion link": " (gears)", " (screw)"...,
/// or nothing for a plain link.
pub(super) fn coupling_words(l: &MotionLink) -> &'static str {
    match &l.coupling {
        Some(joints::Coupling::Gear { .. }) => " (gears)",
        Some(joints::Coupling::RackPinion { .. }) => " (rack and pinion)",
        Some(joints::Coupling::Screw { .. }) => " (screw)",
        Some(joints::Coupling::Cam(_)) => " (cam)",
        None if l.carried_cam => " (cam)",
        None => "",
    }
}

/// Why value `i` of joint `j` can't be set from outside, when a motion link sets it.
pub(crate) fn link_sets(s: &Session, j: &Joint, i: usize) -> Option<(String, (u64, usize))> {
    let active = s.doc.active_assembly();
    let l = active.assembly.links.iter().find(|l| l.b == j.id && l.ib == i)?;
    let name = j.kind.dofs().get(i).copied().unwrap_or("value");
    let coupling = coupling_words(l);
    let from = s.doc.assembly.joints.iter().find(|o| o.id == l.a);
    let coordinate = from.and_then(|o| o.kind.dofs().get(l.ia).copied()).unwrap_or("value");
    let why = if l.a == j.id {
        format!("{name} follows its {coordinate} through a motion link{coupling}")
    } else {
        format!("{name} follows {}'s {coordinate} through a motion link{coupling}", from.map_or("another joint", |o| o.name.as_str()))
    };
    Some((why, (l.a, l.ia)))
}

/// The driven values of `j` that ended up other than `requested`, each with why: a motion link
/// sets it from another coordinate (a screw's travel follows its turn), a limit holds it, or
/// contact or a closed loop stopped the motion short. Degrees and mm, as `values` (#9742).
fn held_values(s: &Session, j: &Joint, requested: &[f64], driven: &[usize], r: &Value) -> Vec<HeldValue> {
    let active = s.doc.active_assembly();
    let now = joints::joint_values(&active.assembly).remove(&j.id).unwrap_or_else(|| j.values.clone());
    let names = j.kind.dofs();
    let mut out = Vec::new();
    for &i in driven {
        let (Some(&want), Some(&got)) = (requested.get(i), now.get(i)) else { continue };
        if (want - got).abs() <= 1e-9 * want.abs().max(got.abs()).max(1.0) {
            continue;
        }
        let angle = j.kind.is_angle(i);
        let shown = |v: f64| expr::round_reported(if angle { v.to_degrees() } else { v });
        let name = names.get(i).copied().unwrap_or("value");
        let why = if let Some((why, _)) = link_sets(s, j, i) {
            why
        } else if let Some(Some((lo, hi))) = j.limits.get(i)
            && (want < lo.min(*hi) || want > hi.max(*lo))
        {
            format!("{name} is held to its limits, {} to {} {}", shown(lo.min(*hi)), shown(hi.max(*lo)), if angle { "deg" } else { "mm" })
        } else if r["stopped_by_contact"].is_object() {
            format!("{name} stopped at contact")
        } else if r["stopped_by_loop"].is_object() {
            let locked = s.doc.locked_together(j.a.occurrence, j.b.occurrence);
            locked.unwrap_or_else(|| format!("{name} stopped where a closed loop can no longer close"))
        } else if r.get("stopped_by_budget").is_some_and(Value::is_object) {
            format!("{name} stopped where the contact check ran out of budget")
        } else {
            continue;
        };
        out.push(HeldValue {
            name: name.to_string(),
            requested: shown(want),
            value: shown(got),
            unit: if angle { ValueUnit::Deg } else { ValueUnit::Mm },
            why,
        });
    }
    out
}

/// `joint.reach`'s `scope` by name: which joints of the chain may move.
pub fn reach_scope(name: Option<&str>) -> Option<joints::ReachScope> {
    match name? {
        "chain" => Some(joints::ReachScope::Chain),
        "subassembly" => Some(joints::ReachScope::Subassembly),
        "joint" => Some(joints::ReachScope::Joint),
        _ => None,
    }
}

/// Joints `joint.reach` takes at most in `joints`.
pub const MAX_REACH_JOINTS: usize = 1000;

/// The budget `joint.reach`'s `stopped_by_budget` names where its `frame_checks` stopped it short.
pub const FRAME_BUDGET: &str = super::motion::FRAME;

/// A reach's values driven to with contact sets on, as joint.drive moves them: where it stopped on a
/// contact, if it did, and where a contact check ran out of its budget, if one did (the drive then
/// stops at the last position checked clear, as `joint.drive` with `stop_at_budget` does). `frame`:
/// what is left of the reach's `frame_checks`.
fn drive_rest(
    s: &mut Session,
    x: &joints::Reached,
    cmd: &str,
    frame: &FrameChecks,
    layout: &mut joints::SharedLayout,
) -> Result<(Option<ContactStop>, Option<BudgetStop>)> {
    let want: Vec<(u64, Vec<f64>)> = x.values.iter().map(|(id, q)| (*id, q.clone())).collect();
    let (out, _) = super::motion::drive_with_contact_to_budget(s, &want, &BTreeSet::new(), frame, layout)?;
    Ok((stop_in(&out, "stopped_by_contact", cmd)?, stop_in(&out, "stopped_by_budget", cmd)?))
}

/// How a drive stopped, as `motion::drive_with_contact` says under `key`: an object, or left out or
/// null.
fn stop_in<T: serde::de::DeserializeOwned>(out: &Value, key: &str, cmd: &str) -> Result<Option<T>> {
    out.get(key).filter(|v| v.is_object()).cloned().map(serde_json::from_value::<T>).transpose().map_err(|e| bad(cmd, e.to_string()))
}

/// `joint.reach`: moves the joints on an occurrence's chain so that a point of it comes as near
/// as it can to a point in the world, with `z` its axis turned that way too, and says how near it
/// got and what stopped it. A reach that can move nothing is a reply with its `reason`, not an
/// error.
fn reach(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.reach";
    let occ = occurrence_id(s, p.get("occurrence"), cmd)?;
    super::component::mirror::placed_by_mirror(s, occ, cmd)?;
    // The copy of it to move, when it is inside a sub-assembly placed more than once.
    let path = match p.get("path").filter(|path| !path.is_null()) {
        Some(_) => super::component::occurrence_path(s, p, occ, cmd)?,
        None => Vec::new(),
    };
    let given = |k: &str| p.get(k).and_then(vec3).filter(|v| v.is_finite() && v.len() < 1e9);
    let to = given("point").ok_or_else(|| bad(cmd, "`point` must be [x, y, z]"))?;
    let world = match (occ, path.is_empty()) {
        (0, _) => solidcraft_doc::IDENTITY,
        (_, true) => joints::occurrence_world(&s.doc, occ),
        (_, false) => s.doc.path_placement(&path).map(|(_, m)| m).ok_or_else(|| bad(cmd, "that occurrence path is not in the design"))?,
    };
    let inv = solidcraft_doc::mat_inverse(&world).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let at = match p.get("at") {
        Some(_) => solidcraft_doc::apply_point(&inv, given("at").ok_or_else(|| bad(cmd, "`at` must be [x, y, z]"))?),
        None => body_centre(s, occ),
    };
    let unit = |k: &str| -> Result<Option<Vec3>> {
        match p.get(k) {
            None => Ok(None),
            Some(_) => given(k).and_then(Vec3::normalized).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a direction [x, y, z]"))),
        }
    };
    let (z, axis) = (unit("z")?, unit("axis")?);
    if axis.is_some() && z.is_none() {
        return Err(bad(cmd, "`axis` goes with `z`, the way it points"));
    }
    let axis = z.map(|z| (axis.map(|a| solidcraft_doc::apply_vector(&inv, a)).and_then(Vec3::normalized).unwrap_or(Vec3::Z), z));
    let only = match p.get("joints") {
        None => None,
        Some(Value::Array(a)) if a.len() <= MAX_REACH_JOINTS => Some(a.iter().map(|v| joint_id(s, Some(v), cmd)).collect::<Result<BTreeSet<u64>>>()?),
        Some(_) => return Err(bad(cmd, format!("`joints` must be a list of joints (ids or names), at most {MAX_REACH_JOINTS}"))),
    };
    let scope = match p.get("scope").filter(|v| !v.is_null()) {
        None => joints::ReachScope::Chain,
        Some(v) => reach_scope(v.as_str()).ok_or_else(|| bad(cmd, "`scope` must be chain, subassembly or joint"))?,
    };
    let from = match p.get("from") {
        None => Vec::new(),
        Some(Value::Array(a)) if a.len() <= MAX_REACH_JOINTS => a.iter().map(|v| start_values(s, v, cmd)).collect::<Result<Vec<_>>>()?,
        Some(_) => return Err(bad(cmd, format!("`from` must be a list of {{joint, values}}, at most {MAX_REACH_JOINTS}"))),
    };
    // A drag's frame: the most positions the step's contact drives check, all together. One past
    // what a `usize` holds (on wasm32) is as good as no limit, not cut short.
    let frame = FrameChecks::new(match p.get("frame_checks").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let n = v.as_u64().filter(|n| *n >= 1).ok_or_else(|| bad(cmd, "`frame_checks` must be a whole number, at least 1"))?;
            Some(usize::try_from(n).unwrap_or(usize::MAX))
        }
    });
    let before_vals: Vec<(u64, Vec<f64>, Vec<Option<String>>)> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| j.kind != JointKind::Rigid && (j.captured.is_none() || j.base_values.is_none()))
        .map(|j| (j.id, j.values.clone(), crate::normalize_joint_exprs(&j.exprs.values, j.kind.dofs().len())))
        .collect();
    let before = super::motion::positions(s);
    // Only the joints that start elsewhere than the design has them: a `from` that names where
    // they are already changes nothing (and so adds no undo step).
    let from: Vec<(u64, Vec<f64>)> =
        from.into_iter().filter(|(id, q)| s.doc.assembly.joints.iter().find(|j| j.id == *id).is_some_and(|j| j.values != *q)).collect();
    // With contact sets on, the jump to `from` would not be checked for parts passing into each
    // other (a joint drag sends none then: its frames run on the design).
    if !from.is_empty() && s.doc.assembly.contact_enabled {
        return Err(bad(cmd, "`from` can't be used with contact sets on: the move to it isn't checked for contact"));
    }
    let mut seeded: BTreeSet<u64> = from.iter().map(|(id, _)| *id).collect();
    if !from.is_empty() {
        let doc = s.doc_mut();
        for (id, q) in from {
            if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id) {
                j.values = q;
            }
        }
    }
    recouple_from_settled(s);
    let st = s.model.state();
    // The joint graph laid out once for the whole step: the reach, its contact drive, the step past
    // a contact and the solve that ends it place one design, whose joint values and placements
    // alone change in between ([`joints::SharedLayout`] says what a layout reads and checks). The
    // one the reach before this left is taken up where nothing but that reach ran since and the
    // document is the very one it left (every use still checks that it serves the design).
    let carried = s.carried_layout.take().filter(|(doc, _)| std::ptr::eq(doc.as_ptr(), std::sync::Arc::as_ptr(&s.doc))).map(|(_, c)| c);
    let mut layout = joints::SharedLayout::carried(&st, carried);
    let asked = joints::Reach { occurrence: occ, point: at, to, axis, joints: only, path: path.clone(), scope };
    let r = reach_on(&s.doc, &st, &asked, &mut layout);
    let mut stopped_by_contact = None;
    // Where a contact check ran out of its budget: the step stops at the last position checked clear.
    let mut stopped_by_budget = None;
    let reached = match &r {
        // Only a reach that moves something touches the design (and so adds an undo step).
        Ok(x) if !x.values.is_empty() && s.doc.assembly.contact_enabled => {
            // With contact sets on, the joints go toward the values found as joint.drive moves
            // them, stopping where two parts of a set would pass into each other (#14682). No
            // value is held on the way: the loops close from each step, so a loop the values
            // close at both ends doesn't stop the drag in between.
            (stopped_by_contact, stopped_by_budget) = drive_rest(s, x, cmd, &frame, &mut layout)?;
            x.clone()
        }
        Ok(x) => {
            if !x.values.is_empty() {
                let doc = s.doc_mut();
                for (id, q) in &x.values {
                    if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == *id) {
                        j.values.clone_from(q);
                    }
                }
            }
            x.clone()
        }
        Err(_) => joints::Reached::default(),
    };
    // (Not while an axis is turned as well: each joint would trade the point against the turn.)
    let mut placed = None;
    if let Some(stop) = stopped_by_contact.as_ref().filter(|_| axis.is_none()) {
        let (went, ran, solved) = reach_on_past_a_contact(s, &asked, stop, &reached, bool_(p, "continuous") == Some(true), &frame, &mut layout);
        seeded.extend(went);
        stopped_by_budget = ran.or(stopped_by_budget);
        placed = solved;
    }
    // Loops closed again from there, and where it ended up. Where the step past a contact solved
    // the design for its placements and left it as it was, this solve is that one again: the same
    // solve of the same design.
    let sol = match placed.filter(|_| response_analysis(p) == joints::Analysis::Placement) {
        Some(sol) => sol,
        None => resolve_uncaptured_on(s, response_analysis(p), &mut layout),
    };
    #[cfg(test)]
    solve_counts::shared_layout(layout.counts());
    // Carried on to the next reach, which takes it up only if the document is as this one leaves it.
    s.carried_layout = layout.carry().map(|c| (std::sync::Arc::downgrade(&s.doc), c));
    // That solve placed every occurrence for this model: the refresh after the command keeps it.
    s.joints_placed();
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
    // The exact placement, when the reach is for one: a part inside a flexible occurrence is
    // where that occurrence shows it.
    let placed = if path.is_empty() { None } else { s.doc.path_placement(&path).map(|(_, m)| m) };
    let t = placed.unwrap_or_else(|| joints::occurrence_world(&s.doc, occ));
    let got = solidcraft_doc::apply_point(&t, at);
    let mut there = got.dist(to) <= joints::REACH_TOL;
    let mut error_deg = None;
    if let Some((a, z)) = axis {
        // From the sine too: the cosine alone loses small angles to rounding.
        let v = solidcraft_doc::apply_vector(&t, a);
        let deg = v.cross(z).len().det_atan2(v.dot(z)).to_degrees();
        error_deg = Some(deg);
        there &= deg <= joints::REACH_TOL;
    }
    let name = |id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id);
    // As joint.list gives them: with what motion links set.
    let effective = active_joint_values(&s.doc);
    // The joints the reach moved, those `from` set elsewhere first, and any more that went on past a
    // contact.
    let values = reached
        .values
        .keys()
        .copied()
        .chain(seeded.iter().copied().filter(|id| !reached.values.contains_key(id)))
        .filter_map(name)
        .map(|j| ReachedJoint { joint: j.id, name: j.name.clone(), values: named_value_list(j, effective.get(&j.id).unwrap_or(&j.values)) })
        .collect();
    // A contact or a check's budget that stopped it came first: the limits and loop the reach found
    // further on are not where it rests.
    let stopped_first = stopped_by_contact.is_some() || stopped_by_budget.is_some();
    let stopped_by_limit = (!stopped_first && !reached.limits.is_empty()).then(|| {
        reached
            .limits
            .iter()
            .filter_map(|(id, i, upper)| {
                let j = name(*id)?;
                Some(LimitStop {
                    joint: j.name.clone(),
                    value: j.kind.dofs().get(*i).map(|d| (*d).to_string()),
                    limit: if *upper { LimitSide::Max } else { LimitSide::Min },
                })
            })
            .collect()
    });
    let stopped_by_expression = if there { Vec::new() } else { kept_by_expressions(&s.doc, &reached) };
    let result = ReachResult {
        solved: solve_report(&sol, p),
        occurrence: occurrence_name(s, occ),
        point: [got.x, got.y, got.z],
        error_mm: got.dist(to),
        error_deg,
        reached: there,
        values,
        moved: super::motion::moved(&before, &super::motion::positions(s)).next().is_some(),
        stopped_by_limit,
        stopped_by_loop: reached.stopped_by_loop.filter(|_| !stopped_first).and_then(name).map(|j| ReachLoopStop { joint: j.name.clone() }),
        stopped_by_expression,
        stopped_by_contact,
        stopped_by_budget,
        reason: r.err(),
        continuous: (bool_(p, "continuous") == Some(true)).then_some(true),
        param_warnings: Vec::new(),
    };
    reply(cmd, result)
}

/// The values `reached` would move that are not there in `doc`, solved after it, because an
/// expression sets them (#38737).
pub fn kept_by_expressions(doc: &Document, reached: &joints::Reached) -> Vec<ExpressionStop> {
    let mut kept = Vec::new();
    for (id, wanted) in &reached.values {
        let Some(j) = doc.assembly.joints.iter().find(|j| j.id == *id) else { continue };
        for (i, (want, have)) in wanted.iter().zip(&j.values).enumerate() {
            if let Some(expression) = j.exprs.value(i).filter(|_| (want - have).abs() > 1e-6) {
                kept.push(ExpressionStop {
                    joint: j.name.clone(),
                    value: j.kind.dofs().get(i).map(|d| (*d).to_string()),
                    expression: expression.to_string(),
                });
            }
        }
    }
    kept
}

/// After a contact stopped a reach: the joints of its chain that leave the two touching parts where
/// they are go on toward the point, together. The reach moved every joint along one path and the
/// contact stopped them all, so a part beyond the contact froze with it: a slide carried by a slide
/// that a block stops, a handle on a linkage that has reached its stop. They are driven with contact
/// as the first reach was, and a move that leaves the point further away, or that cannot be checked
/// for contact, is not taken; past a contact check's budget they go as far as it allows. `frame`: a
/// frame of a drag, solved at a frame's effort; `checks`: what is left of the reach's `frame_checks`.
/// Returns the joints that went on, the budget that stopped them short, if one did, and the
/// placement solve it starts with where that solve and all after it left the design as it was.
fn reach_on_past_a_contact(
    s: &mut Session,
    asked: &joints::Reach,
    stop: &ContactStop,
    reached: &joints::Reached,
    frame: bool,
    checks: &FrameChecks,
    layout: &mut joints::SharedLayout,
) -> (Vec<u64>, Option<BudgetStop>, Option<joints::Solution>) {
    let miss = |s: &Session| {
        let placed = if asked.path.is_empty() { None } else { s.doc.path_placement(&asked.path).map(|(_, m)| m) };
        solidcraft_doc::apply_point(&placed.unwrap_or_else(|| joints::occurrence_world(&s.doc, asked.occurrence)), asked.point).dist(asked.to)
    };
    // Where every copy of the two is, with all that is inside it: a set may hold a subassembly, and a
    // joint inside it moves part of what touches.
    let touching: BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| o.name == stop.a || o.name == stop.b).map(|o| o.id).collect();
    let stands = |doc: &Document| -> Vec<solidcraft_doc::Mat> {
        doc.placements().into_iter().filter(|(_, path, _)| path.iter().any(|id| touching.contains(id))).map(|(_, _, at)| at).collect()
    };
    // Every reach below is of the one design: nothing writes it until the joints that go on are
    // driven. A reach asked again (the joint found free alone, asked at a frame's effort) is the
    // one found before, and is not worked out again.
    let mut known: Vec<(BTreeSet<u64>, bool, BTreeMap<u64, Vec<f64>>)> = Vec::new();
    let mut reach = |s: &Session, joints: BTreeSet<u64>, frame: bool, layout: &mut joints::SharedLayout| {
        let again = known.iter().find(|(asked, effort, _)| *asked == joints && *effort == frame).map(|(_, _, values)| values.clone());
        // (Every test works it out again: the same reach, to the last bit.)
        #[cfg(not(test))]
        if let Some(values) = again {
            return values;
        }
        let asked_for = (joints.clone(), frame);
        let r = joints::Reach {
            occurrence: asked.occurrence,
            point: asked.point,
            to: asked.to,
            axis: None,
            joints: Some(joints),
            path: asked.path.clone(),
            scope: asked.scope,
        };
        let found = if frame {
            reach_frame_on(&s.doc, &s.model.state(), &r, &mut joints::FrameCarry::default(), layout)
        } else {
            reach_on(&s.doc, &s.model.state(), &r, layout)
        };
        let values = found.map(|found| found.values).unwrap_or_default();
        #[cfg(test)]
        if let Some(again) = again {
            let bits =
                |v: &BTreeMap<u64, Vec<f64>>| v.iter().map(|(j, q)| (*j, q.iter().map(|x| x.to_bits()).collect::<Vec<_>>())).collect::<Vec<_>>();
            assert_eq!(bits(&again), bits(&values), "a reach asked again past a contact is the one found before");
            return again;
        }
        known.push((asked_for.0, asked_for.1, values.clone()));
        values
    };
    let (revision, design) = (s.doc_revision(), std::sync::Arc::as_ptr(&s.doc));
    let placed = resolve_uncaptured_on(s, joints::Analysis::Placement, layout);
    // Where nothing has written to the design since, neither that solve nor what follows, the
    // design is the one it solved: solved again, it gives that solve and writes nothing.
    let unchanged = move |s: &Session| (s.doc_revision() == revision && std::ptr::eq(std::sync::Arc::as_ptr(&s.doc), design)).then_some(placed);
    let before = stands(&s.doc);
    let (mut free, mut tried) = (BTreeSet::new(), BTreeSet::new());
    for joint in reached.values.keys().copied() {
        // (One that followed another's move, in a closed loop, moves what that one does.)
        if tried.contains(&joint) {
            continue;
        }
        let alone = reach(s, BTreeSet::from([joint]), true, layout);
        tried.extend(alone.keys().copied());
        // One whose reach alone moves nothing goes on with none of the others, wherever the parts
        // stand: they are not placed again for it.
        if alone.is_empty() {
            continue;
        }
        let after = stands(&placed_with_values(s, &alone, layout));
        let still = before.len() == after.len()
            && before.iter().flatten().flatten().zip(after.iter().flatten().flatten()).all(|(x, y)| (x - y).abs() <= 1e-9);
        if still && !alone.is_empty() {
            free.insert(joint);
        }
    }
    if free.is_empty() {
        return (Vec::new(), None, unchanged(s));
    }
    let want: Vec<(u64, Vec<f64>)> = reach(s, free, frame, layout).into_iter().collect();
    if want.is_empty() {
        return (Vec::new(), None, unchanged(s));
    }
    let (from, was) = (miss(s), s.doc.clone());
    let driven = super::motion::drive_with_contact_to_budget(s, &want, &BTreeSet::new(), checks, layout);
    resolve_uncaptured_on(s, joints::Analysis::Placement, layout);
    let ran = driven.as_ref().ok().and_then(|(out, _)| stop_in::<BudgetStop>(out, "stopped_by_budget", "joint.reach").ok().flatten());
    if driven.is_err() || miss(s) > from + joints::REACH_TOL {
        // Back to the whole design as it was, which the drive before found clear.
        s.doc = was;
        s.doc_mut();
        return (Vec::new(), None, None);
    }
    (want.into_iter().map(|(joint, _)| joint).collect(), ran, None)
}

/// The design of `s` with `values` stored in the joints they are of, unsolved, then placed by the
/// solve [`resolve_uncaptured`] makes, worked out on one copy of the design alone. A copy of the
/// session copied its design once to store the values and again to write the solve's placements,
/// and only its design was read after: the expressions, couplings, solve and writes here are the
/// same steps on the same design and model, and what the session's own do besides (its revision,
/// the parts moved, shown views) moves no part. Solved on the joint graph `layout` laid out for the
/// step, where it serves the copy: its values are all it changes.
fn placed_with_values(s: &Session, values: &BTreeMap<u64, Vec<f64>>, layout: &mut joints::SharedLayout) -> Document {
    let st = s.model.state();
    let mut doc = (*s.doc).clone();
    #[cfg(test)]
    crate::tests::doc_copies::record();
    for j in &mut doc.assembly.joints {
        if let Some(q) = values.get(&j.id) {
            j.values.clone_from(q);
        }
    }
    if doc.has_joint_value_params() {
        // Followers of a named value settle here as they do in the session's own solve.
        settle_doc(&mut doc, &st, |doc| {
            #[cfg(test)]
            solve_counts::record(joints::Analysis::Placement);
            place_in_by(doc, &st, |doc| solved_on(doc, &st, &joints::Held::new(), joints::Analysis::Placement, layout))
        });
        return doc;
    }
    let changed = reexpressed(&doc, &st);
    set_reexpressed(&mut doc, changed);
    let changed = reexpressed_studies(&doc);
    set_reexpressed_studies(&mut doc, changed);
    if let Some(settled) = s.settled_cam_doc()
        && only_values_and_poses_changed(&settled, &doc)
    {
        let moved = moved_occurrence_set(&settled, &doc);
        let changed = recoupled_for(&doc, &st, &moved);
        set_recoupled(&mut doc, changed);
    } else {
        let changed = recoupled(&doc, &st);
        set_recoupled(&mut doc, changed);
    }
    let offsets = relinked_offsets(&doc);
    set_relinked_offsets(&mut doc, offsets);
    #[cfg(test)]
    solve_counts::record(joints::Analysis::Placement);
    place_in_by(&mut doc, &st, |doc| solved_on(doc, &st, &joints::Held::new(), joints::Analysis::Placement, layout));
    doc
}

/// [`joints::reach_on`]: every test checks it is the reach on the design laid out afresh.
fn reach_on(doc: &Document, st: &ModelState, r: &joints::Reach, layout: &mut joints::SharedLayout) -> std::result::Result<joints::Reached, String> {
    let found = joints::reach_on(doc, st, r, layout);
    #[cfg(test)]
    same_reach(&found, &joints::reach(doc, st, r));
    found
}

/// [`joints::reach_frame_on`], checked in every test as [`reach_on`] is.
fn reach_frame_on(
    doc: &Document,
    st: &ModelState,
    r: &joints::Reach,
    carry: &mut joints::FrameCarry,
    layout: &mut joints::SharedLayout,
) -> std::result::Result<joints::Reached, String> {
    #[cfg(test)]
    let (mut own_carry, before) = (*carry, *carry);
    let found = joints::reach_frame_on(doc, st, r, carry, layout);
    #[cfg(test)]
    {
        let own = joints::reach_frame(doc, st, r, &mut own_carry);
        same_reach(&found, &own);
        assert!(*carry == own_carry, "the damping carried on from {before:?}");
    }
    found
}

/// Two reaches' answers the same, to the last bit.
#[cfg(test)]
fn same_reach(a: &std::result::Result<joints::Reached, String>, b: &std::result::Result<joints::Reached, String>) {
    let bits = |r: &std::result::Result<joints::Reached, String>| {
        r.as_ref()
            .map(|x| {
                let values: Vec<(u64, Vec<u64>)> = x.values.iter().map(|(id, q)| (*id, q.iter().map(|v| v.to_bits()).collect())).collect();
                (values, x.limits.clone(), x.stopped_by_loop, x.work)
            })
            .map_err(Clone::clone)
    };
    assert_eq!(bits(a), bits(b), "a reach on a shared layout is the reach on its own");
}

/// One of `joint.reach`'s `from`: a joint and the values it starts from (joint.list's units),
/// within its limits.
fn start_values(s: &Session, v: &Value, cmd: &str) -> Result<(u64, Vec<f64>)> {
    let id = joint_id(s, v.get("joint"), cmd)?;
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "`from`: no such joint"))?;
    // A list of numbers only, also for a joint that has no value: a value that is none must not
    // be passed over, leaving the rest to fit.
    let n = j.kind.dofs().len();
    let values = v.get("values").and_then(Value::as_array).ok_or_else(|| bad(cmd, format!("`from`: {} takes {n} finite values", j.name)))?;
    let given: Vec<f64> = values.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>().unwrap_or_else(|| vec![f64::NAN; values.len().max(1)]);
    if given.len() != n || given.iter().any(|x| !x.is_finite() || x.abs() >= 1e9) {
        return Err(bad(cmd, format!("`from`: {} takes {n} finite values", j.name)));
    }
    let mut q: Vec<f64> = given.iter().enumerate().map(|(i, x)| if j.kind.is_angle(i) { x.to_radians() } else { *x }).collect();
    joints::clamp(j, &mut q);
    Ok((id, q))
}

/// `joint.reach`'s `from` for starting from the joint values `start` (joint id → values): those
/// that differ from `design`'s, in joint.list's units. A joint drag passes it on release, so the one
/// reach that applies the drag is the reach its last frame showed.
pub fn reach_from(design: &Document, start: &BTreeMap<u64, Vec<f64>>) -> Value {
    design
        .assembly
        .joints
        .iter()
        .filter_map(|j| Some((j, start.get(&j.id).filter(|q| **q != j.values)?)))
        .map(|(j, q)| {
            let values: Vec<f64> = q.iter().enumerate().map(|(i, v)| if j.kind.is_angle(i) { v.to_degrees() } else { *v }).collect();
            json!({"joint": j.id, "values": values})
        })
        .collect()
}

/// One frame of a joint drag, shown before it is applied (#6325): the reach `joint.reach` with
/// `quiet` does (at a frame's effort, [`joints::reach_frame`]), then the solve that places every
/// occurrence, done to `doc`, the drag's own copy of the design. A drag ran the command on each
/// pointer move, which evaluated the whole design again, re-placed and redrew it and kept an undo
/// step up to date; the drag now shows each frame and applies only the last. Nothing is evaluated
/// here: features that read where parts are, and contact sets, are the command's on release.
/// `carry` is the drag's own, from its first frame to its last.
pub fn reach_preview(
    doc: &mut Document,
    st: &ModelState,
    r: &joints::Reach,
    carry: &mut joints::FrameCarry,
) -> std::result::Result<joints::Reached, String> {
    let reached = joints::reach_frame(doc, st, r, carry);
    if let Ok(x) = &reached {
        for (id, q) in &x.values {
            if let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == *id) {
                j.values.clone_from(q);
            }
        }
    }
    // As `place` does after it.
    let named = doc.has_joint_value_params();
    if !named {
        let changed = reexpressed(doc, st);
        set_reexpressed(doc, changed);
        let changed = recoupled_for(doc, st, &std::collections::HashSet::new());
        set_recoupled(doc, changed);
        let offsets = relinked_offsets(doc);
        set_relinked_offsets(doc, offsets);
    }
    let place = |doc: &mut Document| if named { settle_doc(doc, st, |doc| place_in(doc, st)) } else { place_in(doc, st) };
    let (mut seats, jointed_copies) = place(doc);
    follow_copies_in_pose(doc, st, jointed_copies, |doc| {
        let (again, jointed_copies) = place(doc);
        seats = again;
        jointed_copies
    });
    // Where a copy moved a cam's bearing or guide, the next frame reads the cam from there.
    let behind = cams_left_behind(doc, st, &mut seats);
    set_recoupled(doc, behind);
    reached
}

/// The copies a Pattern of components made go with their part in `doc`, a drag's own copy of the
/// design whose joints were just solved, and so do mirror images, in the order the refresh after
/// the command places them on release. `jointed` are the copies a joint places: they stay where it
/// puts them. A part jointed to a copy that moved needs `place`, which solves the joints again,
/// moves the parts there and returns the copies a joint places.
fn follow_copies_in_pose(doc: &mut Document, st: &ModelState, mut jointed: BTreeSet<u64>, mut place: impl FnMut(&mut Document) -> BTreeSet<u64>) {
    let patterns = crate::has_component_pattern(doc);
    if patterns {
        for _ in 0..3 {
            let Some(next) = crate::reconciled_component_patterns(doc, st, &jointed) else { break };
            *doc = next;
            if !joint_on_a_pattern_copy(doc) {
                break;
            }
            jointed = place(doc);
        }
    }
    // A pattern may repeat a mirror image.
    if follow_mirrors_in_pose(doc, st)
        && patterns
        && let Some(next) = crate::reconciled_component_patterns(doc, st, &jointed)
    {
        *doc = next;
    }
}

/// Whether a joint the solve reads holds a copy that a Pattern of components places.
fn joint_on_a_pattern_copy(doc: &Document) -> bool {
    let active = doc.active_assembly();
    let copies = active.pattern_occurrence_seeds();
    let held = |j: &joints::Joint| !j.suppressed && (copies.contains_key(&j.a.occurrence) || copies.contains_key(&j.b.occurrence));
    active.assembly.joints.iter().any(held)
}

/// A part kept at the mirror image of another (`component.mirror`) goes where its source and
/// plane put it in `doc`, a drag's own copy of the design, as the refresh after the command
/// places it on release. A chain of mirrors settles in as many passes as it is long. Nothing is
/// evaluated: the frame shows placements only. Returns whether one moved.
fn follow_mirrors_in_pose(doc: &mut Document, st: &ModelState) -> bool {
    let mut moved = false;
    for _ in 0..=doc.assembly.mirrors.len().min(solidcraft_doc::occurrence_mirror::MAX_MIRRORS) {
        let (moves, _, _) = solidcraft_doc::occurrence_mirror::follow(doc, Some(st));
        if moves.is_empty() {
            break;
        }
        moved = true;
        for (id, t) in moves {
            if let Some(o) = doc.occurrences.iter_mut().find(|o| o.id == id) {
                o.transform = t;
            }
        }
    }
    moved
}

/// One frame of a joint-handle drag, shown before it is applied: drive joint `id`'s coordinate
/// `index` to `wanted` (clamped, stopping short if a closed loop opens) on `doc`, the drag's own
/// copy of the design, without touching the live session or evaluating features.
/// Returns `(reached_value, stopped_by_loop_joint_name)`.
pub fn drive_preview(doc: &mut Document, st: &ModelState, id: u64, index: usize, wanted: f64) -> (f64, Option<String>) {
    let Some(joint) = doc.assembly.joints.iter().find(|j| j.id == id) else {
        return (wanted, None);
    };
    let dofs = joint.kind.dofs().len();
    if index >= dofs {
        return (wanted, None);
    }
    let from = joint.values.get(index).copied().unwrap_or(0.0);
    let mut clamped = wanted;
    if let Some((lo, hi)) = joint.limits.get(index).copied().flatten() {
        clamped = clamped.clamp(lo.min(hi), hi.max(lo));
    }
    let baseline = doc.clone();
    let held = joints::Held::from([((id, index), from)]);
    // As the drive itself: a joined group nothing fixed reaches stays where the design has it
    // (#26373).
    let solve = |doc: &mut Document| {
        let sol = joints::solve_holding_with_analysis(doc, st, &held, joints::Analysis::Placement).grounded_placements();
        if !sol.world.is_empty() {
            doc.apply_joint_solution(&sol);
        }
        sol
    };
    // With named joint values the followers (expressions and links that read them) settle in each
    // frame, as the command's own solve settles them. Each pass works the cam tables out again, so
    // the cams a pass moves settle within it.
    let named = doc.has_joint_value_params();
    let place = |doc: &mut Document| if named { settle_doc(doc, st, |doc| settle_cams_doc(doc, st, solve)) } else { solve(doc) };
    let try_with = |t: f64, tables: Recoupled| {
        let mut trial = baseline.clone();
        set_recoupled(&mut trial, tables);
        let mut val = from + (clamped - from) * t;
        if let Some(j) = trial.assembly.joints.iter_mut().find(|j| j.id == id) {
            let mut q = j.values.clone();
            if q.len() < dofs {
                q.resize(dofs, 0.0);
            }
            if let Some(slot) = q.get_mut(index) {
                *slot = val;
            }
            joints::clamp(j, &mut q);
            j.exprs.set_value(index, None);
            val = q.get(index).copied().unwrap_or(val);
            j.values = q;
        }
        let sol = place(&mut trial);
        (trial, sol, val)
    };
    // Solved again from the start where the drive moves the part a cam turns on.
    let seats = cam_seats(&baseline);
    let try_at = |t: f64| {
        let mut tried = try_with(t, Vec::new());
        let (mut seats, mut tables) = (seats.clone(), BTreeMap::new());
        for _ in 0..cam_rounds(&seats) {
            let behind = cams_left_behind(&tried.0, st, &mut seats);
            if behind.is_empty() {
                break;
            }
            tables.extend(behind);
            tried = try_with(t, tables.clone().into_iter().collect());
        }
        tried
    };
    let (best_doc, sol, best_val) = try_at(1.0);
    if !sol.conflicts.is_empty() {
        let open_at_start: BTreeSet<u64> = try_at(0.0).1.conflicts.iter().map(|c| c.0).collect();
        let opened = |s: &joints::Solution| s.conflicts.iter().find(|c| !open_at_start.contains(&c.0)).map(|c| c.1.clone());
        if let Some(mut name) = opened(&sol) {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..14 {
                let mid = (lo + hi) / 2.0;
                let (_, mid_sol, _) = try_at(mid);
                match opened(&mid_sol) {
                    None => lo = mid,
                    Some(n) => (hi, name) = (mid, n),
                }
            }
            let (lo_doc, lo_sol, lo_val) = try_at(lo);
            *doc = lo_doc;
            follow_copies_in_pose(doc, st, lo_sol.jointed_copies, |doc| place(doc).jointed_copies);
            return (lo_val, Some(name));
        }
    }
    *doc = best_doc;
    follow_copies_in_pose(doc, st, sol.jointed_copies, |doc| place(doc).jointed_copies);
    (best_val, None)
}

/// The centre of the box around an occurrence's bodies, in its own coordinates (its origin when
/// it has none).
fn body_centre(s: &Session, occ: u64) -> Vec3 {
    let comp = s.doc.occurrences.iter().find(|o| o.id == occ).map(|o| o.component).unwrap_or(0);
    let st = s.model.state();
    st.bodies
        .iter()
        .filter(|b| s.doc.model_body_component(b) == comp)
        .fold(Aabb3::EMPTY, |bb, b| {
            let own = b.body.exact_bounds().unwrap_or(Aabb3::EMPTY);
            // A body its feature builds in another frame than its component's (a part of a
            // linked subassembly) is in the component's through its offset. Its box is placed
            // there by the function that places a body's box already, not worked out again here.
            match s.doc.model_body_offset(b) {
                Some(offset) => bb.union(&super::component::properties::placed_box(offset, &own)),
                None => bb.union(&own),
            }
        })
        .center()
}

/// `key` as the index of a value or a motion link, counted from zero: left out or negative, 0.
/// A fraction names nothing, so it is refused rather than cut to the whole number below it.
fn whole_index(p: &Value, key: &str, cmd: &str) -> Result<usize> {
    let n = num_any(p, key).unwrap_or(0.0);
    if n > 0.0 && n.fract() != 0.0 {
        return Err(bad(cmd, format!("`{key}` must be a whole number")));
    }
    Ok(n.max(0.0) as usize)
}

/// `joint.motion_link`: one value of joint `b` follows one of joint `a`, as `ratio` times it
/// plus `offset`, both given in the units the joints show (degrees, mm). Two joints that one
/// flexible occurrence has from its linked design are refused: that design says how they move
/// together.
fn motion_link(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.motion_link";
    let (a, b) = (joint_id(s, p.get("a"), cmd)?, joint_id(s, p.get("b"), cmd)?);
    if a == b {
        return Err(bad(cmd, "link two different joints"));
    }
    let ratio = num(p, "ratio").ok_or_else(|| bad(cmd, "`ratio` must be a number"))?;
    let (ia, ib) = (whole_index(p, "ia", cmd)?, whole_index(p, "ib", cmd)?);
    let dofs = |id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.kind.dofs().len()).unwrap_or(0);
    if ia >= dofs(a) || ib >= dofs(b) {
        return Err(bad(cmd, "the linked joints need moving values at those indices"));
    }
    // In b's units, like its values and limits (stored in radians for an angle).
    // An expression is kept with it, so the offset follows the parameters it names (#34095).
    let offset = match p.get("offset") {
        Some(v) => value(s, v, is_angle(s, b, ib), cmd)?,
        None => 0.0,
    };
    let offset_expr = typed(p.get("offset"));
    let ratio = ratio * ratio_scale(s, a, ia, b, ib);
    let l = MotionLink { a, ia, b, ib, ratio, offset, coupling: None, lift: Vec::new(), carried_cam: false, offset_expr };
    let replace = validate_motion_link_slot(s, p, cmd, &l)?;
    // Add the link, or put it in place of link `link`, as the coupling commands do. The offset is
    // the one typed, for a plain link keeps exactly what it was given, new or replacing.
    let doc = s.doc_mut();
    let index = match replace {
        Some(i) => {
            if let Some(slot) = doc.assembly.links.get_mut(i) {
                *slot = l;
            }
            i
        }
        None => {
            doc.assembly.links.push(l);
            doc.assembly.links.len() - 1
        }
    };
    let sol = resolve(s);
    reply(cmd, MotionLinkResult { solved: solve_report(&sol, p), link: index, param_warnings: Vec::new() })
}

/// A coupling length: a number (mm), an expression (kept as typed, so it follows the
/// parameters), or `{circle: [x, y, z], occurrence?}`: the round face there, by its radius.
fn size_param(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Size> {
    match p.get(key) {
        Some(Value::Number(n)) => n.as_f64().map(Size::Length).ok_or_else(|| bad(cmd, format!("`{key}` must be a finite length"))),
        Some(Value::String(t)) if t.len() <= 1000 => Ok(Size::Expr(t.trim().to_string())),
        Some(o @ Value::Object(m)) if m.contains_key("circle") => match origin_param(s, Some(o), cmd)? {
            o @ JointOrigin { snap: Snap::CircleCenter { .. }, .. } => Ok(Size::Circle(o)),
            _ => Err(bad(cmd, format!("`{key}`: give a point on the round face, not its centre"))),
        },
        _ => Err(bad(cmd, format!("`{key}` must be a length (mm or an expression) or a round face ({{circle: [x, y, z]}})"))),
    }
}

/// `size_param`, but where the command replaces a motion link a size may be left out and comes
/// from the coupling being replaced: an edit dialog can't re-offer a picked round face, so an
/// edited coupling keeps the sizes it wasn't given.
fn size_param_or(s: &Session, p: &Value, key: &str, cmd: &str, old: Option<&Size>) -> Result<Size> {
    if p.get(key).is_none()
        && let Some(old) = old
    {
        return Ok(old.clone());
    }
    size_param(s, p, key, cmd)
}

/// The coupling of the motion link `link` points at, for the edit path: a command replacing a
/// link takes its definition for what the call leaves out.
fn replaced_coupling<'a>(s: &'a Session, p: &Value) -> Option<&'a Coupling> {
    let i = p.get("link")?.as_u64().and_then(|i| usize::try_from(i).ok())?;
    s.doc.assembly.links.get(i)?.coupling.as_ref()
}

/// A joint's first value that turns (an angle), or that travels (a distance).
fn value_index(s: &Session, id: u64, turn: bool) -> Option<usize> {
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id)?;
    (0..j.kind.dofs().len()).find(|i| j.kind.is_angle(*i) == turn)
}

/// The values a rack or a screw couples: a's turn and b's travel, or a's travel and b's turn.
fn turn_and_travel(s: &Session, a: u64, b: u64, cmd: &str) -> Result<(usize, usize)> {
    match (value_index(s, a, true), value_index(s, b, false), value_index(s, a, false), value_index(s, b, true)) {
        (Some(ia), Some(ib), ..) | (_, _, Some(ia), Some(ib)) => Ok((ia, ib)),
        _ => Err(bad(cmd, "couple a joint that turns (revolute) with one that slides (slider)")),
    }
}

/// Two different joints `a` and `b`.
fn joint_pair(s: &Session, p: &Value, cmd: &str) -> Result<(u64, u64)> {
    let (a, b) = (joint_id(s, p.get("a"), cmd)?, joint_id(s, p.get("b"), cmd)?);
    if a == b {
        return Err(bad(cmd, "couple two different joints"));
    }
    Ok((a, b))
}

fn reverse(p: &Value) -> bool {
    bool_(p, "reverse").unwrap_or(false)
}

/// `joint.gear`: joint `b` turns with joint `a` as two gears of pitch radii `ra` and `rb` would.
/// Both joints need a value that turns.
fn gear(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.gear";
    let (a, b) = joint_pair(s, p, cmd)?;
    let turn = |id: u64| value_index(s, id, true).ok_or_else(|| bad(cmd, "gears need two joints that turn (revolute)"));
    let (ia, ib) = (turn(a)?, turn(b)?);
    let old = match replaced_coupling(s, p) {
        Some(Coupling::Gear { ra, rb, .. }) => Some((ra.clone(), rb.clone())),
        _ => None,
    };
    let c = Coupling::Gear {
        ra: size_param_or(s, p, "ra", cmd, old.as_ref().map(|(r, _)| r))?,
        rb: size_param_or(s, p, "rb", cmd, old.as_ref().map(|(_, r)| r))?,
        internal: bool_(p, "internal").unwrap_or(false),
        reverse: reverse(p),
    };
    reply(
        cmd,
        couple(
            s,
            p,
            cmd,
            MotionLink { a, ia, b, ib, ratio: 1.0, offset: 0.0, coupling: Some(c), lift: Vec::new(), carried_cam: false, offset_expr: None },
        )?,
    )
}

/// `joint.rack_pinion`: a joint that turns and a joint that slides, given in either order, move
/// together as a pinion of pitch radius `radius` and its rack.
fn rack_pinion(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.rack_pinion";
    let (a, b) = joint_pair(s, p, cmd)?;
    let (ia, ib) = turn_and_travel(s, a, b, cmd)?;
    let old = match replaced_coupling(s, p) {
        Some(Coupling::RackPinion { radius, .. }) => Some(radius.clone()),
        _ => None,
    };
    let c = Coupling::RackPinion { radius: size_param_or(s, p, "radius", cmd, old.as_ref())?, reverse: reverse(p) };
    reply(
        cmd,
        couple(
            s,
            p,
            cmd,
            MotionLink { a, ia, b, ib, ratio: 1.0, offset: 0.0, coupling: Some(c), lift: Vec::new(), carried_cam: false, offset_expr: None },
        )?,
    )
}

/// `joint.screw`: a turn drives a travel of `pitch` for each turn, between a joint that turns
/// and one that slides or, with `joint`, within one joint that does both.
fn screw(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.screw";
    let (a, ia, b, ib) = match p.get("joint") {
        Some(v) => {
            let id = joint_id(s, Some(v), cmd)?;
            match (value_index(s, id, true), value_index(s, id, false)) {
                (Some(ia), Some(ib)) => (id, ia, id, ib),
                _ => return Err(bad(cmd, "a screw on one joint needs a joint that turns and slides (cylindrical); or give a and b")),
            }
        }
        None => {
            let (a, b) = joint_pair(s, p, cmd)?;
            let (ia, ib) = turn_and_travel(s, a, b, cmd)?;
            (a, ia, b, ib)
        }
    };
    let old = match replaced_coupling(s, p) {
        Some(Coupling::Screw { pitch, .. }) => Some(pitch.clone()),
        _ => None,
    };
    let c = Coupling::Screw { pitch: size_param_or(s, p, "pitch", cmd, old.as_ref())?, reverse: reverse(p) };
    reply(
        cmd,
        couple(
            s,
            p,
            cmd,
            MotionLink { a, ia, b, ib, ratio: 1.0, offset: 0.0, coupling: Some(c), lift: Vec::new(), carried_cam: false, offset_expr: None },
        )?,
    )
}

/// `joint.cam`: the follower's joint `b`, a slider or a revolute, follows the outline of a cam
/// that turns on revolute joint `a`. The follower rides the cam from the side it is on now,
/// unless `flip` asks for the other.
fn cam_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.cam";
    let (a, b) = joint_pair(s, p, cmd)?;
    let kind = |id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.kind);
    if kind(a) != Some(JointKind::Revolute) {
        return Err(bad(cmd, "the cam (a) turns on a revolute joint"));
    }
    let oscillating = match kind(b) {
        Some(JointKind::Slider) => false,
        Some(JointKind::Revolute) => true,
        _ => return Err(bad(cmd, "the follower (b) is a slider or a revolute joint")),
    };
    // A cam link being replaced: an edit dialog can't re-offer a picked profile or round face, so
    // the command keeps the definition of the link it replaces for everything it is not given.
    let old = match replaced_coupling(s, p) {
        Some(Coupling::Cam(c)) => Some(c.clone()),
        _ => None,
    };
    let follower = match (str_(p, "follower"), old.as_ref()) {
        (Some("knife"), _) => Follower::Knife,
        (Some("roller"), _) => Follower::Roller {
            radius: size_param_or(
                s,
                p,
                "radius",
                cmd,
                match old.as_ref().map(|c| &c.follower) {
                    Some(Follower::Roller { radius }) => Some(radius),
                    _ => None,
                },
            )?,
        },
        (Some("flat"), _) => Follower::Flat,
        (Some(_), _) => return Err(bad(cmd, "`follower` is knife, roller or flat")),
        (None, Some(c)) => c.follower.clone(),
        (None, None) => Follower::Knife,
    };
    let old_tip = old.as_ref().and_then(|c| c.tip.clone());
    if oscillating && p.get("tip").is_none() && old_tip.is_none() && !matches!(follower, Follower::Roller { radius: Size::Circle(_) }) {
        return Err(bad(cmd, "an oscillating follower needs `tip`: its knife's point or its roller's centre ({circle: [x, y, z]} on the roller)"));
    }
    let tip = match p.get("tip") {
        Some(v) => Some(origin_param(s, Some(v), cmd)?),
        None => old_tip,
    };
    let profile = match old.as_ref().filter(|_| p.get("profile").is_none()) {
        Some(c) => c.profile.clone(),
        None => cam_profile(s, p, cmd)?,
    };
    let mut c = Cam { profile, follower, tip, reverse: false };
    let probe = MotionLink { a, ia: 0, b, ib: 0, ratio: 1.0, offset: 0.0, coupling: None, lift: Vec::new(), carried_cam: false, offset_expr: None };
    let st = s.model.state();
    let side = cam::default_reverse(&s.doc, &st, &probe, &c).map_err(|e| bad(cmd, e.to_string()))?;
    // `flip` left out when replacing a cam link: it keeps riding from the side it rides from now.
    let flip = match bool_(p, "flip") {
        Some(f) => f,
        None => match old.as_ref() {
            Some(c) => side != c.reverse,
            None => false,
        },
    };
    c.reverse = side != flip;
    let offset = cam::follower_offset(&s.doc, &st, &probe, &c).map_err(|e| bad(cmd, e.to_string()))?;
    let reverse = c.reverse;
    let coupled = couple(s, p, cmd, MotionLink { coupling: Some(Coupling::Cam(c)), ..probe })?;
    let lift = s.doc.assembly.links.get(coupled.link).and_then(|l| lift_info(l, oscillating));
    reply(
        cmd,
        CamResult {
            solved: coupled.solved,
            link: coupled.link,
            lift,
            reverse,
            follower_offset: (!oscillating).then_some(offset),
            param_warnings: Vec::new(),
        },
    )
}

/// A cam's follower travel over a turn of the cam: b's lowest and highest values and their
/// difference, in degrees (`angle`) or mm; `None` for a table that is not whole.
fn lift_info(l: &MotionLink, angle: bool) -> Option<CamLift> {
    // A table that is not whole (a hand-edited file) moves nothing, and says so.
    if l.lift.len() != cam::CAM_SAMPLES {
        return None;
    }
    let unit = |v: f64| if angle { v.to_degrees() } else { v };
    let (lo, hi) = l.lift.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let (lo, hi) = (unit(lo + l.offset), unit(hi + l.offset));
    Some(CamLift { min: lo, max: hi, rise: hi - lo, unit: if angle { ValueUnit::Deg } else { ValueUnit::Mm } })
}

/// A cam's profile: a sketch's closed profile (kept by its outer loop's curve ids, so the sketch's
/// other profiles may change), or picked edges of the cam's bodies (kept in the component's
/// coordinates with the edges' names).
fn cam_profile(s: &Session, p: &Value, cmd: &str) -> Result<CamProfile> {
    let v = p.get("profile").ok_or_else(|| bad(cmd, "`profile` is required: {sketch: id|name} or {edges: [[x, y, z], …]}"))?;
    if let Some(sk) = v.get("sketch") {
        let sketch = super::features::sketch_id(s, Some(sk), cmd, "profile.sketch")?;
        let st = s.model.state();
        let solved =
            st.sketches.iter().find(|x| x.feature == sketch).ok_or_else(|| bad(cmd, "that sketch is not evaluated (it is after the marker?)"))?;
        let picked = match v.get("index") {
            None => cam::sketch_profile(solved, &[]),
            Some(i) => i.as_u64().and_then(|i| usize::try_from(i).ok()).and_then(|i| solved.profiles.get(i)),
        };
        let profile = picked.ok_or_else(|| bad(cmd, "the sketch has no such closed profile (an open curve makes none)"))?;
        return Ok(CamProfile::Sketch { sketch, curves: profile.outer_curves.clone() });
    }
    let Some(Value::Array(pts)) = v.get("edges") else {
        return Err(bad(cmd, "`profile` is {sketch: id|name} or {edges: [[x, y, z], …]}"));
    };
    if pts.is_empty() || pts.len() > cam::MAX_PROFILE_EDGES {
        return Err(bad(cmd, format!("pick 1 to {} edges", cam::MAX_PROFILE_EDGES)));
    }
    let world: Vec<Vec3> = pts.iter().map(vec3).collect::<Option<_>>().ok_or_else(|| bad(cmd, "`edges` are finite [x, y, z] points"))?;
    let occurrence = match v.get("occurrence") {
        Some(o) => occurrence_id(s, Some(o), cmd)?,
        None => world.first().and_then(|w| occurrence_at(s, *w)).ok_or_else(|| bad(cmd, "no body there"))?,
    };
    let t = if occurrence == 0 { solidcraft_doc::IDENTITY } else { joints::occurrence_world(&s.doc, occurrence) };
    let inv = solidcraft_doc::mat_inverse(&t).ok_or_else(|| bad(cmd, "occurrence transform"))?;
    let picks: Vec<Vec3> = world.iter().map(|w| solidcraft_doc::apply_point(&inv, *w)).collect();
    let comp = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component).unwrap_or(0);
    let st = s.model.state();
    let bodies: Vec<&solidcraft_doc::ModelBody> = st.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).collect();
    // Each body's edges drawn within a chord of their exact curves (a mesh body's: its polylines),
    // read once for every pick; a body the kernel cannot draw passes no edge near.
    let edges: Vec<Vec<Vec<Vec3>>> = bodies.iter().map(|b| b.body.edge_polylines((b.body.size() * 2e-3).max(1e-3)).unwrap_or_default()).collect();
    // Each pick's edge name on the body whose edges pass nearest it.
    let names = picks
        .iter()
        .map(|q| {
            let near = |i: usize| {
                edges
                    .get(i)
                    .into_iter()
                    .flatten()
                    .flat_map(|e| e.windows(2))
                    .filter_map(|w| Some(q.dist_to_segment(*w.first()?, *w.get(1)?)))
                    .fold(f64::MAX, f64::min)
            };
            (0..bodies.len())
                .min_by(|x, y| near(*x).total_cmp(&near(*y)))
                .and_then(|i| bodies.get(i))
                .and_then(|b| solidcraft_doc::naming::edge_names_at(b, &[*q]).into_iter().next())
                .unwrap_or_default()
        })
        .collect();
    Ok(CamProfile::Edges { occurrence, picks, names })
}

/// Validate adding or replacing a motion link (`link` index in `p`), enforcing the single-follower
/// and acyclic-chain invariants shared by `joint.motion_link` and the coupling commands
/// (`joint.gear`, `joint.rack_pinion`, `joint.screw`, `joint.cam`).
fn validate_motion_link_slot(s: &Session, p: &Value, cmd: &str, l: &MotionLink) -> Result<Option<usize>> {
    let links = &s.doc.assembly.links;
    let replace = match p.get("link") {
        None => None,
        Some(v) => {
            Some(v.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < links.len()).ok_or_else(|| bad(cmd, "no such motion link"))?)
        }
    };
    if replace.is_none() && links.len() >= joints::MAX_JOINTS {
        return Err(bad(cmd, "too many motion links"));
    }
    let replaced = replace.and_then(|i| links.get(i)).map(|was| (was.a, was.b));
    if let Some(why) = [Some((l.a, l.b)), replaced].into_iter().flatten().find_map(|(a, b)| super::component_link::linked_coupling_refusal(s, a, b)) {
        return Err(bad(cmd, why));
    }
    let others: Vec<&MotionLink> = links.iter().enumerate().filter(|(i, _)| Some(*i) != replace).map(|(_, k)| k).collect();
    let name = |id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.name.clone()).unwrap_or_default();
    if others.iter().any(|k| (k.b, k.ib) == (l.b, l.ib)) {
        return Err(bad(cmd, format!("{} already follows a motion link: couple it the other way round (as a)", name(l.b))));
    }
    // The values that set a's, back through every upstream link: b among them would make a cycle.
    // Traverse all incoming edges so a legacy hand-edited design with multiple links into one
    // value cannot hide a cycle behind the first match.
    let mut visited = BTreeSet::from([(l.a, l.ia)]);
    let mut stack = vec![(l.a, l.ia)];
    while let Some(at) = stack.pop() {
        if at == (l.b, l.ib) {
            return Err(bad(cmd, format!("{} already drives {} through motion links", name(l.b), name(l.a))));
        }
        for k in &others {
            if (k.b, k.ib) == at && visited.insert((k.a, k.ia)) {
                stack.push((k.a, k.ia));
            }
        }
    }
    Ok(replace)
}

/// Add a coupling's motion link, or put it in place of link `link`: its ratio worked out from its
/// sizes, its offset leaving b where it is (the teeth mesh as they are now), for a new link and
/// one put in place of another alike.
fn couple(s: &mut Session, p: &Value, cmd: &str, mut l: MotionLink) -> Result<CouplingResult> {
    let replace = validate_motion_link_slot(s, p, cmd, &l)?;
    (l.ratio, l.lift) =
        joints::coupling_values(&s.doc, &s.model.state(), &l).unwrap_or(Ok((l.ratio, Vec::new()))).map_err(|e| bad(cmd, e.to_string()))?;
    let vals = active_joint_values(&s.doc);
    let value = |id: u64, i: usize| {
        vals.get(&id).or_else(|| s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| &j.values)).and_then(|q| q.get(i)).copied().unwrap_or(0.0)
    };
    // New or put in place of another (turned the other way, a ring gear now), b keeps where it
    // is: the gears stay in mesh at the pose they are in. (A radius edited in the design keeps
    // the offset instead, so the gears turn from where they meshed when they were coupled.)
    l.offset = value(l.b, l.ib) - MotionLink { offset: 0.0, ..l.clone() }.follow(value(l.a, l.ia));
    if !l.offset.is_finite() {
        return Err(bad(cmd, "the coupling gives the driven joint no value where it is"));
    }
    let shown = l.ratio / ratio_scale(s, l.a, l.ia, l.b, l.ib);
    let doc = s.doc_mut();
    let index = match replace {
        Some(i) => {
            if let Some(slot) = doc.assembly.links.get_mut(i) {
                *slot = l;
            }
            i
        }
        None => {
            doc.assembly.links.push(l);
            doc.assembly.links.len() - 1
        }
    };
    let sol = resolve(s);
    Ok(CouplingResult { solved: solve_report(&sol, p), link: index, ratio: shown, param_warnings: Vec::new() })
}

fn is_angle(s: &Session, joint: u64, i: usize) -> bool {
    s.doc.assembly.joints.iter().find(|j| j.id == joint).is_some_and(|j| j.kind.is_angle(i))
}

/// A link's `ratio` is in b's units per a's (mm per degree, degrees per mm) and stored per
/// radian: the given one times this is the stored one.
fn ratio_scale(s: &Session, a: u64, ia: usize, b: u64, ib: usize) -> f64 {
    let unit = |angle: bool| if angle { 1f64.to_radians() } else { 1.0 };
    unit(is_angle(s, b, ib)) / unit(is_angle(s, a, ia))
}

/// `joint.limits`: sets the limits of one value of a joint, or clears them when neither is
/// given, then brings the joint's values inside its limits and solves.
fn limits(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.limits";
    let id = joint_id(s, p.get("joint"), cmd)?;
    if let Some(why) = super::component_link::linked_joint_refusal(s, id, super::component_link::LinkedJointAsk::Change) {
        return Err(bad(cmd, why));
    }
    let i = whole_index(p, "index", cmd)?;
    let kind = s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.kind).ok_or_else(|| bad(cmd, "joint"))?;
    if i >= kind.dofs().len() {
        return Err(bad(cmd, "no such value"));
    }
    let lim = match (p.get("min"), p.get("max")) {
        (Some(lo), Some(hi)) => Some(limit_pair(s, lo, hi, kind.is_angle(i), cmd)?),
        (None, None) => None,
        _ => return Err(bad(cmd, "give both `min` and `max`, or neither to clear")),
    };
    let doc = s.doc_mut();
    let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id) else { return Err(bad(cmd, "joint")) };
    j.limits.resize(kind.dofs().len(), None);
    if let Some(slot) = j.limits.get_mut(i) {
        *slot = lim;
    }
    // An end typed as an expression keeps it, so the limit follows its parameters (#20242).
    j.exprs.set_limit(i, [typed(p.get("min")), typed(p.get("max"))]);
    let mut q = j.values.clone();
    q.resize(kind.dofs().len(), 0.0);
    joints::clamp(j, &mut q);
    j.values = q;
    let sol = resolve(s);
    reply(cmd, SolveResult { solved: solve_report(&sol, p), omitted: None, param_warnings: Vec::new() })
}

const ORIGIN_FRAME_CONTRACT: crate::schema::TypedContract<crate::schema::joints::OriginFrameParams> = crate::schema::TypedContract::new();

/// Mark a named joint origin as a frame for robot exports, or stop marking it.
fn origin_frame(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.origin_frame";
    let name = str_(p, "origin").ok_or_else(|| bad(cmd, "give `origin`"))?;
    let frame = bool_(p, "frame").ok_or_else(|| bad(cmd, "give `frame`"))?;
    if !s.doc.assembly.origins.iter().any(|o| o.name == name) {
        return Err(bad(cmd, format!("no joint origin `{name}`")));
    }
    let name = name.to_string();
    if let Some(o) = s.doc_mut().assembly.origins.iter_mut().find(|o| o.name == name) {
        o.export_frame = frame;
    }
    Ok(json!({"origin": name, "frame": frame}))
}

const DYNAMICS_CONTRACT: crate::schema::TypedContract<crate::schema::joints::JointDynamicsParams> = crate::schema::TypedContract::new();

/// Set or clear what a simulator reads for one joint value.
fn dynamics(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.dynamics";
    let id = joint_id(s, p.get("joint"), cmd)?;
    let i = match p.get("index") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "`index` must be a whole number, 0 or more"))?,
    };
    let kind = s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.kind).ok_or_else(|| bad(cmd, "joint"))?;
    if i >= kind.dofs().len() {
        return Err(bad(cmd, "no such value"));
    }
    let given = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => num(p, k).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be a number"))),
    };
    let drive = match (given("drive_stiffness")?, given("drive_damping")?, given("drive_target")?) {
        (None, None, None) => None,
        (Some(stiffness), damping, target) => Some(joints::JointDrive { stiffness, damping: damping.unwrap_or(0.0), target: target.unwrap_or(0.0) }),
        (None, ..) => return Err(bad(cmd, "a drive needs `drive_stiffness`: `drive_damping` and `drive_target` set the rest of it")),
    };
    let asked = JointDynamics {
        effort: given("effort")?,
        velocity: given("velocity")?,
        damping: given("damping")?,
        friction: given("friction")?,
        armature: given("armature")?,
        drive,
    };
    if asked.sane() != asked {
        return Err(bad(
            cmd,
            format!(
                "effort and velocity must be above 0, damping, friction, armature and the drive's stiffness and damping 0 or more, and none above {}",
                joints::MAX_DYNAMICS
            ),
        ));
    }
    let slot = (asked != JointDynamics::default()).then_some(asked);
    let doc = s.doc_mut();
    let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id) else { return Err(bad(cmd, "joint")) };
    j.dynamics.resize(kind.dofs().len(), None);
    if let Some(d) = j.dynamics.get_mut(i) {
        *d = slot;
    }
    if j.dynamics.iter().all(Option::is_none) {
        j.dynamics.clear();
    }
    let drive = asked.drive.map(|d| json!({"stiffness": d.stiffness, "damping": d.damping, "target": d.target}));
    Ok(json!({
        "joint": id, "index": i, "effort": asked.effort, "velocity": asked.velocity, "damping": asked.damping, "friction": asked.friction,
        "armature": asked.armature, "drive": drive,
    }))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("set").is_some() {
        return Err(bad("joint.edit", "unknown key `set`; give offset, angle or other joint edits as top-level parameters"));
    }
    edit_joint(s, p, true)
}

/// The largest offset a joint can hold, in mm (the solver leaves out a joint beyond it).
const MAX_JOINT_OFFSET: f64 = 1e9;

/// What shifting b by `world` (mm, in world coordinates) relative to a is in a's frame (#24112):
/// the change of `offset_xy` and `offset`. Only a plain rigid joint, whose relative pose these
/// three numbers are, can be shifted so; any other is refused, naming it.
fn local_shift(s: &Session, j: &Joint, world: Vec3, cmd: &str) -> Result<Vec3> {
    if j.kind != JointKind::Rigid || j.constraint.is_some() {
        return Err(bad(cmd, format!("{} is not a plain rigid joint: only those can be kept or shifted in world coordinates", j.name)));
    }
    let frame = s.doc.origin_world(&s.model.state(), &j.a).map_err(|e| bad(cmd, format!("{}: its side a cannot be placed ({e})", j.name)))?;
    let inverse = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, format!("{}: its frame is singular", j.name)))?;
    let local = solidcraft_doc::apply_vector(&inverse, world);
    let beyond = |x: f64| !(x.is_finite() && x.abs() < MAX_JOINT_OFFSET);
    if !local.is_finite() || beyond(j.offset_xy[0] + local.x) || beyond(j.offset_xy[1] + local.y) || beyond(j.offset + local.z) {
        return Err(bad(cmd, format!("{}: the shift takes an offset beyond {MAX_JOINT_OFFSET} mm", j.name)));
    }
    Ok(local)
}

/// The expression and the shift in `(expression) + 5 mm` (or `- 5 mm`), the form [`shifted_expression`]
/// writes: `None` for an expression written any other way, which is never read as one.
fn split_shift(expr: &str) -> Option<(&str, f64)> {
    let rest = expr.strip_suffix(" mm")?;
    let (head, number) = rest.rsplit_once(' ')?;
    let (inner, sign) = head.rsplit_once(' ')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let magnitude: f64 = number.parse().ok().filter(|m: &f64| m.is_finite())?;
    let inner = inner.strip_prefix('(')?.strip_suffix(')')?;
    // The first bracket closes at the last one: `(a) + (b)` is not `(…)` around one expression.
    let mut depth = 0_i64;
    for c in inner.chars() {
        depth += i64::from(c == '(') - i64::from(c == ')');
        if depth < 0 {
            return None;
        }
    }
    (depth == 0).then_some(())?;
    match sign {
        "+" => Some((inner, magnitude)),
        "-" => Some((inner, -magnitude)),
        _ => None,
    }
}

/// `expr` with `shift` mm added: the expression a number follows keeps its parameters and gains
/// the shift, so the joint holds the part where it went and still follows them when they change.
/// A shift this function wrote before is added to, not wrapped again (the parser stops at 64
/// brackets deep), and a total of nothing gives the expression back as it was.
fn shifted_expression(expr: &str, shift: f64) -> String {
    let expr = solidcraft_doc::expr::without_formula_marker(expr).trim();
    let (base, total) = match split_shift(expr) {
        Some((base, before)) => (base.trim(), before + shift),
        None => (expr, shift),
    };
    if total.abs() < 1e-9 && base != expr {
        return base.to_string();
    }
    let sign = if total < 0.0 { '-' } else { '+' };
    format!("({base}) {sign} {} mm", total.abs())
}

/// Adds `by` mm to one number of a joint's pose and to the expression it follows, if any. A part
/// of the shift below 1e-9 mm is the rounding of the frame, and changes nothing.
fn add_to(number: &mut f64, expr: &mut Option<String>, by: f64) {
    if by.abs() < 1e-9 {
        return;
    }
    *number += by;
    if let Some(e) = expr {
        *e = shifted_expression(e, by);
    }
}

/// Adds `local` (from [`local_shift`]) to the joint's relative pose. A number that follows an
/// expression keeps it, with the shift added to it.
fn add_shift(j: &mut Joint, local: Vec3) {
    let [x, y] = &mut j.offset_xy;
    add_to(x, &mut j.exprs.offset_x, local.x);
    add_to(y, &mut j.exprs.offset_y, local.y);
    add_to(&mut j.offset, &mut j.exprs.offset, local.z);
}

/// `occurrence.move`'s `keep_joints` (#24112): the joints that hold `occurrence` to the fixed
/// parts take its shift by `world` (mm), so they hold it where it goes: same names, same partners.
/// A joint is "toward the fixed set" when its other end is connected to the root or a grounded
/// part through joints that do not pass through `occurrence`; the others (a screw or a lid the
/// part carries) are left as they are and follow the part. A joint end inside the occurrence (its
/// `inside` path) is the occurrence's. Returns the joints as they were, for [`restore_joints`].
/// Nothing changes when a joint toward the fixed set is not a plain rigid joint. The fixed set is
/// the solver's: the root and grounded parts, or with none involved the first joint's side a (the
/// outermost part joined to it that it sits in, if there is one).
pub(super) fn shift_joints_of(s: &mut Session, occurrence: u64, world: Vec3, cmd: &str) -> Result<Vec<Joint>> {
    let node = |o: &JointOrigin| if o.occurrence == occurrence || o.inside.contains(&occurrence) { occurrence } else { o.occurrence };
    let live: Vec<&Joint> = s.doc.assembly.joints.iter().filter(|j| !j.suppressed).collect();
    let mut fixed: BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| o.grounded && o.id != occurrence).map(|o| o.id).collect();
    fixed.insert(0);
    // As the solver fixes them: the root and the grounded parts; with no joint on any of them, the
    // first joint's side a or the joined part it sits in (when that is `occurrence`, everything is
    // carried and nothing is shifted).
    let anchored: BTreeSet<u64> = s.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id).chain([0]).collect();
    if !live.iter().any(|j| anchored.contains(&j.a.occurrence) || anchored.contains(&j.b.occurrence))
        && let Some(first) = live.first()
    {
        // The one the solve held among the parts the joints join to that side: the side itself or
        // the part it sits in. `fixed` has the grounded parts no joint reaches too.
        let mut group = BTreeSet::from([first.a.occurrence]);
        let mut open = vec![first.a.occurrence];
        while let Some(at) = open.pop() {
            for j in &live {
                let (a, b) = (j.a.occurrence, j.b.occurrence);
                let next = if a == at { b } else { a };
                if (a == at || b == at) && group.insert(next) {
                    open.push(next);
                }
            }
        }
        let held = joints::solve(&s.doc, &s.model.state()).fixed.into_iter().find(|id| group.contains(id));
        let seed = held.filter(|&id| id != first.a.occurrence).unwrap_or_else(|| node(&first.a));
        if seed == occurrence {
            return Ok(Vec::new());
        }
        fixed.insert(seed);
    }
    let mut open: Vec<u64> = fixed.iter().copied().collect();
    while let Some(at) = open.pop() {
        for j in &live {
            let (a, b) = (node(&j.a), node(&j.b));
            if a == occurrence || b == occurrence {
                continue;
            }
            let next = if a == at {
                b
            } else if b == at {
                a
            } else {
                continue;
            };
            if fixed.insert(next) {
                open.push(next);
            }
        }
    }
    let mut shifts = Vec::new();
    let mut saved = Vec::new();
    for j in &live {
        let (a, b) = (node(&j.a), node(&j.b));
        if a == b || (a != occurrence && b != occurrence) {
            continue;
        }
        let other = if a == occurrence { b } else { a };
        if !fixed.contains(&other) {
            continue;
        }
        // b moves with the part when it is b's; when it is a's, b moves the other way relative to it.
        let by_b = if b == occurrence { world } else { Vec3::new(-world.x, -world.y, -world.z) };
        shifts.push((j.id, local_shift(s, j, by_b, cmd)?));
        saved.push((*j).clone());
    }
    for (id, local) in shifts {
        if let Some(j) = s.doc_mut().assembly.joints.iter_mut().find(|j| j.id == id) {
            add_shift(j, local);
        }
    }
    Ok(saved)
}

/// Puts joints back as [`shift_joints_of`] gave them, and solves again.
pub(super) fn restore_joints(s: &mut Session, saved: Vec<Joint>) {
    for old in saved {
        if let Some(j) = s.doc_mut().assembly.joints.iter_mut().find(|j| j.id == old.id) {
            *j = old;
        }
    }
    s.refresh();
}

/// The new name `p` gives joint `id` in an edit, if it changes it. A new name over 128 characters
/// is refused before anything changes, as the other renames refuse it, in the name of the command
/// `called`; the joint's own name (joint.create takes any) is kept whatever its length, spaces
/// round it or not, and a blank one changes nothing.
fn edited_name(s: &Session, id: u64, p: &Value, called: &str) -> Result<Option<String>> {
    let Some(n) = str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) else { return Ok(None) };
    let own = s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.name.trim());
    if own == Some(n) {
        return Ok(None);
    }
    if n.chars().count() > 128 {
        return Err(bad(called, "`name` must be at most 128 characters"));
    }
    Ok(Some(n.to_string()))
}

fn apply_joint_kind_change(j: &mut Joint, k: JointKind, plain: bool) {
    let was = j.kind;
    j.kind = k;
    j.reverse &= k == JointKind::Revolute;
    // A constraint changed to another kind of joint is a plain joint now: its tag would keep
    // restarting it, and a tangent's gap expression would leave the radius out of its offset.
    if k != was && plain {
        if j.constraint == Some(joints::Constraint::Tangent) {
            j.exprs.offset = None;
        }
        j.constraint = None;
    }
    j.values.resize(k.dofs().len(), 0.0);
    // A value that changes unit with the type starts at 0, as on a new joint: a turn's 30 degrees
    // kept as 0.524 mm slid the part, and Revert Position slid it to a captured turn likewise.
    zero_changed_units(&mut j.values, was, k);
    if let Some(captured) = &mut j.captured {
        zero_changed_units(captured, was, k);
    }
    j.limits.resize(k.dofs().len(), None);
    // A limit whose value changes unit with the type goes, as its expression does below: a turn's
    // 0..90 degrees kept as a slide's 0..1.5708 mm held the slide at 1.57 mm.
    for (i, limit) in j.limits.iter_mut().enumerate() {
        if was.is_angle(i) != k.is_angle(i) {
            *limit = None;
        }
    }
    j.value_params.truncate(k.dofs().len());
    // A named value that changes unit with the type loses its name (a type change that would
    // leave a reader without it is refused before: `kind_change_keeps_value_params`).
    for (i, name) in j.value_params.iter_mut().enumerate() {
        if was.is_angle(i) != k.is_angle(i) {
            *name = None;
        }
    }
    while j.value_params.last().is_some_and(Option::is_none) {
        j.value_params.pop();
    }
    j.dynamics.truncate(k.dofs().len());
    // A value's effort, velocity, damping and friction go with its unit too: they are kept in N or
    // N m, m/s or rad/s, and a turn's 2 rad/s was kept as a slide's 2 m/s.
    for (i, d) in j.dynamics.iter_mut().enumerate() {
        if was.is_angle(i) != k.is_angle(i) {
            *d = None;
        }
    }
    j.exprs.values.truncate(k.dofs().len());
    j.exprs.limits.truncate(k.dofs().len());
    // A value that changes unit with the type (a slide becoming a turn) drops its expression,
    // which would no longer work out and leave the joint out of the solve.
    for i in 0..j.exprs.values.len() {
        if was.is_angle(i) != k.is_angle(i) {
            j.exprs.set_value(i, None);
        }
    }
    for i in 0..j.exprs.limits.len() {
        if was.is_angle(i) != k.is_angle(i) {
            j.exprs.set_limit(i, [None, None]);
        }
    }
    if k == JointKind::Rigid {
        j.base_values = None;
        j.base_exprs.clear();
    } else {
        if let Some(base) = &mut j.base_values {
            base.resize(k.dofs().len(), 0.0);
            zero_changed_units(base, was, k);
        }
        j.base_exprs.truncate(k.dofs().len());
        for (i, slot) in j.base_exprs.iter_mut().enumerate() {
            if was.is_angle(i) != k.is_angle(i) {
                *slot = None;
            }
        }
        j.base_exprs = crate::normalize_joint_exprs(&j.base_exprs, k.dofs().len());
    }
}

/// Sets to 0 each value of a joint that is an angle for one of the types `was` and `k` and a
/// distance for the other.
fn zero_changed_units(values: &mut [f64], was: JointKind, k: JointKind) {
    for (i, v) in values.iter_mut().enumerate() {
        if was.is_angle(i) != k.is_angle(i) {
            *v = 0.0;
        }
    }
}

/// A change of joint `id`'s type in the timeline's Capture Position records: a value that changes
/// unit is recorded as 0 with no expression, as the joint's own value is.
fn reset_incompatible_captures(doc: &mut Document, id: u64, was_kind: JointKind, k: JointKind) {
    if k == was_kind {
        return;
    }
    for f in &mut doc.features {
        let solidcraft_doc::FeatureKind::CapturePosition { joints, .. } = &mut f.kind else { continue };
        for captured in joints.iter_mut().filter(|c| c.joint == id) {
            reset_captured(captured, was_kind, k);
        }
    }
}

/// [`reset_incompatible_captures`] on the session: the records in its design, and the copy of them
/// it last synchronized the joints from. Without the second, the rewrite would read as a new
/// capture and put every captured value over the joint's current ones.
fn reset_session_captures(s: &mut Session, id: u64, was_kind: JointKind, k: JointKind) {
    reset_incompatible_captures(s.doc_mut(), id, was_kind, k);
    if let Some(captured) = s.last_capture_state.as_mut().and_then(|(_, joints)| joints.get_mut(&id)) {
        reset_captured(captured, was_kind, k);
    }
}

fn reset_captured(captured: &mut solidcraft_doc::CapturedJoint, was_kind: JointKind, k: JointKind) {
    zero_changed_units(&mut captured.values, was_kind, k);
    for (i, e) in captured.exprs.iter_mut().enumerate() {
        if was_kind.is_angle(i) != k.is_angle(i) {
            *e = None;
        }
    }
}

/// The value of a joint of type `k` that takes over a motion study's key on value `i` of type
/// `was`. A slider, a revolute and a cylindrical joint move along and about one axis, so it is the
/// value of the same name, wherever it stands. Between other types it is the value at the same
/// place, when both are angles or both distances. `None`: the key has nowhere to go.
fn study_key_value(was: JointKind, k: JointKind, i: usize) -> Option<usize> {
    let on_one_axis = |kind| matches!(kind, JointKind::Slider | JointKind::Revolute | JointKind::Cylindrical);
    if on_one_axis(was) && on_one_axis(k) {
        let name = was.dofs().get(i)?;
        return k.dofs().iter().position(|value| value == name);
    }
    (i < k.dofs().len() && was.is_angle(i) == k.is_angle(i)).then_some(i)
}

/// A change of joint `id`'s type from `was_kind` to `k` in the motion studies: each key goes to
/// the value [`study_key_value`] finds for it, with its expressions and formulas, which keep their
/// unit. One that has none goes, as a deleted joint's keys go: kept, a slide's 20 mm was played as
/// a turn of 20 radians (#43991). Returns a line for each key moved or dropped.
fn clear_incompatible_study_keys(doc: &mut Document, id: u64, was_kind: JointKind, k: JointKind) -> Vec<String> {
    let mut changes = Vec::new();
    if k == was_kind {
        return changes;
    }
    let joint = doc.joint(id).map_or_else(|| id.to_string(), |j| j.name.clone());
    let kind = filter::kind_name(k);
    for study in &mut doc.assembly.studies {
        let title = &study.name;
        study.keys.retain_mut(|key| {
            if key.joint != id {
                return true;
            }
            let value = was_kind.dofs().get(key.index).copied().unwrap_or("value");
            let Some(index) = study_key_value(was_kind, k, key.index) else {
                changes.push(format!("motion study {title}: the {value} key of {joint} is dropped, as the joint is now {kind}"));
                return false;
            };
            if index != key.index {
                changes.push(format!("motion study {title}: the {value} key of {joint} now has index {index}, as the joint is now {kind}"));
                key.index = index;
            }
            true
        });
    }
    changes
}

/// A change of joint `id`'s type from `was` to `k` in what else keeps the joint's plain values: the
/// positions of drawing views and the kept motion traces. Each value goes on as the one of the new
/// type that means the same ([`JointKind::value_in`]): kept as it was, a slide's 20 mm was drawn as
/// a turn of 20 radians (#44105). Returns a line for each value the new type has no place for.
fn follow_joint_type(doc: &mut Document, id: u64, was: JointKind, k: JointKind) -> Vec<String> {
    if k == was {
        return Vec::new();
    }
    let joint = doc.joint(id).map_or_else(|| id.to_string(), |j| j.name.clone());
    let kind = filter::kind_name(k);
    let lost = doc.drawings_follow_joint_type(id, was, k);
    let mut lines: Vec<String> = lost
        .iter()
        .filter_map(|(drawing, lost)| {
            let d = doc.drawing(*drawing)?;
            let view = d.views.iter().find(|v| v.id == lost.view)?;
            let name = view.saved_name().map_or_else(|| super::drawing::view_label(d, view), str::to_string);
            let (place, left) = match (lost.overlay, lost.emptied) {
                (None, false) => ("position", ""),
                (None, true) => ("position", "; the view now draws the design's position"),
                (Some(_), false) => ("overlay", ""),
                (Some(_), true) => ("overlay", "; the overlay is gone"),
            };
            Some(format!(
                "drawing {}, view {name}: the {} of {joint} in its {place} is dropped, as the joint is now {kind}{left}",
                d.name, lost.value
            ))
        })
        .collect();
    let mut detached = Vec::new();
    doc.assembly.traces.retain_mut(|trace| {
        // Where the trace starts from, also when another joint drives it.
        for (_, start) in trace.seeds.iter_mut().filter(|(joint, _)| *joint == id) {
            *start = was.values_in(k, start).unwrap_or_else(|| vec![0.0; k.dofs().len()]);
        }
        let solidcraft_doc::motion::TraceMotion::Joint { joint, index, .. } = &mut trace.motion else { return true };
        if *joint != id {
            return true;
        }
        let Some(at) = was.value_in(k, *index) else {
            detached.push((trace.sketch, was.dofs().get(*index).copied().unwrap_or("value")));
            return false;
        };
        *index = at;
        true
    });
    for (sketch, value) in detached {
        let name = doc.feature(sketch).map_or_else(|| sketch.to_string(), |f| f.name.clone());
        lines.push(format!(
            "motion trace {name}: the {value} of {joint} is dropped, as the joint is now {kind}; its curve stays and no longer updates"
        ));
    }
    lines
}

/// Refuses changing joint `id` to type `k` while a motion link ties a value the new type does not
/// have, or has in other units (an angle that would become a distance). The link would go on
/// with its ratio read in the new units: a gear driving a slider, a link of 0.5 mm per degree
/// turning its follower 28.6 degrees per degree. The message names the link to delete first.
fn kind_change_keeps_links(s: &Session, id: u64, k: JointKind, cmd: &str) -> Result<()> {
    let joint = |jid: u64| s.doc.assembly.joints.iter().find(|j| j.id == jid);
    let Some(was) = joint(id) else { return Ok(()) };
    if was.kind == k {
        return Ok(());
    }
    let keeps = |i: usize| i < k.dofs().len() && was.kind.is_angle(i) == k.is_angle(i);
    for (n, l) in s.doc.assembly.links.iter().enumerate() {
        let lost = [(l.a, l.ia), (l.b, l.ib)].into_iter().find(|(jid, i)| *jid == id && !keeps(*i));
        let Some((_, i)) = lost else { continue };
        let value = was.kind.dofs().get(i).copied().unwrap_or("value");
        let other = if l.a == id { l.b } else { l.a };
        let with =
            if other == id { "its other value".to_string() } else { joint(other).map_or_else(|| "another joint".to_string(), |o| o.name.clone()) };
        return Err(bad(
            cmd,
            format!(
                "{} cannot become {}: motion link {n}{} ties its {value} to {with}, {}. Delete the link first (joint.delete with link: {n})",
                was.name,
                filter::kind_name(k),
                coupling_words(l),
                match (i < k.dofs().len(), k.is_angle(i)) {
                    (false, _) => format!("and a {} joint has no {value}", filter::kind_name(k)),
                    (true, true) => "which would become an angle".to_string(),
                    (true, false) => "which would become a distance".to_string(),
                },
            ),
        ));
    }
    Ok(())
}

/// A change of type that removes a named value, or changes its unit, is refused while something
/// reads the name (the error lists the readers); an unread name is dropped by the change.
fn kind_change_keeps_value_params(s: &Session, id: u64, k: JointKind, cmd: &str) -> Result<()> {
    let Some(was) = s.doc.assembly.joints.iter().find(|j| j.id == id) else { return Ok(()) };
    if was.kind == k || !was.value_params.iter().any(Option::is_some) {
        return Ok(());
    }
    for (i, name) in was.value_params.iter().enumerate() {
        let Some(name) = name else { continue };
        if i < k.dofs().len() && was.kind.is_angle(i) == k.is_angle(i) {
            continue;
        }
        let users = s.doc.param_users(name);
        if !users.is_empty() {
            let list: Vec<String> = users.iter().map(solidcraft_doc::ParamUser::describe).collect();
            return Err(bad(
                cmd,
                format!(
                    "{} cannot become {}: its value `{name}` is used by {}. Change what reads it first",
                    was.name,
                    filter::kind_name(k),
                    list.join(", ")
                ),
            ));
        }
    }
    Ok(())
}

/// joint.edit's change, also run by `assembly.constraint.edit`. `plain`: a change of kind makes a
/// constraint a plain joint (joint.edit); the constraint command keeps the rule it has just set.
pub(super) fn edit_joint(s: &mut Session, p: &Value, plain: bool) -> Result<Value> {
    let cmd = "joint.edit";
    let id = joint_id(s, p.get("joint"), cmd)?;
    if let Some(why) = super::component_link::linked_joint_refusal(s, id, super::component_link::LinkedJointAsk::Change) {
        return Err(bad(cmd, why));
    }
    let keep_in_place = match p.get("keep_in_place") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`keep_in_place` must be true or false")),
    };
    if keep_in_place && let Some(k) = ["offset", "offset_x", "offset_y", "angle", "flip", "translate_world"].into_iter().find(|k| p.get(*k).is_some())
    {
        return Err(bad(cmd, format!("give either keep_in_place or {k}, not both")));
    }
    let kind = match str_(p, "type") {
        Some(t) => Some(JointKind::parse(t).ok_or_else(|| bad(cmd, "unknown joint type"))?),
        None => None,
    };
    if let Some(k) = kind {
        kind_change_keeps_links(s, id, k, cmd)?;
        kind_change_keeps_value_params(s, id, k, cmd)?;
    }
    let reverse = match kind.or_else(|| s.doc.joint(id).map(|j| j.kind)) {
        Some(k) => reverse_param(p, k, cmd)?,
        None => None,
    };
    let offset = match p.get("offset") {
        Some(v) => Some(value(s, v, false, cmd)?),
        None => None,
    };
    let offset_x = p.get("offset_x").map(|v| lateral_value(s, v, cmd)).transpose()?;
    let offset_y = p.get("offset_y").map(|v| lateral_value(s, v, cmd)).transpose()?;
    let angle = match p.get("angle") {
        Some(v) => Some(value(s, v, true, cmd)?),
        None => None,
    };
    let mut name = edited_name(s, id, p, if plain { cmd } else { "assembly.constraint.edit" })?;
    // No name given: an automatic one follows the type. A constraint's names its rule, not a type.
    let mut followed = None;
    if plain
        && let Some(k) = kind
        && str_(p, "name").is_none_or(|n| n.trim().is_empty())
    {
        followed = s.doc.joint(id).and_then(|j| joint_name_for_kind(&s.doc, j, k));
        name.clone_from(&followed);
    }
    // `translate_world` (#24112): a shift of b relative to a, given in the world and worked out in
    // a's frame here, before anything changes.
    let world_shift = match p.get("translate_world") {
        None => None,
        Some(v) => {
            let world = vec3(v).ok_or_else(|| bad(cmd, "translate_world must be [dx, dy, dz] in mm"))?;
            if let Some(k) =
                ["a", "b", "a_alignment", "b_alignment", "type", "offset", "offset_x", "offset_y"].into_iter().find(|k| p.get(*k).is_some())
            {
                return Err(bad(cmd, format!("give either translate_world or {k}, not both")));
            }
            let j = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
            Some(local_shift(s, j, world, cmd)?)
        }
    };
    // Keep geometry axes when a round wall is picked again, including a matched
    // tangent whose signed gap depends on its wall axis.
    let previous = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    let read = |key, old: &JointOrigin| {
        p.get(key)
            .map(|v| {
                let kept_kind = kind.unwrap_or(previous.kind);
                let keep_axis = (kept_kind == JointKind::Cylindrical && is_model_round_axis(&old.snap))
                    || (kept_kind == JointKind::LineOnPlane
                        && previous.constraint == Some(joints::Constraint::Tangent)
                        && is_model_round_wall_axis(&old.snap));
                let mode = if keep_axis { CircleOriginMode::Axis } else { CircleOriginMode::End };
                origin_param_with_options(s, Some(v), cmd, mode)
            })
            .transpose()
    };
    let a = read("a", &previous.a)?;
    let b = read("b", &previous.b)?;
    let mut warnings = border_picks(s, p, a.as_ref(), b.as_ref());
    let (a, b) = (a.map(|a| s.doc.through_subassembly(&a)), b.map(|b| s.doc.through_subassembly(&b)));
    let sides = a.is_some() || b.is_some();
    if sides {
        let j = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
        let orig_a = a.as_ref().unwrap_or(&j.a);
        let orig_b = b.as_ref().unwrap_or(&j.b);
        check_sides(s, orig_a, orig_b, cmd)?;
        for side in [orig_a, orig_b] {
            not_placed_by_mirror(s, side, cmd)?;
        }
        if j.constraint == Some(joints::Constraint::Center) && (!plain || kind.is_none_or(|kind| kind == j.kind)) {
            constraint::check_center_sides(orig_a, orig_b, cmd)?;
        }
    }
    let saved = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    let a = if p.get("a_alignment").is_some() {
        Some(alignment_param(s, a.clone().unwrap_or_else(|| saved.a.clone()), p.get("a_alignment"), cmd)?)
    } else {
        retain_alignment(s, a, &saved.a, p.get("a"), cmd)?
    };
    let b = if p.get("b_alignment").is_some() {
        Some(alignment_param(s, b.clone().unwrap_or_else(|| saved.b.clone()), p.get("b_alignment"), cmd)?)
    } else {
        retain_alignment(s, b, &saved.b, p.get("b"), cmd)?
    };
    if keep_in_place {
        if let Some((field, expr)) =
            [("offset", &saved.exprs.offset), ("offset_x", &saved.exprs.offset_x), ("offset_y", &saved.exprs.offset_y), ("angle", &saved.exprs.angle)]
                .into_iter()
                .find_map(|(k, v)| v.as_deref().map(|e| (k, e)))
        {
            return Err(bad(cmd, format!("{}'s {field} follows an expression (`{expr}`), so keep_in_place cannot change it", saved.name)));
        }
        let mut candidate = saved.clone();
        let was_kind = candidate.kind;
        if let Some(a) = a {
            candidate.a = a;
        }
        if let Some(b) = b {
            candidate.b = b;
        }
        if let Some(k) = kind {
            apply_joint_kind_change(&mut candidate, k, plain);
        }
        if let Some(r) = reverse {
            candidate.reverse = r;
        }
        if let Some(n) = name {
            candidate.name = n;
        }
        let q_cur = if kind.is_none_or(|k| k == was_kind) {
            joints::joint_values(&s.doc.active_assembly().assembly).remove(&id).unwrap_or_else(|| {
                let mut q = candidate.values.clone();
                q.resize(candidate.kind.dofs().len(), 0.0);
                joints::clamp(&candidate, &mut q);
                q
            })
        } else {
            let mut q = candidate.values.clone();
            q.resize(candidate.kind.dofs().len(), 0.0);
            joints::clamp(&candidate, &mut q);
            q
        };
        let forbids_lateral =
            candidate.constraint.is_some() || persistent_alignment(&candidate.a).is_some() || persistent_alignment(&candidate.b).is_some();
        let st = s.model.state();
        let kept = joints::keep_in_place_params(&s.doc, &st, &candidate, &q_cur, forbids_lateral).map_err(|e| bad(cmd, e))?;
        check_alignment_offsets(&candidate.a, &candidate.b, kept.offset_xy, cmd)?;
        if candidate.constraint.is_some() && kept.offset_xy != [0.0, 0.0] {
            let lat_err = kept.offset_xy[0].det_hypot(kept.offset_xy[1]);
            return Err(bad(
                cmd,
                format!("lateral offsets require a plain joint; assembly constraints keep their reference geometry (lateral offset {lat_err:.4} mm)"),
            ));
        }
        candidate.flip = kept.flip;
        candidate.offset_xy = kept.offset_xy;
        candidate.offset = kept.offset;
        candidate.angle = kept.angle;
        candidate.values = kept.values;

        let mut trial = (*s.doc).clone();
        if let Some(slot) = trial.assembly.joints.iter_mut().find(|j| j.id == id) {
            *slot = candidate.clone();
        }
        if let Some(x) = bool_(p, "suppressed") {
            suppress_joints(&mut trial, &[id], x);
        }
        if let Some(k) = kind {
            clear_incompatible_study_keys(&mut trial, id, was_kind, k);
            reset_incompatible_captures(&mut trial, id, was_kind, k);
        }
        reexpress_doc(&mut trial, &st);
        let trial_sol = joints::solve_holding_with_analysis(&trial, &st, &BTreeMap::new(), joints::Analysis::Placement);
        if let Some((_, _, why)) = trial_sol.errors.iter().find(|(jid, ..)| *jid == id) {
            return Err(bad(cmd, why.clone()));
        }
        if let Some((_, _, why)) = trial_sol.conflicts.iter().find(|(jid, ..)| *jid == id) {
            return Err(bad(cmd, format!("keep_in_place: {why}")));
        }
        trial.apply_joint_solution(&trial_sol);
        for occ in [candidate.a.occurrence, candidate.b.occurrence] {
            if occ == 0 {
                continue;
            }
            let before = joints::occurrence_world(&s.doc, occ);
            let after = joints::occurrence_world(&trial, occ);
            let (dt, da) = joints::transform_mismatch(&before, &after);
            if dt > 1e-4 || da > 1e-6 {
                return Err(bad(
                    cmd,
                    format!(
                        "{}: keep_in_place could not hold occurrence {occ} in place (moved by {dt:.4} mm and {:.3}°)",
                        candidate.name,
                        da.to_degrees()
                    ),
                ));
            }
        }

        let doc = s.doc_mut();
        if let Some(slot) = doc.assembly.joints.iter_mut().find(|j| j.id == id) {
            *slot = candidate;
        }
        if let Some(x) = bool_(p, "suppressed") {
            suppress_joints(s.doc_mut(), &[id], x);
        }
        if let Some(k) = kind {
            warnings.extend(clear_incompatible_study_keys(s.doc_mut(), id, was_kind, k));
            reset_session_captures(s, id, was_kind, k);
            warnings.extend(follow_joint_type(s.doc_mut(), id, was_kind, k));
        }
        s.pending_joint_bases.remove(&id);
        let sol = resolve(s);
        let mut reply = sol_json(&sol, p);
        if let Some(o) = reply.as_object_mut() {
            o.insert("joint".into(), json!(id));
            if let Some(name) = followed {
                o.insert("name".into(), json!(name));
            }
            if !warnings.is_empty() {
                o.insert("warnings".into(), json!(warnings));
            }
        }
        return Ok(reply);
    }

    check_alignment_offsets(
        a.as_ref().unwrap_or(&saved.a),
        b.as_ref().unwrap_or(&saved.b),
        [offset_x.unwrap_or(saved.offset_xy[0]), offset_y.unwrap_or(saved.offset_xy[1])],
        cmd,
    )?;

    if saved.constraint.is_some()
        && kind.is_none_or(|k| k == saved.kind)
        && (offset_x.is_some_and(|x| x != saved.offset_xy[0])
            || offset_y.is_some_and(|y| y != saved.offset_xy[1])
            || typed(p.get("offset_x")).is_some()
            || typed(p.get("offset_y")).is_some())
    {
        return Err(bad(cmd, "lateral offsets require a plain joint; assembly constraints keep their reference geometry"));
    }
    // Both sides moved to other faces with `flip` left out: the joint keeps the flip it was given
    // for its old faces, which may turn b over on the new ones. The reply says so; the flip is not
    // changed. A kept `false` is joint.create's default, so it reads as a new joint would.
    let flip_kept = bool_(p, "flip").is_none()
        && saved.flip
        && p.get("a").is_some_and(|v| !v.is_null())
        && p.get("b").is_some_and(|v| !v.is_null())
        && a.as_ref().is_some_and(|a| *a != saved.a)
        && b.as_ref().is_some_and(|b| *b != saved.b);
    let doc = s.doc_mut();
    let Some(j) = doc.assembly.joints.iter_mut().find(|j| j.id == id) else { return Err(bad(cmd, "joint")) };
    // As they were: Edit Joint sends the type, offset and flip with every edit, changed or not.
    let (was_kind, was_offset, was_offset_xy, was_flip, was_suppressed) = (j.kind, j.offset, j.offset_xy, j.flip, j.suppressed);
    let turns_other_way = reverse.is_some_and(|r| r != j.reverse);
    if let Some(a) = a {
        j.a = a;
    }
    if let Some(b) = b {
        j.b = b;
    }
    if let Some(k) = kind {
        apply_joint_kind_change(j, k, plain);
    }
    if let Some(x) = offset_x {
        j.offset_xy[0] = x;
        j.exprs.offset_x = typed(p.get("offset_x"));
    }
    if let Some(y) = offset_y {
        j.offset_xy[1] = y;
        j.exprs.offset_y = typed(p.get("offset_y"));
    }
    if let Some(o) = offset {
        j.offset = o;
        j.exprs.offset = typed(p.get("offset"));
        // A tangent constraint's offset is its gap: the radius is added when it is solved.
        if j.constraint == Some(joints::Constraint::Tangent) {
            j.exprs.offset.get_or_insert_with(|| format!("{o} mm"));
        }
    }
    if let Some(local) = world_shift {
        add_shift(j, local);
    }
    if let Some(a) = angle {
        j.angle = a;
        j.exprs.angle = typed(p.get("angle"));
    }
    if let Some(f) = bool_(p, "flip") {
        j.flip = f;
    }
    if let Some(r) = reverse {
        j.reverse = r;
    }
    if let Some(n) = name {
        j.name = n;
    }
    if let Some(x) = bool_(p, "suppressed") {
        suppress_joints(s.doc_mut(), &[id], x);
    }
    if let Some(k) = kind {
        warnings.extend(clear_incompatible_study_keys(s.doc_mut(), id, was_kind, k));
        reset_session_captures(s, id, was_kind, k);
        warnings.extend(follow_joint_type(s.doc_mut(), id, was_kind, k));
    }
    // A side moved without an angle turns B as joint.create would: the least turn from where it
    // is now, keeping the turn the joint was given within a half turn (#22215). A relation's
    // angle is its tilt, which stays; an angle expression keeps driving it.
    if sides
        && p.get("angle").is_none()
        && let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id).filter(|j| !j.kind.is_relation() && j.exprs.angle.is_none()).cloned()
    {
        let explicit_alignment = |o: &JointOrigin| persistent_alignment(o).is_some();
        let turn =
            if explicit_alignment(&j.a) || explicit_alignment(&j.b) { j.angle } else { joints::least_turn_angle(&s.doc, &s.model.state(), &j) };
        if let Some(j) = s.doc_mut().assembly.joints.iter_mut().find(|j| j.id == id) {
            j.angle = turn;
        }
    }
    // An Angle relation whose tilt alone changes turns on from the values it has, so its part
    // keeps to its side and a tilt past 180 degrees carries on round. Starting again from where
    // the parts are would take the nearer of the two sides each time: the way back past 180, and
    // either side from straight up (#12426). Not a suppressed one: its part may have moved while
    // it was off, so it starts again from where its parts are, as before.
    let tilt_only = angle.is_some()
        && was_kind == JointKind::Angle
        && !was_suppressed
        && !sides
        && kind.is_none_or(|k| k == was_kind)
        && offset.is_none_or(|o| (o - was_offset).abs() <= 1e-9)
        && offset_x.is_none_or(|x| (x - was_offset_xy[0]).abs() <= 1e-9)
        && offset_y.is_none_or(|y| (y - was_offset_xy[1]).abs() <= 1e-9)
        && bool_(p, "flip").is_none_or(|f| f == was_flip);
    // Otherwise a relation or a constraint whose type, offset, tilt or flip changes, or whose
    // sides move, starts again from where its parts are.
    // Alignment changes the joint's local basis, not the authored motion coordinates, and
    // `reverse` turns the part the other way for the same value (#33564).
    // The UI also sends unchanged type/offset/flip fields with an alignment edit.
    let values_stay = (p.get("a_alignment").is_some() || p.get("b_alignment").is_some() || turns_other_way)
        && !sides
        && kind.is_none_or(|k| k == was_kind)
        && offset.is_none_or(|o| (o - was_offset).abs() <= 1e-9)
        && offset_x.is_none_or(|x| (x - was_offset_xy[0]).abs() <= 1e-9)
        && offset_y.is_none_or(|y| (y - was_offset_xy[1]).abs() <= 1e-9)
        && angle.is_none()
        && bool_(p, "flip").is_none_or(|f| f == was_flip);
    let reseat = !values_stay
        && !tilt_only
        && (kind.is_some() || offset.is_some() || offset_x.is_some() || offset_y.is_some() || angle.is_some() || p.get("flip").is_some() || sides);
    if reseat || turns_other_way || kind.is_some() {
        s.pending_joint_bases.remove(&id);
    }
    if reseat {
        let edited = s.doc.assembly.joints.iter().find(|j| j.id == id).filter(|j| j.starts_where_it_is()).cloned();
        if let Some(q) = edited.and_then(|j| joints::relation_values(&s.doc, &s.model.state(), &j))
            && let Some(j) = s.doc_mut().assembly.joints.iter_mut().find(|j| j.id == id)
        {
            j.values = q;
        }
    }
    let mut sol = resolve(s);
    // An edit that places the joint again (Edit Joint's OK, Unsuppress) meets a loop it closes as
    // joint.create does: a joint saved as a conflict before create turned its part (#9687), or
    // unsuppressed after its part was turned away, is met then. A rename alone moves nothing.
    let placed = reseat || tilt_only || turns_other_way || bool_(p, "suppressed") == Some(false);
    if placed && sol.conflicts.iter().any(|(c, ..)| *c == id) && close_by_half_turn(s, id, &sol) {
        sol = resolve(s);
    }
    // The reply names the joint, as joint.create's does, so the app can say why an edited joint
    // doesn't hold (#12867).
    let mut reply = sol_json(&sol, p);
    if let Some(o) = reply.as_object_mut() {
        o.insert("joint".into(), json!(id));
        if let Some(name) = followed {
            o.insert("name".into(), json!(name));
        }
        if flip_kept {
            let name = s.doc.assembly.joints.iter().find(|j| j.id == id).map_or_else(|| id.to_string(), |j| j.name.clone());
            warnings.push(format!(
                "{name}: flip: true is kept from the joint as it was, set for its old faces; with the new faces a and b, b may now face the \
                 other way: pass flip: false to turn it back, or flip: true to keep it"
            ));
        }
        if !warnings.is_empty() {
            o.insert("warnings".into(), json!(warnings));
        }
    }
    Ok(reply)
}

/// Shared mutation for individual joints and timeline folders; the caller resolves once.
pub(super) fn suppress_joints(doc: &mut solidcraft_doc::Document, ids: &[u64], suppressed: bool) {
    let ids: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    for joint in &mut doc.assembly.joints {
        if ids.contains(&joint.id) {
            joint.suppressed = suppressed;
        }
    }
}

pub(super) fn delete_joints(doc: &mut solidcraft_doc::Document, ids: &[u64]) {
    let ids_set: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    // The markers the joints held from lose them (#26617). The moves they recorded stay, and so
    // does each part's timeline start (`base_transform`): the part stays where it is, and the
    // features before the marker still build with it where it stood. A marker left with nothing
    // to record goes.
    let markers: std::collections::BTreeSet<u64> =
        doc.assembly.joints.iter().filter(|j| ids_set.contains(&j.id)).filter_map(|j| j.starts_at).collect();
    let mut emptied = Vec::new();
    for f in doc.features.iter_mut() {
        if let solidcraft_doc::FeatureKind::CapturePosition { moves, joints } = &mut f.kind {
            joints.retain(|cj| !ids_set.contains(&cj.joint));
            if markers.contains(&f.id) && moves.is_empty() && joints.is_empty() {
                emptied.push(f.id);
            }
        }
    }
    for id in emptied {
        let _ = doc.delete_feature(id);
    }
    doc.assembly.joints.retain(|joint| !ids_set.contains(&joint.id));
    doc.assembly.links.retain(|link| !ids_set.contains(&link.a) && !ids_set.contains(&link.b));
    // A motion study keeps no key on a joint the design no longer has: listed, it would show the
    // joint's number for its name and read its angles as millimetres.
    for study in &mut doc.assembly.studies {
        study.keys.retain(|key| !ids_set.contains(&key.joint));
    }
    for group in &mut doc.timeline_groups {
        group.joints.retain(|id| !ids_set.contains(id));
    }
    doc.remove_configuration_joints(ids);
}

/// Delete named origins together. A joint keeps the snap it took from an origin when it was made.
pub(super) fn delete_origins(s: &mut Session, names: &BTreeSet<&str>, cmd: &str) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    let mut missing = names.clone();
    for origin in &s.doc.assembly.origins {
        missing.remove(origin.name.as_str());
    }
    if let Some(name) = missing.first() {
        return Err(bad(cmd, format!("no joint origin `{name}`")));
    }
    s.doc_mut().assembly.origins.retain(|o| !names.contains(o.name.as_str()));
    s.visibility.hidden_joint_origins.retain(|hidden| !names.contains(hidden.as_str()));
    s.selection.retain(|item| !matches!(item, crate::Sel::JointOrigin { name } if names.contains(name.as_str())));
    Ok(())
}

/// `joint.delete`: deletes a joint with the motion links on it, or with `origin` a named joint
/// origin, or with `link` one motion link.
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.delete";
    if let Some(name) = str_(p, "origin") {
        let used = s.doc.assembly.joints.len();
        delete_origins(s, &BTreeSet::from([name]), cmd)?;
        return reply(
            cmd,
            DeleteJointResult { deleted: JointDeleted::Origin { deleted_origin: name.to_string(), joints: used }, param_warnings: Vec::new() },
        );
    }
    if num_any(p, "link").is_some() {
        let i = whole_index(p, "link", cmd)?;
        let Some((a, b)) = s.doc.assembly.links.get(i).map(|link| (link.a, link.b)) else { return Err(bad(cmd, "no such motion link")) };
        if let Some(why) = super::component_link::linked_coupling_refusal(s, a, b) {
            return Err(bad(cmd, why));
        }
        s.doc_mut().assembly.links.remove(i);
        return reply(cmd, DeleteJointResult { deleted: JointDeleted::Link { deleted_link: i }, param_warnings: Vec::new() });
    }
    let id = joint_id(s, p.get("joint"), cmd)?;
    if let Some(why) = super::component_link::linked_joint_refusal(s, id, super::component_link::LinkedJointAsk::Delete) {
        return Err(bad(cmd, why));
    }
    if let Some((name, users)) = s.doc.joint_value_users(id, 0).into_iter().next() {
        let list: Vec<String> = users.iter().map(solidcraft_doc::ParamUser::describe).collect();
        let joint = s.doc.assembly.joints.iter().find(|j| j.id == id).map_or_else(|| id.to_string(), |j| j.name.clone());
        return Err(bad(
            cmd,
            format!("joint `{joint}` cannot be deleted: its value `{name}` is used by {}. Change what reads it first", list.join(", ")),
        ));
    }
    delete_joints(s.doc_mut(), &[id]);
    s.visibility.hidden_joints.retain(|hidden| *hidden != id);
    let sol = resolve(s);
    reply(cmd, DeleteJointResult { deleted: JointDeleted::Joint { solved: solve_report(&sol, p), deleted: id }, param_warnings: Vec::new() })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "joint.list";
    let rows = filter::RowFilter::read(s, p, cmd)?;
    let want_summary = bool_(p, "summary").unwrap_or(false);
    let groups = if rows.needs_groups() || want_summary { filter::contents_groups(&s.doc) } else { Default::default() };
    let mut omitted = Omitted::default();
    let st = s.model.state();
    // A quiet list leaves the degrees of freedom out: they are not worked out for it either.
    let quiet = bool_(p, "quiet").unwrap_or(false);
    let sol = solution(s, &BTreeMap::new(), if quiet { joints::Analysis::Conflicts } else { joints::Analysis::DegreesOfFreedom });
    let vals = active_joint_values(&s.doc);
    let placed = placed_assembly(&s.doc);
    let solved_ids = solved_joints(&placed);
    // Each row's frames from lookups made once: a search of the design for each took seconds.
    let origins = joints::OriginResolver::new(&s.doc, &st);
    let js: Vec<ListedJoint> = s
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| {
            let ends = filter::ends(j);
            let row = filter::Row { kind: j.kind, suppressed: !solved_ids.contains(&j.id), ends: &ends, holds_contents: groups.contains_key(&j.id) };
            let keep = rows.keeps(&row);
            if !keep {
                filter::omit(&mut omitted, j.kind);
            }
            keep
        })
        .map(|j| {
            let world = |o: &JointOrigin, is_a: bool| {
                origins
                    .world(o)
                    .ok()
                    .map(|m| if is_a { j.lateral_frame_a(m) } else { m })
                    .map(|m| JointFrame { origin: [m[3][0], m[3][1], m[3][2]], z: [m[2][0], m[2][1], m[2][2]] })
            };
            // `offset` is measured along a's frame z, which the lateral offsets leave as it is:
            // read off the frame this row resolved, not resolved again (#24112).
            let frame_a = world(&j.a, true);
            ListedJoint {
                id: j.id,
                name: j.name.clone(),
                kind: j.kind,
                a: j.a.occurrence,
                b: j.b.occurrence,
                a_inside: j.a.inside.clone(),
                b_inside: j.b.inside.clone(),
                values: named_value_list(j, vals.get(&j.id).map(Vec::as_slice).unwrap_or(&j.values)),
                params: if j.value_params.iter().any(Option::is_some) {
                    (0..j.kind.dofs().len()).map(|i| j.value_param(i).map(str::to_string)).collect()
                } else {
                    Vec::new()
                },
                flip: j.flip,
                reverse: j.turns_back(),
                offset: j.offset,
                offset_xy: j.offset_xy,
                angle: expr::round_reported(j.angle.to_degrees()),
                offset_axis_world: frame_a.as_ref().map(|f| f.z),
                suppressed: j.suppressed,
                inactive: !j.suppressed && !solved_ids.contains(&j.id),
                visible: s.joint_visible(j.id),
                frame_a,
                frame_b: world(&j.b, false),
                expressions: (!j.exprs.is_empty()).then(|| j.exprs.clone()),
                constraint: j.constraint,
            }
        })
        .collect();
    let mut solved = solve_report(&sol, p);
    filter::narrow_dof(&mut solved.dof, rows.occurrence_set(), bool_(p, "dof_free_only").unwrap_or(false), &mut omitted);
    let mut floating = floating_chains(s, &placed, &sol);
    if rows.any() {
        // Only the chains holding a joint the filters keep, by id: two joints can share a name.
        let kept: BTreeSet<u64> = js.iter().map(|j| j.id).collect();
        let before = floating.len();
        floating.retain(|(ids, _)| ids.iter().any(|id| kept.contains(id)));
        omitted.floating = before - floating.len();
    }
    let floating = floating.into_iter().map(|(_, c)| c).collect();
    let out = ListJointsResult {
        solved,
        joints: js,
        links: s.doc.assembly.links.iter().map(|l| link_info(s, &st, l)).collect(),
        origins: s.doc.assembly.origins.iter().map(|o| ListedOrigin { name: o.name.clone(), occurrence: o.origin.occurrence }).collect(),
        floating,
        omitted: omitted.some(),
        summary: want_summary.then(|| filter::summary(&s.doc, &groups)),
        rigid_groups: s
            .doc
            .assembly
            .rigid_groups
            .iter()
            .map(|g| ListedRigidGroup { id: g.id, name: g.name.clone(), component: g.component, members: s.doc.rigid_group_members(g).len() })
            .collect(),
        param_warnings: Vec::new(),
    };
    reply(cmd, out)
}

/// A motion link as `joint.list` and `joint.inspect` give it: ratio per degree, offset in b's
/// units, a coupling's definition (and why it can't be worked out), a cam's lift in place of a ratio.
fn link_info(s: &Session, st: &solidcraft_doc::ModelState, l: &MotionLink) -> LinkInfo {
    let angle = is_angle(s, l.b, l.ib);
    // Rounded for reading, as the joints' values are: a 30 degree offset reads 30.
    let offset = expr::round_reported(if angle { l.offset.to_degrees() } else { l.offset });
    let ratio = expr::round_reported(l.ratio / ratio_scale(s, l.a, l.ia, l.b, l.ib));
    // A cam's follower follows its table, not a ratio: its travel instead.
    let cam = l.is_cam();
    LinkInfo {
        a: l.a,
        ia: l.ia,
        b: l.b,
        ib: l.ib,
        ratio: (!cam).then_some(ratio),
        offset,
        unit: if angle { ValueUnit::Deg } else { ValueUnit::Mm },
        coupling: l.coupling.clone(),
        offset_expr: l.offset_expr.clone(),
        error: match &l.coupling {
            Some(_) => joints::coupling_values(&s.doc, st, l).and_then(|r| r.err()).map(|e| e.to_string()),
            None => link_offset(&s.doc, &joints::Params::new(&s.doc), l).and_then(|r| r.err()),
        },
        lift: cam.then(|| lift_info(l, angle)),
        carried_cam: l.carried_cam,
    }
}

fn solve_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let sol = resolve(s);
    let mut solved = solve_report(&sol, p);
    let mut omitted = Omitted::default();
    filter::narrow_dof(&mut solved.dof, None, bool_(p, "dof_free_only").unwrap_or(false), &mut omitted);
    reply("joint.solve", SolveResult { solved, omitted: omitted.some(), param_warnings: Vec::new() })
}

/// Index pairs `(i, j)`, `i < j`, whose boxes overlap or touch (sort and sweep along X), at most
/// `limit` of them, plus how many more there were.
pub(crate) fn overlapping_pairs(boxes: &[Aabb3], limit: usize) -> (Vec<(usize, usize)>, usize) {
    overlapping_pairs_where(boxes, limit, |_, _| true)
}

/// As [`overlapping_pairs`], but only the pairs `keep(i, j)` (`i < j`) accepts count: the others
/// are neither listed nor counted against `limit` or in the number left out.
pub(crate) fn overlapping_pairs_where(boxes: &[Aabb3], limit: usize, keep: impl Fn(usize, usize) -> bool) -> (Vec<(usize, usize)>, usize) {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    // Ties in a stable X sort are in input order. The tree can visit matches
    // in any order, but the limit must keep the same prefix.
    let by_x = |&i: &usize, &j: &usize| match (boxes.get(i), boxes.get(j)) {
        (Some(a), Some(b)) => a.min.x.total_cmp(&b.min.x).then(i.cmp(&j)),
        _ => std::cmp::Ordering::Equal,
    };
    order.sort_unstable_by(by_x);
    const ROW_CAPACITY: usize = 512;
    // Reuse one traversal stack (median splits of u32 indices) and one row.
    // If the optional storage is unavailable the original sweep still works.
    let mut stack = Vec::new();
    let mut hits = Vec::new();
    let tree = if long_sparse_sweep(boxes, &order) && stack.try_reserve_exact(64).is_ok() && hits.try_reserve_exact(ROW_CAPACITY).is_ok() {
        solidcraft_geom::Bvh::try_new(boxes).ok()
    } else {
        None
    };
    let (mut pairs, mut skipped) = (Vec::new(), 0);
    for (k, &i) in order.iter().enumerate() {
        let Some(a) = boxes.get(i) else { continue };
        let mut candidates = order.get(k + 1..).unwrap_or_default();
        if let Some(tree) = &tree {
            hits.clear();
            tree.visit_with(
                &mut stack,
                (),
                |node, ()| a.meets(node).then_some(()),
                |j, ()| {
                    let j = j as usize;
                    if hits.len() < ROW_CAPACITY && by_x(&i, &j).is_lt() {
                        hits.push(j);
                    }
                },
            );
            // Dense row: sweep it directly. The scratch limit never drops a pair.
            if hits.len() < ROW_CAPACITY {
                hits.sort_unstable_by(by_x);
                candidates = &hits;
            }
        }
        for &j in candidates {
            let Some(b) = boxes.get(j) else { continue };
            // Sorted by min.x: once one starts past `a`, all later ones do.
            if b.min.x > a.max.x {
                break;
            }
            if b.max.x < a.min.x || a.max.y < b.min.y || b.max.y < a.min.y || a.max.z < b.min.z || b.max.z < a.min.z {
                continue;
            }
            let pair = (i.min(j), i.max(j));
            if !keep(pair.0, pair.1) {
                continue;
            }
            if pairs.len() < limit {
                pairs.push(pair);
            } else {
                skipped += 1;
            }
        }
    }
    pairs.sort_unstable();
    (pairs, skipped)
}

/// A stack of plates can share X but be far apart on Y or Z. Sample runs
/// in sweep order. For most runs, does the first box reach the last on X
/// while meeting few of the boxes in between?
/// The tree omits empty and non-finite boxes and uses u32 indices, so keep
/// the original comparisons outside that domain.
fn long_sparse_sweep(boxes: &[Aabb3], order: &[usize]) -> bool {
    const RUN: usize = 2048;
    const MAX_HITS: usize = 64;
    if order.len() < 2 * RUN || u32::try_from(order.len()).is_err() {
        return false;
    }
    let samples = order.windows(RUN).step_by(RUN / 4);
    let half = samples.len() / 2;
    let wide = samples.filter(|run| {
        let Some(a) = run.first().and_then(|&i| boxes.get(i)) else { return false };
        let Some(b) = run.last().and_then(|&i| boxes.get(i)) else { return false };
        b.min.x <= a.max.x && run.iter().skip(1).filter_map(|&j| boxes.get(j)).filter(|b| a.meets(b)).nth(MAX_HITS).is_none()
    });
    wide.count() > half && boxes.iter().all(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite())
}

#[cfg(test)]
#[path = "joints_apply_tests.rs"]
mod apply_tests;
#[cfg(test)]
#[path = "joints_as_built_tests.rs"]
mod as_built_tests;
#[cfg(test)]
#[path = "joint_edge_tests.rs"]
mod edge_tests;
#[cfg(test)]
#[path = "joints_exprs_tests.rs"]
mod exprs_tests;
#[cfg(test)]
#[path = "joints_face_tests.rs"]
pub(crate) mod face_tests;
#[cfg(test)]
#[path = "joint_frames_tests.rs"]
mod frames_tests;
#[cfg(test)]
#[path = "joints_keep_tests.rs"]
mod keep_tests;
#[cfg(test)]
#[path = "joints_point_x_tests.rs"]
mod point_x_tests;
#[cfg(test)]
#[path = "joints_reach_tests.rs"]
mod reach_tests;
#[cfg(test)]
#[path = "joints_relations_tests.rs"]
mod relations_tests;
/// Capture Position: every moving joint keeps its current values (as the solver places them) as
/// its captured position. Returns how many joints were captured.
pub(in crate::cmd) fn capture_values(s: &mut Session) -> usize {
    let current = active_joint_values(&s.doc);
    if s.doc.assembly.joints.iter().all(|j| j.kind == JointKind::Rigid) {
        return 0;
    }
    let mut n = 0;
    for j in s.doc_mut().assembly.joints.iter_mut().filter(|j| j.kind != JointKind::Rigid) {
        let mut q = current.get(&j.id).cloned().unwrap_or_else(|| j.values.clone());
        q.resize(j.kind.dofs().len(), 0.0);
        j.captured = Some(q);
        n += 1;
    }
    n
}

/// Revert Position: every joint with a captured position (or pre-capture driven baseline in
/// `pending_joint_bases`) goes back to it, clamped to its limits. Returns how many joints went back.
pub(in crate::cmd) fn revert_values(s: &mut Session) -> usize {
    let mut pending = std::mem::take(&mut s.pending_joint_bases);
    let has_captured = s.doc.assembly.joints.iter().any(|j| j.captured.is_some() && j.kind != JointKind::Rigid);
    if !has_captured && pending.is_empty() {
        return 0;
    }
    let resolved_exprs: BTreeMap<u64, Vec<Option<String>>> = if s.doc.has_capture_position_timeline() {
        s.model.resolved_joints().iter().map(|(&id, cj)| (id, cj.exprs.clone())).collect()
    } else {
        BTreeMap::new()
    };
    let mut n = 0;
    for j in s.doc_mut().assembly.joints.iter_mut().filter(|j| j.kind != JointKind::Rigid) {
        let dofs = j.kind.dofs().len();
        if let Some(mut q) = j.captured.clone() {
            pending.remove(&j.id);
            q.resize(dofs, 0.0);
            joints::clamp(j, &mut q);
            j.values = q;
            let exprs = resolved_exprs.get(&j.id);
            for i in 0..dofs {
                j.exprs.set_value(i, exprs.and_then(|e| e.get(i)).and_then(|e| e.clone()));
            }
            n += 1;
        } else if let Some((mut q, base_exprs)) = pending.remove(&j.id) {
            q.resize(dofs, 0.0);
            joints::clamp(j, &mut q);
            j.values = q;
            for i in 0..dofs {
                j.exprs.set_value(i, base_exprs.get(i).and_then(|e| e.clone()));
            }
            n += 1;
        }
    }
    resolve_uncaptured(s, joints::Analysis::DegreesOfFreedom);
    n
}

#[cfg(test)]
#[path = "joints_tests.rs"]
pub(crate) mod tests;
#[cfg(test)]
#[path = "joints_turn_tests.rs"]
mod turn_tests;

/// Per-thread work counts for ordinary engine regression tests; no production instrumentation.
#[cfg(test)]
pub(super) mod solve_counts {
    use solidcraft_doc::joints::Analysis;
    use std::cell::Cell;

    thread_local! {
        static COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
        static COPIES: Cell<usize> = const { Cell::new(0) };
        static WORLDS: Cell<usize> = const { Cell::new(0) };
        static CAM_COUPLINGS: Cell<usize> = const { Cell::new(0) };
    }

    /// A cam link's table was evaluated in `recoupled`, `recoupled_for` or `cams_left_behind`.
    pub fn cam_coupling_evaluated() {
        CAM_COUPLINGS.with(|c| c.set(c.get() + 1));
    }

    /// The cam coupling evaluations since the last call.
    pub fn take_cam_couplings() -> usize {
        CAM_COUPLINGS.with(|c| c.replace(0))
    }

    /// A pass over the whole design worked out where every placement is.
    pub fn worlds_computed() {
        WORLDS.with(|c| c.set(c.get() + 1));
    }

    /// The passes since the last call.
    pub fn take_worlds() -> usize {
        WORLDS.with(|c| c.replace(0))
    }

    /// `apply_solution` copied the design to write a solution to it.
    pub fn copied() {
        COPIES.with(|c| c.set(c.get() + 1));
    }

    /// The copies since the last call.
    pub fn take_copies() -> usize {
        COPIES.with(|c| c.replace(0))
    }

    pub fn record(analysis: Analysis) {
        COUNTS.with(|c| {
            let (all, full) = c.get();
            c.set((all + 1, full + usize::from(analysis == Analysis::DegreesOfFreedom)));
        });
    }

    pub fn take() -> (usize, usize) {
        COUNTS.with(|c| c.replace((0, 0)))
    }

    thread_local! {
        static LAID: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    /// A drive laid its placement solve out once for its positions ([`joints::Prepared`]).
    ///
    /// [`joints::Prepared`]: solidcraft_doc::joints::Prepared
    pub fn laid_out() {
        LAID.with(|c| c.set((c.get().0 + 1, c.get().1)));
    }

    /// A position was solved on such a layout.
    pub fn solved_on_layout() {
        LAID.with(|c| c.set((c.get().0, c.get().1 + 1)));
    }

    /// The layouts made and the positions solved on them since the last call.
    pub fn take_laid() -> (usize, usize) {
        LAID.with(|c| c.replace((0, 0)))
    }

    thread_local! {
        static SHARED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    /// A reach laid its joint graph out `laid` times and served the one kept `served` times
    /// ([`joints::SharedLayout::counts`]).
    ///
    /// [`joints::SharedLayout::counts`]: solidcraft_doc::joints::SharedLayout::counts
    pub fn shared_layout((laid, served): (usize, usize)) {
        SHARED.with(|c| c.set((c.get().0 + laid, c.get().1 + served)));
    }

    /// What the reaches since the last call laid out and served.
    pub fn take_shared() -> (usize, usize) {
        SHARED.with(|c| c.replace((0, 0)))
    }
}
