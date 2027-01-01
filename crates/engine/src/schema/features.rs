//! Contracts and result types for the commands in `cmd/features.rs`.
//!
//! Field doc comments are the schemas' descriptions. Keys the handlers read only in some
//! situations (`sketch` without `face`, the thin-wall keys with `thin: true`) are optional
//! fields whose descriptions say so; the contracts don't check the combinations, and the
//! handlers ignore those keys otherwise.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::check::whole;
use super::component::{MirrorAsSchema, MirrorComponentsResult, MirrorSymmetrySchema, mirror_as, mirror_symmetry};
use super::config::{NameList, NameOrIdList};
use super::motion::require;
use super::types::{
    AngleExpr, AxisDirExpr, ChamferCornerParam, ChamferOverflowParam, CombineOperation, ConventionParam, Direction3, DirectionParam,
    DraftCornerParam, EdgeRefs, ExtentKeyword, ExtrudeOperation, FaceRef, FaceRefs, FacesParam, FeatureCommon, FilletCornerParam, FilletFitParam,
    FilletOverflowParam, FilletTurnParam, FilletTypeParam, FromObject, GeoRefParam, IdOrName, LengthExpr, NumberExpr, OffsetBase, OffsetEdgesParam,
    OperationParam, PathList, PatternAxis, PlaneAxis, PlaneCommon, PlaneOrFace, PlaneParam, Point3, PointExpr3, ProfilesParam, ScaleFactors,
    ScaleSize, SketchRef, StringList, ThinEndsParam, ThinSideParam, ThreadFromPoint, ToObject, ToObject2, ToolFacesParam, TouchingParam,
    feature_common, present,
};
use super::types::{RevolveAxis, RevolveConventionParam, RevolveDirection, RevolveToPoint};
use crate::params::MAX_STRING_LIST;

/// Add a box primitive. Its corner or centre and its sizes are in world coordinates, also while a
/// moved component is active: the box goes into that component. In a component turned by other
/// than quarter turns its sizes lie along the component's own axes; without `corner` or `center`
/// it sits at the component's origin, along its axes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BoxParams {
    /// Size along the world X axis.
    pub length: LengthExpr,
    /// Size along the world Y axis.
    pub width: LengthExpr,
    /// Size along the world Z axis.
    pub height: LengthExpr,
    /// The box's minimum corner. Default: the origin. When both `corner` and `center` are given,
    /// `corner` is used.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "PointExpr3")]
    pub corner: Option<PointExpr3>,
    /// The box's centre, instead of `corner`. The box stays centred there when its length, width
    /// or height changes later.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "PointExpr3")]
    pub center: Option<PointExpr3>,
    /// How the box combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the box doesn't meet). Ignored when
    /// `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    /// What a join makes of pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// The bodies a join, cut or intersect works on, in place of `targets`.
    #[serde(default)]
    pub participants: Option<StringList>,
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The new body's name.
    #[serde(default)]
    pub body_name: Option<String>,
    /// Names for the new bodies, in order.
    #[serde(default)]
    pub body_names: Option<StringList>,
}

/// Create complementary fingers on intersecting pairs of selected plates.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FingerJointParams {
    /// Two to 32 distinct body names in processing order. Default: the selected bodies.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// Upstream features whose live created bodies are joined, tracked across rebuilds as their
    /// body counts change. Combined with `bodies` when both are given.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList>,
    /// Place `body_features`' resolved bodies ahead of `bodies` so the first feature pick is the
    /// anchor plate. Default: false.
    #[serde(default)]
    pub features_first: Option<bool>,
    /// The number of alternating finger/slot pairs, producing 2 * count + 1 segments. Default: 3.
    #[serde(default)]
    #[schemars(range(min = 1, max = 64))]
    pub count: Option<u64>,
    /// The gap between complementary fingers, as a length expression. Default: 0 mm.
    #[serde(default)]
    pub clearance: Option<LengthExpr>,
    /// Start and end with fingers instead of slots. Default: false.
    #[serde(default)]
    pub inverted: Option<bool>,
    /// Additional length for each end segment, as a length expression. Default: 0 mm.
    #[serde(default)]
    pub edge_offset: Option<LengthExpr>,
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
}

/// Extrude sketch profiles (or a planar body face) into a solid.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExtrudeParams {
    /// How far: the length one way; with `direction: symmetric`, the total thickness (per side
    /// with `convention: legacy_per_side`); with `distance2`, the first side's length. Required
    /// unless `through_all`, `to` or `to_next` is given.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    /// The sketch to extrude, by id or name. Default: the active sketch, else the last one.
    /// Must be omitted when `face` is given.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's profiles to extrude. Default: every drawn profile, a loop inside
    /// another its hole, worked out again from the sketch on every rebuild.
    /// Must be omitted when `face` is given. With `thin`, the wall follows their outline (not
    /// with `curves`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Each index or point pick is exactly the region it names. Without it, a pick on a drawn
    /// profile that reference geometry (a face's projected outline) cuts into regions takes the
    /// whole drawn profile. The dialogs send `true`: they highlight the regions they pick.
    #[serde(default)]
    pub exact_regions: Option<bool>,
    /// A point on a planar body face to extrude instead of a sketch profile. When `face` is given,
    /// omit `sketch` and `profiles`.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Point3")]
    pub face: Option<Point3>,
    /// Several coplanar faces of one body to extrude together, by a point on each. Not with
    /// `face`, `sketch` or `profiles`.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "FacesParam")]
    pub faces: Option<FacesParam>,
    /// The body whose face to use, where faces of several bodies meet at `face` (or `faces`).
    #[serde(default)]
    pub face_body: Option<String>,
    /// With `face` or `faces`: start on the face's plane as a fixed plane, which won't follow later
    /// changes to the face (for a face whose history can't keep an attachment, such as a converted
    /// mesh's).
    #[serde(default)]
    pub fixed: Option<bool>,
    /// With `face`, among placed instances: the body whose placement `face` is read in (read by
    /// the engine's frame mapping, before the command runs). Default: `face_body`, else the
    /// body nearest the point.
    #[serde(default)]
    pub body: Option<String>,
    /// Extrude through everything in the way.
    #[serde(default)]
    pub through_all: Option<bool>,
    /// `"through_all"`, the same as `through_all: true`, or `"to_next"`, as `to_next: true`.
    #[serde(default)]
    pub extent: Option<ExtentKeyword>,
    /// To Next: each part of the profile runs on, one way as `direction` says, until it first
    /// meets a solid body's material, or, where it starts inside it, until it leaves it.
    #[serde(default)]
    pub to_next: Option<bool>,
    /// Profile offset: every side of the profile moved by this in the sketch plane before it is
    /// extruded, per side (positive: outward, so a cut of a 10 mm circle with 0.2 mm makes a
    /// 10.4 mm hole; negative: into the material). The sketch stays as drawn. Default: 0. Not for
    /// a thin wall.
    #[serde(default)]
    pub profile_offset: Option<LengthExpr>,
    /// Draft angle of the side walls (positive: outward, so the far end is larger along the
    /// extrusion direction; negative: inward, so the far end is smaller). With `direction:
    /// symmetric` it drafts both halves from the start plane; with `distance2`, the first side.
    #[serde(default)]
    pub taper: Option<AngleExpr>,
    /// With `distance2`: the second side's draft angle, from the start plane the same way
    /// (positive: that side's far end is larger). Default: `taper`.
    #[serde(default)]
    pub taper2: Option<AngleExpr>,
    /// How the taper closes a sharp corner of the profile; a rule the kernel cannot build there
    /// is refused.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DraftCornerParam")]
    pub corner: Option<DraftCornerParam>,
    /// Which way to extrude. Default: positive.
    #[serde(default)]
    pub direction: Option<DirectionParam>,
    /// Two Sides: a second distance on the side `direction` leaves free; the first side may be
    /// `through_all` or `to`. With `direction: negative` the first side goes against the normal
    /// and `distance2` along it. A negative distance only turns its own side over.
    #[serde(default)]
    pub distance2: Option<LengthExpr>,
    /// Two Sides: the second side runs through everything in the way instead of `distance2`.
    #[serde(default)]
    pub through_all2: Option<bool>,
    /// Two Sides: the second side extrudes up to this vertex, point or face parallel to the
    /// sketch (To Object for the second side), or up to a plane parallel to the sketch or a
    /// construction point, followed when it moves, instead of `distance2`. A curved or slanted
    /// face or plane is not supported yet and is refused.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ToObject2")]
    pub to2: Option<ToObject2>,
    /// How far past `to2` to go.
    #[serde(default)]
    pub to_offset2: Option<LengthExpr>,
    /// Start this far from the sketch plane, along its normal.
    #[serde(default)]
    pub start_offset: Option<LengthExpr>,
    /// When symmetric extrude is offset, offset both directions symmetrically away from the sketch
    /// plane, leaving a clearance gap between the two sides.
    #[serde(default)]
    pub symmetric_offset: Option<bool>,
    /// How a symmetric distance is read. Default: total_distance.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ConventionParam")]
    pub convention: Option<ConventionParam>,
    /// Extrude up to this face, vertex or point (To Object), or up to a plane or a construction
    /// point, followed when it moves.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ToObject")]
    pub to: Option<ToObject>,
    /// How far past `to` to go.
    #[serde(default)]
    pub to_offset: Option<LengthExpr>,
    /// Kept for older designs. A Join To Object joins the bodies `to` and `to2` lie on only when
    /// they are among the targets (true, the default). False is the value designs saved before
    /// that keep: those bodies join whatever the targets say. An edit that leaves it out keeps
    /// the extrude's own. Needs a Join with `to` or `to2`.
    // `skip_serializing_if` keeps schemars from writing `default: null`, which `bool` refuses.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub to_body_apart: Option<bool>,
    /// True with no `targets`: a Join or Cut takes every body it touches each time the model
    /// rebuilds, hidden or not, without the default a Join from a body's face stores or the
    /// shown bodies kept as its participants. A Cut or Intersect from a profile on the face of a
    /// body in a component inside the active one still changes only the bodies of that component.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    /// With `to` a face: carry the face's surface on past its edges (a plane without end; a
    /// cylinder, cone, sphere or torus along its surface), so a profile wider than the face, or
    /// over a bore in it, ends on it instead of being refused. Default: false.
    #[serde(default)]
    pub extend_to_face: Option<bool>,
    /// Start at this face or point (From Object), or at a plane or a construction point,
    /// followed when it moves. On a flat face or a plane at a slant the start follows its slope,
    /// and a distance moves it along the extrusion.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "FromObject")]
    pub from: Option<FromObject>,
    /// How the extrusion combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<ExtrudeOperation>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default for a join from a body's face:
    /// that body, and the body a Join To Object runs to.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// For new profile bodies, one_body unites all profiles under body_name; separate
    /// keeps one body per profile. For joins, controls pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name`. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// The bodies taking part; overrides the default scope.
    #[serde(default)]
    pub participants: Option<StringList>,
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The new body's name.
    #[serde(default)]
    pub body_name: Option<String>,
    /// Names for the new bodies, in order.
    #[serde(default)]
    pub body_names: Option<StringList>,
    /// A thin wall along sketch curves, or along the outline of `profiles`, instead of solid
    /// profiles.
    // `skip_serializing_if` keeps schemars from writing `default: null`, which `bool` refuses.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub thin: Option<bool>,
    /// With `thin`: the curves the wall follows. Default: every drawn curve of the sketch. Not
    /// with `profiles`.
    #[serde(default)]
    pub curves: Option<StringList>,
    /// With `thin`: the wall's thickness.
    #[serde(default)]
    pub thickness: Option<LengthExpr>,
    /// With `thin`: which side of the curves the wall lies on. Default: center.
    #[serde(default)]
    pub side: Option<ThinSideParam>,
    /// With `thin` and `side: two_sides`: the thickness outside.
    #[serde(default)]
    pub thickness2: Option<LengthExpr>,
    /// With `thin`. Default true: the wall's offsets of one spline or ellipse on one side are one
    /// face. False: a face per fitted piece, as thin extrudes saved before it keep.
    #[serde(default)]
    pub whole_curves: Option<bool>,
    /// With `thin`: the ends at which the space inside a closed wall is closed by a plate as
    /// thick as the wall. Default: none.
    #[serde(default)]
    pub close_ends: Option<ThinEndsParam>,
}

/// Revolve sketch profiles (or a planar body face) about an axis into a solid.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RevolveParams {
    /// The axis to turn about.
    pub axis: RevolveAxis,
    /// How far to turn: its size is more than 0 and at most 360 degrees. A positive angle turns
    /// the profile out of the sketch plane towards the side the sketch's normal points (with
    /// `face`, the face's outward normal), whichever way the axis points and whichever side of
    /// the axis the profile lies on; a negative angle turns it the other way. This is not the
    /// right-hand rule about the axis. With `angle2`, the angle on the first side, the two adding
    /// up to the turn; with `direction: symmetric`, the whole turn, split either side. Default:
    /// 360 deg. Not used when `to` is given, though it must still evaluate.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Two Sides: the angle on the other side, turned back from the profile. With `angle`, it
    /// adds up to the turn, whose size is more than 0 and at most 360 degrees; a negative turn
    /// goes the other way. Not used when `to` is given; used instead of `direction: symmetric`
    /// when both are given.
    #[serde(default)]
    pub angle2: Option<AngleExpr>,
    /// `symmetric` splits the angle evenly either side of the profile, whichever way the axis
    /// points. `positive` turns one way, the same as leaving it out. The command refuses every
    /// other value, `null` aside, whatever the parameter check.
    #[serde(default)]
    pub direction: Option<RevolveDirection>,
    /// When true, the same as `direction: symmetric`.
    #[serde(default)]
    pub symmetric: Option<bool>,
    /// Where the angle starts. Default: sketch_normal.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "RevolveConventionParam")]
    pub convention: Option<RevolveConventionParam>,
    /// Join pieces of the same circular profile. Default: true. Set false to keep the face and
    /// edge layout of Revolve features saved before arc joining.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub join_profile_arcs: Option<bool>,
    /// Turn the pieces of one spline or ellipse as one face. Default: `join_profile_arcs`. Set
    /// false to keep the face per span of Revolve features saved before it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub join_profile_curves: Option<bool>,
    /// Turn until this face, vertex or point (To Object), or a plane or a construction point,
    /// followed when it moves. A plane that does not hold the axis, or a planar face
    /// (`{face: [x, y, z]}`), ends the solid in its plane. Takes the place of `angle`, `angle2`
    /// and `direction`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "RevolveToPoint")]
    pub to: Option<RevolveToPoint>,
    /// The sketch to revolve, by id or name. Default: the active sketch, else the last one.
    /// Ignored when `face` is given.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's profiles to revolve. Default: every drawn profile, a loop inside
    /// another its hole, worked out again from the sketch on every rebuild. Ignored when `face`
    /// is given.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Each index or point pick is exactly the region it names. Without it, a pick on a drawn
    /// profile that reference geometry (a face's projected outline) cuts into regions takes the
    /// whole drawn profile. The dialogs send `true`: they highlight the regions they pick.
    #[serde(default)]
    pub exact_regions: Option<bool>,
    /// A point on a planar body face to revolve instead of a sketch profile.
    #[serde(default)]
    pub face: Option<Point3>,
    /// The body whose face to use, where faces of several bodies meet at `face`.
    #[serde(default)]
    pub face_body: Option<String>,
    /// With `face`: the face's plane as a fixed plane, as `solid.extrude`'s.
    #[serde(default)]
    pub fixed: Option<bool>,
    /// With `face`, among placed instances: the body whose placement `face` is read in (read by
    /// the engine's frame mapping, before the command runs). Default: `face_body`, else the
    /// body nearest the point.
    #[serde(default)]
    pub body: Option<String>,
    /// How the revolve combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default for a join from a body's face, or
    /// from a sketch on one: that body. Explicit `targets` or `participants` replace it.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All. A Cut
    /// or Intersect from a profile on the face of a body in a component inside the active one
    /// still changes only the bodies of that component.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    /// For new profile bodies, one_body unites all profiles under body_name; separate
    /// keeps one body per profile. For joins, controls pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name`. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Something a feature's result tells the user without stopping them, with an action to take.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FeatureNotice {
    /// The text to show.
    pub message: String,
    /// How the bodies split off touched the others: `along_edge`, `along_line`, `at_point` or
    /// `touching` (along a line or at a point their boundaries don't hold).
    pub contact: String,
    /// The command that changes the feature as the notice offers.
    pub action: NoticeAction,
}

/// A command a notice offers to run.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NoticeAction {
    /// The action's label.
    pub label: String,
    /// The command's id.
    pub command: String,
    /// Its parameters.
    pub params: Value,
}

/// Add a cylinder primitive. `base` and `axis` are in world coordinates, also while a moved
/// component is active: the cylinder goes into that component.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CylinderParams {
    /// The radius. Give it or `diameter`; when both are given, `radius` is used.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// The diameter, instead of `radius`.
    #[serde(default)]
    pub diameter: Option<LengthExpr>,
    /// The height, along `axis`.
    pub height: LengthExpr,
    /// The centre of the bottom face. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub base: Option<PointExpr3>,
    /// The direction from the bottom to the top: X, Y, Z or `[x, y, z]`, each a number or an
    /// expression with no unit (`["0", "-sin(t)", "-cos(t)"]`), which the cylinder follows as
    /// the parameters change. A parameter added as a plain number is a length: divide it by its
    /// unit (`"n / 1 mm"`). Default: Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDirExpr")]
    pub axis: Option<AxisDirExpr>,
    /// Up to two straight edges of the face it stands on, each `{edge: [x, y, z], distance: expr}`
    /// (as `solid.hole`'s): the base centre goes that far from each edge's line, in the face's
    /// plane, and follows the edges. Or one circle or arc edge square to the axis,
    /// `{circle: [x, y, z], offset?: [x, y]}`: the base centre goes on its centre, moved by the
    /// offset. With a numeric `base` only.
    #[serde(default)]
    #[schemars(with = "Option<Vec<serde_json::Value>>")]
    pub references: Option<serde_json::Value>,
    /// How the cylinder combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the cylinder doesn't meet).
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add a sphere primitive.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SphereParams {
    /// The radius. Give it or `diameter`; when both are given, `radius` is used.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// The diameter, instead of `radius`.
    #[serde(default)]
    pub diameter: Option<LengthExpr>,
    /// The centre. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub center: Option<PointExpr3>,
    /// How the sphere combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the sphere doesn't meet).
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add a wedge primitive (#23228): the box `length` × `width` × `height` from `corner`, its face at
/// y = `width` spanning x from `top_x_min` to `top_x_max` and z from `top_z_min` to `top_z_max`,
/// measured from the corner. A span past the box flares that face outward; a span of no length
/// collapses the face to an edge; both spans of no length is refused. Its corner is in world
/// coordinates, also while a moved component is active: the wedge goes into that component. Its
/// sizes and spans lie along the active component's own axes (the world's when it is not turned).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WedgeParams {
    /// Size along the component's X axis.
    pub length: LengthExpr,
    /// Size along the component's Y axis: the face over the spans is at this distance from the corner.
    pub width: LengthExpr,
    /// Size along the component's Z axis.
    pub height: LengthExpr,
    /// Where the face over the spans starts along X, from the corner. May lie outside 0..`length`.
    pub top_x_min: LengthExpr,
    /// Where the face over the spans ends along X, from the corner; not below `top_x_min`.
    pub top_x_max: LengthExpr,
    /// Where the face over the spans starts along Z, from the corner. May lie outside 0..`height`.
    pub top_z_min: LengthExpr,
    /// Where the face over the spans ends along Z, from the corner; not below `top_z_min`.
    pub top_z_max: LengthExpr,
    /// The box's minimum corner. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub corner: Option<PointExpr3>,
    /// How the wedge combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// What a join makes of pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the wedge doesn't meet).
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A compiled formula in millimetres and radians, fitted to a closed spline body.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LawSurfaceParams {
    /// The formula and its versioned parameters. Radii must stay positive and a ring must clear its axis.
    #[schemars(schema_with = "law_recipe_schema")]
    pub recipe: cad_geom::law::Recipe,
    /// Cubic spans per axis. Torus counts must be multiples of four. Sphere counts must match.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[u16; 2]")]
    pub spans: Option<[u16; 2]>,
    /// The centre. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub center: Option<PointExpr3>,
    /// How the fitted body combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the fitted body doesn't meet).
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

fn law_recipe_schema(_: &mut SchemaGenerator) -> Schema {
    let radius = json!({"type":"number","exclusiveMinimum":0,"maximum":1000000});
    let frequency = json!({"type":"integer","minimum":1,"maximum":32});
    let phase = json!({"type":"number","minimum":-1000000,"maximum":1000000,"description":"Phase in radians"});
    let length = json!({"type":"number","description":"Signed amplitude in millimetres"});
    json_schema!({
        "oneOf": [
            {"type":"object","additionalProperties":false,
             "required":["family","major","minor","amplitude","n","m","phase"],
             "properties":{"family":{"const":"torus.v1"},"major":radius,"minor":radius,"amplitude":length,
                           "n":frequency,"m":{"type":"integer","minimum":-32,"maximum":32},"phase":phase}},
            {"type":"object","additionalProperties":false,
             "required":["family","radius","amplitude","k","phase"],
             "properties":{"family":{"const":"sphere.v1"},"radius":radius,"amplitude":length,"k":frequency,"phase":phase}},
            {"type":"object","additionalProperties":false,
             "required":["family","radius","amplitude","k","phase","elevation","bands"],
             "properties":{"family":{"const":"latitude.v1"},"radius":radius,"amplitude":length,"k":frequency,"phase":phase,
                           "elevation":length,"bands":{"type":"integer","minimum":1,"maximum":16}}}
        ]
    })
}

/// Add a torus primitive, around the Z axis.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TorusParams {
    /// The major radius: from the centre to the middle of the ring.
    pub major: LengthExpr,
    /// The minor radius: of the ring's cross-section, above 0 and less than `major`.
    pub minor: LengthExpr,
    /// The centre. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub center: Option<PointExpr3>,
    /// How the torus combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the torus doesn't meet).
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add a cone or truncated cone: the base circle and, `height` along `axis`, the top circle
/// (either is a point when its radius is 1e-6 mm or less, not both). Its radii, height and base
/// are within 1e7 mm.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ConeParams {
    /// The base circle's radius, 0 or more; up to 1e-6 mm makes a cone pointed at its base (the
    /// top radius is then above 1e-6 mm). Give it or `diameter`; when both are given, `radius`
    /// is used.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// The base circle's diameter, instead of `radius`.
    #[serde(default)]
    pub diameter: Option<LengthExpr>,
    /// The top circle's radius, 0 or more; up to 1e-6 mm makes a full cone ending in a point.
    /// When both are given, `top_radius` is used. Default: 0.
    #[serde(default)]
    pub top_radius: Option<LengthExpr>,
    /// The top circle's diameter, instead of `top_radius`.
    #[serde(default)]
    pub top_diameter: Option<LengthExpr>,
    /// The top's distance from the base along `axis`, more than 1e-6 mm either way; a negative
    /// height goes the other way.
    pub height: LengthExpr,
    /// The centre of the base circle. Default: the origin.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub base: Option<PointExpr3>,
    /// The direction `height` is measured along: from the base towards the top when `height` is
    /// positive. X, Y, Z or `[x, y, z]`, each a number or an expression with no unit
    /// (`["0", "-sin(t)", "-cos(t)"]`), which the cone follows as the parameters change. A
    /// parameter added as a plain number is a length: divide it by its unit (`"n / 1 mm"`).
    /// Default: Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AxisDirExpr")]
    pub axis: Option<AxisDirExpr>,
    /// Placed as `solid.cylinder` is: up to two straight edges of the face it stands on, each
    /// `{edge: [x, y, z], distance: expr}`, or one `{circle: [x, y, z], offset?: [x, y]}` whose
    /// centre it takes. With a numeric `base` only.
    #[serde(default)]
    #[schemars(with = "Option<Vec<serde_json::Value>>")]
    pub references: Option<serde_json::Value>,
    /// How the cone combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on. Default: every body in the active
    /// component (an intersect removes those the cone doesn't meet).
    /// Ignored when `participants` lists bodies.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created or modified bodies are dynamically targeted by this
    /// join, cut, or intersect alongside `targets`.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Add a solid tube along a path of sketch curves, or along a chain of a body's edges.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PipeParams {
    /// The sketch holding the path, by id or name. Not needed when the path is a body's edges.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub path_sketch: Option<SketchRef>,
    /// The path's curve ids, in order along the path. Not needed when the path is a body's edges.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "StringList")]
    pub path: Option<StringList>,
    /// The name of the body whose edges are the path, instead of a sketch's curves.
    #[serde(default, deserialize_with = "path_body_opt", skip_serializing_if = "Option::is_none")]
    pub path_body: Option<String>,
    /// The points on that body's edges that are the path, 1 to 1000.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathEdgePoints")]
    pub path_edges: Option<PathEdgePoints>,
    /// The tube's outside diameter.
    pub diameter: LengthExpr,
    /// The wall thickness, for a hollow tube: above 0 and less than half `diameter`. Default:
    /// solid.
    #[serde(default)]
    pub wall: Option<LengthExpr>,
    /// How the pipe combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on; given, they win over `participants`.
    /// Default: `participants`, else every body in the active component (an intersect removes
    /// those the pipe doesn't meet), or for a cut or intersect where it has none, every body.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Sweep sketch profiles along a path of sketch curves into a solid.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SweepParams {
    /// The sketch holding the profiles, by id or name. Default: the active sketch, else the last
    /// one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's profiles to sweep. Default: every drawn profile, a loop inside
    /// another its hole, worked out again from the sketch on every rebuild.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Each index or point pick is exactly the region it names. Without it, a pick on a drawn
    /// profile that reference geometry (a face's projected outline) cuts into regions takes the
    /// whole drawn profile. The dialogs send `true`: they highlight the regions they pick.
    #[serde(default)]
    pub exact_regions: Option<bool>,
    /// A point on a planar body face to sweep instead of a sketch profile.
    #[serde(default)]
    pub face: Option<Point3>,
    /// The body whose face to use, where faces of several bodies meet at `face`.
    #[serde(default)]
    pub face_body: Option<String>,
    /// With `face`: the face's plane as a fixed plane, as `solid.extrude`'s.
    #[serde(default)]
    pub fixed: Option<bool>,
    /// With `face`, among placed instances: the body whose placement `face` is read in (read by
    /// the engine's frame mapping, before the command runs). Default: `face_body`, else the
    /// body nearest the point.
    #[serde(default)]
    pub body: Option<String>,
    /// The sketch holding the path, by id or name. Not needed when the path is a body's edges.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub path_sketch: Option<SketchRef>,
    /// The path's curve ids, in order along the path; an entry may be `{"sketch": <sketch>,
    /// "curve": <id>}` for a curve of another sketch (#16168). Not needed when the path is a
    /// body's edges.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathList")]
    pub path: Option<PathList>,
    /// The name of the body whose edges are the path, instead of a sketch's curves.
    #[serde(default, deserialize_with = "path_body_opt", skip_serializing_if = "Option::is_none")]
    pub path_body: Option<String>,
    /// The points on that body's edges that are the path, 1 to 1000.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathEdgePoints")]
    pub path_edges: Option<PathEdgePoints>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub shape: SweepShape,
    /// How the sweep combines with existing bodies. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on; given, they win over `participants`.
    /// Default: `participants`, else for a join from a sketch on a body's face that body, else
    /// every body in the active component (an intersect removes those the sweep doesn't meet),
    /// or for a cut or intersect where it has none, every body.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    /// For new profile bodies, one_body unites all profiles under body_name; separate
    /// keeps one body per profile. For joins, controls pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name`. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// Default true: each run of spans of one spline or ellipse, and of lines in one straight
    /// line, is one wall, as solid.extrude's walls are. False: a wall per segment, as sweeps
    /// saved before it keep.
    #[serde(default)]
    pub whole_curves: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Sweep sketch curves or profile boundaries along a path of sketch curves into a surface body:
/// walls only, no caps. A path with corners, or of 3D curves, gives ruled walls mitred at the
/// corners. `participants` changes nothing here.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SurfaceSweepParams {
    /// The sketch holding the curves or profiles, by id or name. Default: the active sketch, else
    /// the last one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Curve ids to sweep, at most 1000: open or closed chains of curves meeting end to end.
    #[serde(default)]
    pub curves: Option<StringList>,
    /// Which of the sketch's profiles to sweep the boundaries of. Default: all of them when no
    /// `curves` are given, else none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    /// Points on a body's edges to sweep instead of a sketch's curves, 1 to 1000: edges that all lie
    /// round one flat face. They come into a sketch on that face as linked curves, so the sweep
    /// follows them when the body changes.
    #[serde(default, deserialize_with = "profile_edges_opt", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathEdgePoints")]
    pub profile_edges: Option<PathEdgePoints>,
    /// The name of the body `profile_edges` are on. Needed only where edges of several bodies meet
    /// at the first point.
    #[serde(default, deserialize_with = "profile_body_opt", skip_serializing_if = "Option::is_none")]
    pub profile_body: Option<String>,
    /// Each index or point pick is exactly the region it names. Without it, a pick on a drawn
    /// profile that reference geometry (a face's projected outline) cuts into regions takes the
    /// whole drawn profile. The dialogs send `true`: they highlight the regions they pick.
    #[serde(default)]
    pub exact_regions: Option<bool>,
    /// The sketch holding the path, by id or name. Not needed when the path is a body's edges.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SketchRef")]
    pub path_sketch: Option<SketchRef>,
    /// The path's curve ids, in order along the path: 1 to 1000. Not needed when the path is a
    /// body's edges.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "StringList")]
    pub path: Option<StringList>,
    /// The name of the body whose edges are the path, instead of a sketch's curves.
    #[serde(default, deserialize_with = "path_body_opt", skip_serializing_if = "Option::is_none")]
    pub path_body: Option<String>,
    /// The points on that body's edges that are the path, 1 to 1000.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathEdgePoints")]
    pub path_edges: Option<PathEdgePoints>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub shape: SweepShape,
    /// A result whose shells close stays a surface body, which Stitch makes a solid. Default:
    /// true. False makes a solid of it, as features saved before it keep.
    #[serde(default)]
    pub stays_surface: Option<bool>,
    /// Default true: each run of spans of one spline or ellipse is one wall, as surface.extrude's
    /// are (not with a twist, an end scale, rails or an orientation by a direction or faces). False: a wall per
    /// span, as surface sweeps saved before it keep.
    #[serde(default)]
    pub whole_curves: Option<bool>,
    /// Default true: a construction curve is not swept as a profile. The path and the rails are
    /// followed either way. False sweeps a construction profile curve, as surface sweeps saved
    /// before it keep.
    #[serde(default)]
    pub omit_construction: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// How a sweep's profile turns and changes size along the path, as `features::sweep_options`
/// and `features::sweep_rails` read it (solid.sweep and surface.sweep), flattened. Guide rails
/// set the turn and the size themselves: with `rails`, the handler refuses `orientation`,
/// `twist` and `scale`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SweepShape {
    /// How the profile turns as it follows the path. Default: perpendicular.
    #[serde(default)]
    pub orientation: Option<super::types::SweepOrientationParam>,
    /// How far the profile turns about the path over its length, from none at the start: within
    /// 50 turns (18000 deg) either way. Default: none.
    #[serde(default)]
    #[schemars(with = "Option<AngleExpr>")]
    pub twist: Option<super::types::SweepTwist>,
    /// The profile's scale at the end of the path, changing linearly along it from 1 at the
    /// start: 0.01 to 100. Default: 1.
    #[serde(default)]
    pub scale: Option<NumberExpr>,
    /// Guide rails, each meeting every plane square to the path once along it, followed from the
    /// end nearest the path's start. One rail turns the profile so that its point where the rail
    /// starts stays on the rail, and scales it with the rail's distance from the path; two rails
    /// carry it between them, its points where they start staying on both. The path must have no
    /// sharp corners.
    #[serde(default)]
    pub rails: Option<super::types::SweepRails>,
    /// How the rails reshape the profile. Default: scale. Used only with `rails`.
    #[serde(default)]
    pub rail_fit: Option<super::types::RailFitParam>,
}

/// Add a box around bodies, larger by a margin on every side.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BoundingSolidParams {
    /// The bodies to enclose (`participants` doesn't change which). Default: all of them.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// Upstream features whose live created bodies are enclosed.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList>,
    /// How much larger than the bodies on every side. Default: 0.
    #[serde(default)]
    pub margin: Option<LengthExpr>,
    /// A margin for each side instead of `margin`, in this order: -X, +X, -Y, +Y, -Z, +Z. A
    /// negative one sets that side into the bodies, but not past their opposite side.
    #[serde(default)]
    pub margins: Option<[LengthExpr; 6]>,
    /// Instead of `bodies`: an envelope of this component, a box around every body placed inside
    /// it (its subcomponents' at any depth, every placement), added to the component in its axes.
    #[serde(default)]
    pub component: Option<super::component_link::ComponentRef>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

fn bodies_or_features_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["bodies"]}, {"required": ["body_features"]}]));
}

fn tools_or_features_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["tools"]}, {"required": ["tool_features"]}]));
}

/// What a Scale grows its bodies about: the bodies' centre, or a reference.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ScaleAboutParam {
    /// The bodies' centre.
    Centre(ScaleCentre),
    /// A vertex, face, edge, sketch or construction point.
    Pick(GeoRefParam),
}

/// The bodies' centre, in either spelling.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScaleCentre {
    Centre,
    Center,
}

#[derive(Debug, Deserialize)]
struct ScaleParamsRaw {
    #[serde(default, deserialize_with = "scale_bodies_opt")]
    bodies: Option<StringList>,
    #[serde(default, deserialize_with = "feature_refs_non_empty")]
    body_features: Option<super::types::FeatureRefList<true>>,
    #[serde(default)]
    factor: Option<NumberExpr>,
    #[serde(default)]
    factors: Option<ScaleFactors>,
    #[serde(default)]
    size: Option<ScaleSize>,
    #[serde(default)]
    origin: Option<Point3>,
    #[serde(default)]
    about: Option<ScaleAboutParam>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    participants: Option<StringList>,
}

/// Scale bodies about a point.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = bodies_or_features_required)]
pub struct ScaleParams {
    /// The bodies to scale.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// Upstream features whose live created bodies are scaled.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList<true>>,
    /// The same factor in every direction, above 1e-9 and below 1e6. Give it, `factors` or `size`.
    #[serde(default)]
    pub factor: Option<NumberExpr>,
    /// Different factors along X, Y and Z, each above 1e-9 and below 1e6. When given, these set
    /// the scale; a `factor` given too has no effect but must still evaluate.
    #[serde(default)]
    pub factors: Option<ScaleFactors>,
    /// The size the bodies get along X, Y and Z of their part, instead of factors: three lengths,
    /// null for an axis that keeps its size, `[100, null, "w / 2"]`. It is the size of the box
    /// round all of them. The feature keeps each length over the size the bodies have now: a
    /// parameter in the length still drives it, and a later change of the bodies scales with it.
    #[serde(default)]
    pub size: Option<ScaleSize>,
    /// A fixed point that stays where it is, in mm. Default: the origin. Not with `about`.
    #[serde(default)]
    pub origin: Option<Point3>,
    /// What stays where it is, found again each time the design updates: `"centre"` (the centre
    /// of the bodies' box as the features before the Scale leave them) or a reference (a vertex,
    /// a sketch or construction point, a circular edge's centre, a flat face's middle or a round
    /// face's end), which follows the model. Not with `origin`.
    #[serde(default)]
    pub about: Option<ScaleAboutParam>,
    // Not `FeatureCommon`: a scale makes no body, so `body_name` and `body_names` would do nothing.
    // `participants` stays because `timeline.redefine` passes a feature's own back.
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A
    /// scale changes only `bodies`, whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
}

impl<'de> Deserialize<'de> for ScaleParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let r = ScaleParamsRaw::deserialize(d)?;
        if r.bodies.is_none() && r.body_features.is_none() {
            return Err(D::Error::custom(whole("`bodies` must list bodies")));
        }
        Ok(ScaleParams {
            bodies: r.bodies,
            body_features: r.body_features,
            factor: r.factor,
            factors: r.factors,
            size: r.size,
            origin: r.origin,
            about: r.about,
            name: r.name,
            participants: r.participants,
        })
    }
}

fn scale_bodies_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<StringList>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Err(D::Error::custom(whole("`bodies` must list bodies"))),
        v => StringList::deserialize(v).map(Some).map_err(D::Error::custom),
    }
}

fn feature_refs_non_empty<'de, D: Deserializer<'de>>(d: D) -> Result<Option<super::types::FeatureRefList<true>>, D::Error> {
    super::types::FeatureRefList::<true>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize)]
struct CombineParamsRaw {
    #[serde(deserialize_with = "target_body")]
    target: String,
    #[serde(default, deserialize_with = "tool_bodies_opt")]
    tools: Option<NameList>,
    #[serde(default, deserialize_with = "feature_refs_non_empty")]
    tool_features: Option<super::types::FeatureRefList<true>>,
    #[serde(default)]
    operation: Option<CombineOperation>,
    #[serde(default)]
    touching: Option<TouchingParam>,
    #[serde(default)]
    keep_tools: Option<bool>,
    #[serde(default)]
    offset: Option<LengthExpr>,
    #[serde(default)]
    offset_edges: Option<OffsetEdgesParam>,
    #[serde(default)]
    offset_faces: Option<ToolFacesParam>,
    #[serde(default)]
    offset_radius: Option<LengthExpr>,
    #[serde(default)]
    placement: Option<Vec<super::joints::CombineConstraintParam>>,
    #[serde(default)]
    new_component: Option<bool>,
    #[serde(default)]
    component_name: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    common: FeatureCommon,
}

/// Combine bodies: join the tool bodies to the target, cut them from it, or keep only the space
/// the target shares with them. Whether each body exists stays the handler's to check.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = tools_or_features_required)]
pub struct CombineParams {
    /// The body the tools combine with, by name.
    #[schemars(with = "String")]
    pub target: String,
    #[serde(default)]
    #[schemars(schema_with = "tool_bodies_schema")]
    pub tools: Option<NameList>,
    /// Upstream features whose live created bodies are dynamically combined as tools.
    #[serde(default)]
    pub tool_features: Option<super::types::FeatureRefList<true>>,
    /// What the tools do to the target. Default: join.
    #[serde(default)]
    pub operation: Option<CombineOperation>,
    /// What a join makes of pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// Keep the tool bodies as they are. Default: false (the combine uses them up).
    #[serde(default)]
    pub keep_tools: Option<bool>,
    /// A cut only: how far each tool is grown along its faces' outward normals before it cuts
    /// (negative: shrunk, for a press fit), so the cut leaves that clearance round it. The tool
    /// bodies themselves are not changed. Default: 0.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    /// With `offset`: what the grown tool's convex edges become. Default: sharp.
    #[serde(default)]
    pub offset_edges: Option<OffsetEdgesParam>,
    /// With `offset`: points on the tool faces that move; the other faces, and tools with none
    /// of them, cut as they are. Default: every face of every tool.
    #[serde(default)]
    pub offset_faces: Option<ToolFacesParam>,
    /// With `offset_edges: round`: the radius of the rounds. Default: the offset's size.
    #[serde(default)]
    pub offset_radius: Option<LengthExpr>,
    /// Where the one tool goes against the target: 1 to 32 assembly constraints between a
    /// reference on the target and one on the tool. The boolean uses a copy of the tool moved to
    /// where they put it, worked out again on every rebuild; the tool body stays where it is.
    /// Needs exactly one tool. Default: the tool is combined where it is.
    #[serde(default)]
    #[schemars(length(min = 1, max = 32))]
    pub placement: Option<Vec<super::joints::CombineConstraintParam>>,
    /// Move the result into a new component, made for it. Default: false.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the new component's name. Default: the target's name and
    /// " Combined".
    #[serde(default)]
    pub component_name: Option<String>,
    #[serde(flatten)]
    pub common: FeatureCommon,
}

impl<'de> Deserialize<'de> for CombineParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let r = CombineParamsRaw::deserialize(d)?;
        if r.tools.is_none() && r.tool_features.is_none() {
            return Err(D::Error::custom(whole(NO_TOOLS)));
        }
        Ok(CombineParams {
            target: r.target,
            tools: r.tools,
            tool_features: r.tool_features,
            operation: r.operation,
            touching: r.touching,
            keep_tools: r.keep_tools,
            offset: r.offset,
            offset_edges: r.offset_edges,
            offset_faces: r.offset_faces,
            offset_radius: r.offset_radius,
            placement: r.placement,
            new_component: r.new_component,
            component_name: r.component_name,
            common: r.common,
        })
    }
}

/// `target`: a body name, with the handler's message for anything else, `null` included.
fn target_body<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(name) => Ok(name),
        _ => Err(D::Error::custom(whole("`target` must be a body name"))),
    }
}

/// `path_body`: the name of the body whose edges are the path, as the handler's `sweep_path`
/// reads it: a body name, or `null` (which the handler reads as absent). Anything else is
/// refused with the handler's message.
fn path_body_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(name) => Ok(Some(name)),
        _ => Err(D::Error::custom(whole("`path_body` must be a body name"))),
    }
}

/// `profile_edges`: the points of [`PathEdgePoints`], refused in the handler's words.
fn profile_edges_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PathEdgePoints>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    PathEdgePoints::deserialize(v)
        .map(Some)
        .map_err(|_| D::Error::custom(whole("`profile_edges` must list 1 to 1000 points [x, y, z] on a body's edges")))
}

/// `profile_body`: a name; `null` is none.
fn profile_body_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(name) => Ok(Some(name)),
        _ => Err(D::Error::custom(whole("`profile_body` must be a body name"))),
    }
}

/// `path_edges`: the points on the edges of the path, as the handler's `path_edge_points` reads
/// them: 1 to 1000 points, each `[x, y, z]` or `{x, y, z}` of finite numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct PathEdgePoints(pub Vec<Point3>);

impl<'de> Deserialize<'de> for PathEdgePoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let items = v.as_array().ok_or_else(|| D::Error::custom(whole("`path_edges` must be a list of points")))?;
        if items.is_empty() || items.len() > 1000 {
            return Err(D::Error::custom(whole("the path needs 1…1000 edges")));
        }
        items
            .iter()
            .map(|item| Point3::deserialize(item).map_err(|_| D::Error::custom(whole("each `path_edges` entry must be a point [x,y,z]"))))
            .collect::<Result<_, _>>()
            .map(PathEdgePoints)
    }
}

impl JsonSchema for PathEdgePoints {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "PathEdgePoints".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "The points on the body's edges that are the path, one on each edge of the chain: 1 to 1000.",
            "type": "array",
            "items": item,
            "minItems": 1,
            "maxItems": 1000
        })
    }
}

/// The handler's message for no tools.
const NO_TOOLS: &str = "`tools` must list bodies";

/// `tools`: a name or a list of names, as `params::string_list` reads it and with its messages,
/// and at least one. An empty list, and `null` (which the reader reads as none), get the
/// handler's message for no tools.
fn tool_bodies_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NameList>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Err(D::Error::custom(whole(NO_TOOLS))),
        v => match NameList::deserialize(v).map_err(D::Error::custom)? {
            NameList(names) if names.is_empty() => Err(D::Error::custom(whole(NO_TOOLS))),
            names => Ok(Some(names)),
        },
    }
}

fn tool_bodies_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The bodies combined with the target, by name: a name, or a list of one or more names (at most 10000).",
        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": MAX_STRING_LIST}]
    })
}

/// What `solid.combine` returns: a feature command's reply, with the new component's id when
/// `new_component` moved the result into one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CombineResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// With `new_component`: the id of the component the result went into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// With `placement`: how many degrees of freedom the rules leave the tool (0: fully placed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dof: Option<usize>,
}

/// Add a construction plane parallel to `base`: `offset` away along its normal, or through a
/// point.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OffsetPlaneParams {
    /// The plane it is parallel to: a plane, a planar face (the plane's origin at its middle) or
    /// a sketch (its plane, the origin at the middle of its geometry).
    pub base: OffsetBase,
    /// How far from `base`, along its normal (negative: the other way). Required unless
    /// `through` is given; not with `through` (`null` counts as not given).
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    /// A point the plane goes through instead: a vertex, a construction point, a sketch point, a
    /// fixed point, or the centre of a circular edge, a sketch circle or arc, or a spherical or
    /// toroidal face. `null` counts as not given.
    #[serde(default)]
    pub through: Option<GeoRefParam>,
    /// With a planar face as `base`: true (the default) puts the plane's origin at the face's
    /// middle, which it follows as the face changes; false keeps it where the world origin falls
    /// on the face, as Offset Planes made before had it, so an edit leaves such a plane where it
    /// is. `null` counts as not given.
    #[serde(default)]
    pub centred: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Add a construction plane: `base` turned by `angle` about an axis, or a plane through one line
/// turned about it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlaneAtAngleParams {
    /// The plane to turn. Omit for an origin, construction or `{origin, dir}` axis to turn XY
    /// brought onto the current axis (XZ when the sine of the angle to vertical is at most 1e-6).
    /// This always goes through the axis and excludes `direction_only`. A straight edge needs an
    /// adjacent flat face along it to measure `angle` from (#20233). A 2D sketch line alone gives
    /// a plane through the line, square to its sketch at 0° (#17274).
    #[serde(default)]
    pub base: Option<PlaneOrFace>,
    /// The axis it turns about. A picked edge's or face's axis points the way its largest
    /// component is positive. A sketch line `{sketch, curve}` needs `base` if the sketch is 3D.
    pub axis: PlaneAxis,
    /// How far to turn, counterclockwise looking back along `axis`'s direction.
    pub angle: AngleExpr,
    /// Use only the axis direction (projected onto `base`), not the axis as a full line.
    /// When true, the plane turns about the line through `pivot` (or the base origin).
    #[serde(default)]
    pub direction_only: Option<bool>,
    /// Pivot for `direction_only`: a vertex, sketch point, construction point or fixed point.
    /// Omit to use the base plane's origin. `null` counts as not given.
    #[serde(default)]
    pub pivot: Option<GeoRefParam>,
    /// Bring `base` onto the axis first (moved along its normal, tilted when the axis is not
    /// parallel to it), so the plane goes through the whole axis even when it is off the base.
    /// Not with `direction_only`. With an explicit `base`, default false: turn it where it is.
    #[serde(default)]
    pub through_axis: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: PlaneCommon,
}

/// Copy features or bodies across a plane: the features replayed mirrored, or the bodies copied
/// mirrored, each copy a body of its own unless `combine` joins it to its original. Or place
/// whole components again as their mirror image (`components`, as `component.mirror` does). Give
/// `features`, `bodies` or `components`: a call with none is the handler's to refuse, with its
/// message.
/// Whether each name exists is the handler's to check.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MirrorParams {
    /// The features to mirror, by name or id. Read when `bodies` lists none.
    #[serde(default)]
    pub features: Option<NameOrIdList>,
    /// The bodies to mirror, by name as the viewport shows them (or explicitly qualified as
    /// `NAME (Occ:1)`): a further instance's copy goes where that instance is.
    #[serde(default)]
    pub bodies: Option<NameList>,
    /// Optional per-body occurrence paths from the root (`[]` for a root body), one per entry in
    /// `bodies`, matching the stored feature definition (`timeline.inspect` / `timeline.edit`).
    /// Omit to resolve placements from `bodies` names.
    #[serde(default)]
    pub placements: Option<Vec<Vec<u64>>>,
    /// Whole components to mirror: occurrence or component names or ids, each as text (an id as
    /// `"17"`). Not with `features`, `bodies` or what only those take. The plane is then read in the active component's frame.
    #[serde(default)]
    pub components: Option<StringList>,
    /// With `components`: `instance` (the same part, the default) or `opposite_hand` (a new
    /// `<name> (mirror)` part). See `component.mirror`.
    #[serde(default, rename = "as", deserialize_with = "mirror_as", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MirrorAsSchema")]
    pub as_: Option<crate::cmd::MirrorAs>,
    /// With `components`: the part's own mid-plane the placement reflects it in: auto (the
    /// default), X, Y or Z.
    #[serde(default, deserialize_with = "mirror_symmetry", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MirrorSymmetrySchema")]
    pub symmetry: Option<Option<usize>>,
    /// With `components`: keep each mirrored occurrence at the mirror image of its source.
    /// Default: true.
    #[serde(default)]
    pub follow: Option<bool>,
    /// The plane to mirror across. A picked planar face, construction plane or an explicit
    /// plane's origin given as length expressions is followed on rebuild.
    pub plane: PlaneOrFace,
    /// Join each copy to its original. Default: false.
    #[serde(default)]
    pub combine: Option<bool>,
    /// What a replayed join makes of pieces that share no face: the copies of a join among
    /// `features` are joined with this setting, not their source's. Mirrored bodies don't use it.
    /// Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Faces or edges, and the size the fillet's `type` needs ([`fillet_size`]).
fn fillet_selection(schema: &mut Schema) {
    fillet_size(schema);
    // Keep the alternatives as required keys so find_commands can list them.
    schema.insert("anyOf".into(), json!([{"required": ["faces"]}, {"required": ["edges"]}, {"required": ["between_faces"]}]));
    schema.insert(
        "not".into(),
        json!({
            "required": ["between_faces"],
            "anyOf": [{"required": ["faces"]}, {"required": ["edges"]}, {"required": ["edge_radii"]}]
        }),
    );
}

/// Round edges of a body: a constant radius by default, or a chord, a curvature-continuous
/// section, two face setbacks or a radius varying along each edge (`type`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = fillet_selection)]
pub struct FilletParams {
    /// With `type: full_round`, pick three flat faces of one prism in order. Pick a side,
    /// the end to round and the parallel side. Other types round each face's eligible boundary
    /// edges, found again on replay.
    #[serde(default)]
    pub faces: Option<FaceRefs>,
    /// Round only the edges shared by two faces on one solid, saving those edges. If a
    /// single straight Chamfer separates two planar faces, replace its bevel with a
    /// constant, exact round instead. This saves both faces and the bevel.
    /// Omit `faces`, `edges` and `edge_radii`. Tangent propagation must be off.
    #[serde(default)]
    pub between_faces: Option<[FaceRef; 2]>,
    /// The edges to round: a point on each, or `{body, index}`.
    #[serde(default)]
    pub edges: Option<EdgeRefs>,
    /// The radius; the chord's width with `type: chord`, the equivalent circular setback with
    /// `type: curvature`, the start radius with `type: variable` or `spline`. Omit for a full round.
    #[serde(default)]
    pub radius: Option<LengthExpr>,
    /// `type: two_distance`: the setback on the more upward-facing face.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    /// `type: two_distance`: the setback on the other face.
    #[serde(default)]
    pub distance2: Option<LengthExpr>,
    /// `type: two_distance`: swap which face gets each distance.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The body whose edges the points pick. Default: each point is looked up on every placed
    /// body, shown or hidden, and a point on edges of 2 bodies is refused, naming them.
    #[serde(default)]
    pub body: Option<String>,
    /// Round each picked edge's tangent chain with it. Defaults to true except with `between_faces`,
    /// which requires tangent propagation off.
    #[serde(default)]
    pub tangent_chain: Option<bool>,
    /// Each picked edge's own radius, one per edge in the order of `edges`, all rounded in one
    /// fillet (`radius` is then the nominal one, usually the first). Takes a constant, exact, rolling-corner,
    /// mitred round with `tangent_chain: false`.
    #[serde(default)]
    pub edge_radii: Option<Vec<LengthExpr>>,
    #[serde(default, rename = "type")]
    pub kind: Option<FilletTypeParam>,
    /// `type: variable`: the radius at the end away from `start`; it or `radius` may be 0, where
    /// the round closes to the corner.
    #[serde(default)]
    pub radius2: Option<LengthExpr>,
    /// `type: variable` or `spline`: a point near the end the radius starts from.
    #[serde(default)]
    pub start: Option<Point3>,
    /// `type: variable`: radii between the ends, each `[position, radius]`, the position between 0
    /// and 1 from the start end. At most 100 are read.
    #[serde(default)]
    pub mid: Option<Vec<(f64, LengthExpr)>>,
    /// `type: variable`: smooth instead of straight between the radii. Default: false.
    #[serde(default)]
    pub smooth: Option<bool>,
    /// `type: spline`: the control radii after `radius`. At most 100 are read.
    #[serde(default)]
    pub radii: Option<Vec<LengthExpr>>,
    /// `type: spline`: the knot vector from 0 to 1, as many knots as all control radii, the
    /// degree (1 to 3) and one more.
    #[serde(default)]
    pub knots: Option<Vec<f64>>,
    #[serde(default)]
    pub fit: Option<FilletFitParam>,
    #[serde(default)]
    pub corner: Option<FilletCornerParam>,
    /// Corner setbacks: the corner at the vertex nearest each `vertex`, where every edge meeting it
    /// is rounded, starts its patch `distance` along each of those edges from the vertex, past
    /// where the rounds would meet. Constant-radius exact fillets only.
    #[serde(default)]
    pub setbacks: Option<Vec<SetbackParam>>,
    #[serde(default)]
    pub turn: Option<FilletTurnParam>,
    #[serde(default)]
    pub overflow: Option<FilletOverflowParam>,
    /// The feature, by id or name, that the fillet goes right after in the timeline. The edges
    /// are picked on the bodies as they were right after it, and the history marker stays after
    /// the same features. Not past the history marker. Default: at the history marker.
    #[serde(default)]
    pub after: Option<IdOrName>,
    /// With `after`: make the fillet even when a later feature that worked fails; the reply's
    /// `broken` lists them. Default: false, the fillet is refused.
    #[serde(default)]
    pub allow_errors: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A full round takes only its three faces and the usual body and feature settings.
pub(crate) const FULL_ROUND_FORBIDDEN: &[&str] = &[
    "edges",
    "between_faces",
    "radius",
    "distance",
    "distance2",
    "flip",
    "tangent_chain",
    "edge_radii",
    "radius2",
    "start",
    "mid",
    "smooth",
    "radii",
    "knots",
    "fit",
    "corner",
    "setbacks",
    "turn",
    "overflow",
];

fn fillet_size(schema: &mut Schema) {
    schema.insert("if".into(), json!({"required": ["type"], "properties": {"type": {"pattern": "^[tT][wW][oO]_[dD][iI][sS][tT][aA][nN][cC][eE]$"}}}));
    schema.insert("then".into(), json!({"required": ["distance", "distance2"]}));
    let excluded: Vec<_> = FULL_ROUND_FORBIDDEN.iter().map(|key| json!({"required": [key]})).collect();
    schema.insert(
        "else".into(),
        json!({
            "if": {"required": ["type"], "properties": {"type": {"pattern": "^[fF][uU][lL][lL]_[rR][oO][uU][nN][dD]$"}}},
            "then": {"required": ["faces"], "properties": {"faces": {"type": "array", "minItems": 3, "maxItems": 3}}, "not": {"anyOf": excluded}},
            "else": {"required": ["radius"]}
        }),
    );
}

fn face_or_edges(schema: &mut Schema) {
    require(schema, "distance");
    schema.insert("anyOf".into(), json!([{"required": ["face"]}, {"required": ["edges"]}]));
}

/// Press Pull a face or round edges. A flat face moves along its normal: a positive distance joins
/// material outward, a negative one cuts inward. A curved face offsets. A fillet's or chamfer's
/// face changes that feature's size by the distance. Edges are rounded with the distance as the
/// radius. `edges` is read before `face`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = face_or_edges)]
pub struct PressPullParams {
    /// A point on the face to move.
    #[serde(default)]
    pub face: Option<Point3>,
    /// The edges to round: a point on each, or `{body, index}`.
    #[serde(default)]
    pub edges: Option<EdgeRefs>,
    /// How far the face moves, positive outward; the radius for `edges`.
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    /// The body the face or edges are on. Default: found from the points.
    #[serde(default)]
    pub body: Option<String>,
    /// The body the flat face is on, when `body` is omitted. Disambiguates touching faces.
    #[serde(default)]
    pub face_body: Option<String>,
}

/// A fillet's or chamfer's face was pressed or pulled: the feature it belongs to changed size.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PressPullEdit {
    /// The edited feature's id.
    pub feature: u64,
    /// The edited feature's name.
    pub edited: String,
    /// A fillet's new radius, as an expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<String>,
    /// A chamfer's new distance, as an expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<String>,
    /// How many features were evaluated again.
    pub recomputed: Option<usize>,
    /// How many features were restored from earlier results.
    pub restored: Option<usize>,
}

/// What `solid.press_pull` returns.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PressPullResult {
    /// A new feature: the extrude, offset or fillet the press or pull made.
    Feature(Box<FilletResult>),
    /// An existing fillet or chamfer changed size.
    Edited(PressPullEdit),
}

/// A fillet corner set back.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetbackParam {
    /// A point at the corner's vertex.
    pub vertex: Point3,
    /// How far along each edge there the corner's patch starts.
    pub distance: LengthExpr,
}

/// Bevel edges of a body with a flat face: `distance` back from each edge along both faces, or
/// along the first face with `distance2` along the second, or with the bevel at `angle` from the
/// first. Giving both `distance2` and `angle` is the handler's to refuse.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ChamferParams {
    /// The edges to bevel: a point on each, or `{body, index}`.
    pub edges: EdgeRefs,
    /// How far the bevel cuts back from the edge: along both faces, or along the first face when
    /// `distance2` or `angle` is given. On the rim of a hole or a shaft that a modelled thread
    /// crosses (no `distance2` or `angle`), the bevel cuts the whole rim, and the distance runs
    /// from the circle of the thread's crests (the hole or the shaft as the thread left it).
    pub distance: LengthExpr,
    /// How far the bevel cuts back along the second face. Not with `angle`.
    #[serde(default)]
    pub distance2: Option<LengthExpr>,
    /// The bevel's angle from the first face. Not with `distance2`.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Which face is first: by default the one facing up most; true takes the other. Default:
    /// false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// The body whose edges the points pick. Default: whichever body has an edge there.
    #[serde(default)]
    pub body: Option<String>,
    /// Cut each picked edge's tangent chain with it. Default: true; false cuts exactly the picked
    /// edges.
    #[serde(default)]
    pub tangent_chain: Option<bool>,
    #[serde(default)]
    pub corner: Option<ChamferCornerParam>,
    #[serde(default)]
    pub overflow: Option<ChamferOverflowParam>,
    /// The feature, by id or name, that the chamfer goes right after in the timeline, as
    /// `solid.fillet`'s `after`.
    #[serde(default)]
    pub after: Option<IdOrName>,
    /// With `after`: make the chamfer even when a later feature that worked fails, as
    /// `solid.fillet`'s `allow_errors`.
    #[serde(default)]
    pub allow_errors: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// The radius applied to one edge.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AppliedRadius {
    /// A point on the edge.
    pub edge: [f64; 3],
    /// The radius it was rounded at.
    pub radius: f64,
}

/// What `solid.fillet` returns: a feature command's reply, with any automatically chosen radii.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FilletResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The automatic full round radius, or the smallest radius used by `fit: reduce` if reduced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_applied: Option<f64>,
    /// The radius of each edge in a full round or a reduced fillet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radii_applied: Option<Vec<AppliedRadius>>,
}

/// A pattern's alignment under `key`, as `cmd::alignment_param` reads it, with its message.
/// `null` is refused, as the reader refuses it.
fn alignment_at<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<solidcraft_sketch::PatternAlignment>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map(Some).map_err(|_| D::Error::custom(whole(format!("`{key}` must be left, center or right"))))
}

/// A reversal flag under `key`, as `cmd::reversed_param` reads it, with its message. `null` is
/// refused, as the reader refuses it.
fn reversed_at<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<bool>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map(Some).map_err(|_| D::Error::custom(whole(format!("`{key}` must be true or false"))))
}

// serde's `deserialize_with` takes a path, not a closure, so each key has its own reader.
fn pattern_alignment<'de, D: Deserializer<'de>>(d: D) -> Result<Option<solidcraft_sketch::PatternAlignment>, D::Error> {
    alignment_at(d, "alignment")
}

fn pattern_alignment2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<solidcraft_sketch::PatternAlignment>, D::Error> {
    alignment_at(d, "alignment2")
}

pub(super) fn reversed_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    reversed_at(d, "reversed")
}

fn pattern_reversed2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    reversed_at(d, "reversed2")
}

/// Copy features, bodies, components or picked faces evenly round an axis. Give one of
/// `features`, `bodies`, `components` or `faces`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PatternCircularParams {
    /// Copy name template: {i} is the copy index, {j} the body within a feature copy.
    /// Multiple new bodies per feature copy require {j}. Originals keep their names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_name_template: Option<String>,
    /// First copy index for {i}, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_name_start: Option<u64>,
    /// The features to copy, by name or id. Used when `bodies` and `components` are left out or empty.
    #[serde(default)]
    pub features: Option<NameOrIdList>,
    /// The bodies to copy, by name. Used when `components` is left out or empty.
    #[serde(default)]
    pub bodies: Option<NameList>,
    /// The faces of a pocket, hole or boss of one body, by a point on each or their names: what
    /// they close in is copied, and each copy cut from or joined to that body. Where the picked
    /// faces alone do not close, the rest of the pocket or boss is taken too and the reply warns.
    /// Not with `features`, `bodies`, `components`, `occurrences` or `join`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<FaceRefs>,
    /// The body `faces` are on. Default: the one body the points lie on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The components to place more of, by id or name, each from its first placement. The reply
    /// then lists the new occurrences. Not with `occurrences`.
    #[serde(default)]
    pub components: Option<NameList>,
    /// Exact component placement paths from the root to place again. A new pattern whose paths are
    /// each a root-level placement (two of one component too), or all inside one subassembly's first
    /// placement, none a copy a pattern places, is a pattern of those components (a timeline feature whose copies follow the placements picked),
    /// unless the active component is placed moved or turned. Otherwise they are all placed once,
    /// as free placements, and the reply warns. Not with `components`.
    #[serde(default)]
    pub occurrences: Option<Vec<Vec<u64>>>,
    /// The axis to turn about. The coordinates of `{origin, dir}`'s origin may also be length
    /// expressions, which the pattern follows.
    pub axis: PatternAxis,
    /// How many, the original included: a whole number or an expression that gives one.
    pub count: NumberExpr,
    /// The angle the copies span. Default: 360 deg; a partial arc includes both ends.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Where the original sits in the pattern. Default: right, the original stays fixed.
    #[serde(default, deserialize_with = "pattern_alignment", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "super::sketch_modify::alignment_schema")]
    pub alignment: Option<solidcraft_sketch::PatternAlignment>,
    /// Flip the pattern's direction; for an even count centred, selects the extra side.
    #[serde(default, deserialize_with = "reversed_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub reversed: Option<bool>,
    /// Join the bodies copied from and their copies where they touch or overlap, so a part
    /// patterned from one piece is one body at any count; copies that touch nothing stay bodies of
    /// their own (#21625). Default: false, every copy a body of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<bool>,
    /// Entire placements to omit, using public instance numbers (2 is the first copy) or saved placement steps.
    #[serde(default, deserialize_with = "skipped_pattern_instances", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "skipped_pattern_instances_schema")]
    pub skip: Option<Vec<solidcraft_doc::PatternAddress>>,
    /// Individually omitted copies as [instance, source feature name or ID, zero-based member].
    /// The original is 1 and cannot be skipped; the first copy is 2. For bodies the source is 0.
    /// Saved placement steps and stable member identities can be sent back unchanged.
    #[serde(default, deserialize_with = "skipped_pattern_members", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "skipped_pattern_members_schema")]
    pub skip_members: Option<Value>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What the patterns return: `solid.pattern.rectangular`, `solid.pattern.circular` and
/// `solid.pattern.path` all finish through `features::finish_pattern`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PatternResult {
    /// With `features` or `bodies`.
    Feature {
        #[serde(flatten)]
        result: Box<FeatureResult>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_name_template: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_name_start: Option<u64>,
    },
    /// /// With `components` or `occurrences`.
    Components {
        /// The new occurrences' ids.
        occurrences: Vec<u64>,
        /// Why the copies were placed once, as free placements, with no pattern feature.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
        /// Each part a Combine had used up a body of, tools not kept: its free copies place a copy
        /// of it of its own instead, as `occurrence.copy` does. Left out when there is none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        independent: Vec<super::component::IndependentPlacement>,
        /// In the warn parameter-check mode: what the call's parameters got wrong.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        param_warnings: Vec<String>,
    },
}

/// A rigid matrix, in row-major order, with translation in its last column.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MoveMatrix {
    Flat3([f64; 12]),
    Flat4([f64; 16]),
    Rows3([[f64; 4]; 3]),
    Rows4([[f64; 4]; 4]),
}

/// Move or copy bodies, rotating about an origin before translating, in world coordinates.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveParams {
    /// Bodies to move or copy. May be omitted when copying only components.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "StringList")]
    pub bodies: Option<StringList>,
    /// Upstream features whose live created bodies are moved or copied.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList>,
    /// Component occurrence paths, root first, to copy independently. Requires `copy: true`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<Vec<u64>>")]
    pub occurrences: Option<Vec<Vec<u64>>>,
    /// Translation after rotation; default zero. Coordinates are lengths.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "PointExpr3")]
    pub translate: Option<PointExpr3>,
    /// Rotation pivot in world coordinates. Default: the moved body's component's origin, which
    /// is the world origin for bodies at the root. Coordinates are lengths.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "PointExpr3")]
    pub origin: Option<PointExpr3>,
    /// Non-zero rotation direction in world coordinates. Default: world Z when `origin` is given,
    /// else the moved body's component's Z, which is world Z for bodies at the root.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Direction3")]
    pub axis: Option<Direction3>,
    /// The edge or round face of the model the turn was picked on, `{edge|face: [x,y,z], body?}`:
    /// the move keeps turning about it where it is, when an earlier step moves the body
    /// (#17974). `axis` gives the turn's sense, and with `origin` the line used when the edge
    /// is not found.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "GeoRefParam")]
    pub about: Option<GeoRefParam>,
    /// With `origin` and `angle`: `origin` belongs to the bodies, so the turn keeps its place
    /// relative to the centre of their bounding box when an earlier step moves them. Default
    /// false: `origin` stays where it is.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub follow_bodies: Option<bool>,
    /// Angle expression; default zero.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "AngleExpr")]
    pub angle: Option<AngleExpr>,
    /// Rigid matrix instead of translate, origin, axis and angle. Scales, shears and mirrors are refused.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "MoveMatrix")]
    pub matrix: Option<MoveMatrix>,
    /// With matrix: positive rotation tolerance, at most 1e-3; default 1e-9.
    #[serde(default)]
    #[schemars(with = "Option<super::component::MatrixTolerance>")]
    pub tolerance: Option<f64>,
    /// Keep the source bodies and transform new copies; default false.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub copy: Option<bool>,
    /// Construction features (names or feature ids) moved with the bodies, such as a Center Pole
    /// held by fixed points.
    #[serde(default)]
    pub carry: Option<Vec<ConstructionRef>>,
    /// Construction features (names or feature ids) built on the bodies but left where they are.
    #[serde(default)]
    pub leave: Option<Vec<ConstructionRef>>,
    #[serde(flatten, deserialize_with = "super::feature_common")]
    pub common: super::FeatureCommon,
}

/// A construction feature, by name or by feature id.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ConstructionRef {
    Name(String),
    Id(u64),
}

/// Body features, component copies, or repeated placements moved together.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum MoveResult {
    Feature {
        #[serde(flatten)]
        feature: FeatureResult,
        #[serde(skip_serializing_if = "Option::is_none")]
        features: Option<Vec<u64>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        occurrences: Option<Vec<u64>>,
    },
    Copies {
        occurrences: Vec<u64>,
    },
    Placements {
        placements: Vec<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        bodies: Option<FeatureResult>,
    },
}

/// A pattern direction, as `features::pattern_rect` reads `dir1` and `dir2` (`params::vec3`):
/// `[x, y, z]` or `{x, y, z}` of finite numbers, with the handler's message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatternDir(pub cad_values::Vec3);

impl<'de> Deserialize<'de> for PatternDir {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::params::vec3(&Value::deserialize(d)?).map(PatternDir).ok_or_else(|| D::Error::custom("must be [x, y, z]"))
    }
}

impl JsonSchema for PatternDir {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "PatternDir".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        // The bounds are `params::finite`'s.
        let c = json!({"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9});
        json_schema!({
            "description": "A direction: [x, y, z] or {\"x\", \"y\", \"z\"}. The vector's length does not change the step.",
            "anyOf": [
                {"type": "array", "items": c, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": c, "y": c, "z": c}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

// `count1` and `spacing1` are not required: one of them is worked out with an extent.
fn rectangular_required(schema: &mut Schema) {
    require(schema, "dir1");
}

fn skipped_pattern_instances<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<solidcraft_doc::PatternAddress>>, D::Error> {
    crate::params::pattern_skip(&Value::deserialize(d)?).map(Some).map_err(|error| D::Error::custom(whole(error)))
}

fn pattern_placement_schema() -> Value {
    let coordinate = json!({"type":"integer", "minimum":0, "maximum":crate::params::MAX_PATTERN_SKIP - 1});
    let step = |source| {
        json!({
            "type":"array", "minItems":3, "maxItems":3,
            "prefixItems":[source, coordinate, coordinate],
            "not":{"prefixItems":[{}, {"enum":[0]}, {"enum":[0]}]}
        })
    };
    json!({"anyOf":[
        {"type":"integer", "minimum":2, "maximum":crate::params::MAX_PATTERN_SKIP},
        {"type":"array", "minItems":1, "maxItems":crate::params::MAX_PATTERN_STEPS,
         "prefixItems":[step(json!({"enum":[0]}))], "items":step(json!({"type":"integer","minimum":1}))}
    ]})
}

fn skipped_pattern_instances_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type":"array", "maxItems":crate::params::MAX_PATTERN_SKIP, "items":pattern_placement_schema()})
}

fn skipped_pattern_members<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let value = Value::deserialize(d)?;
    crate::params::pattern_skip_members(&value).map_err(|error| D::Error::custom(whole(error)))?;
    Ok(Some(value))
}

fn skipped_pattern_members_schema(_: &mut SchemaGenerator) -> Schema {
    let id = json!({"type":"integer", "minimum":0});
    let name = json!({"type":"string", "minLength":1, "maxLength":4096});
    let stable = |kind, mut properties: serde_json::Map<String, Value>, mut required: Vec<&str>| {
        properties.insert("type".into(), json!({"enum":[kind]}));
        required.push("type");
        json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false})
    };
    let member = json!({"anyOf":[
        {"type":"integer", "minimum":0, "maximum":crate::params::MAX_PATTERN_MEMBERS - 1},
        stable("single", serde_json::Map::new(), vec![]),
        stable("sketch_point", serde_json::Map::from_iter([("sketch".into(),id.clone()),("point".into(),name.clone())]), vec!["sketch","point"]),
        stable("profile", serde_json::Map::from_iter([("sketch".into(),id.clone()),("curves".into(),json!({"type":"array", "items":name,"minItems":1,"maxItems":crate::params::MAX_STRING_LIST}))]), vec!["sketch","curves"]),
        stable("body", serde_json::Map::from_iter([("body".into(),name.clone()),("path".into(),json!({"type":"array", "items":id,"maxItems":64}))]), vec!["body","path"])
    ]});
    json_schema!({"type":"array", "maxItems":crate::params::MAX_PATTERN_MEMBERS,
        "items":{"type":"array","minItems":3,"maxItems":3,"prefixItems":[pattern_placement_schema(),
            {"anyOf":[{"type":"integer","minimum":0}, name]}, member]}})
}

/// Copy features, bodies, components or picked faces in a row, or a grid with a second direction.
/// Give one of `features`, `bodies`, `components` or `faces`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = rectangular_required)]
pub struct PatternRectangularParams {
    /// Copy name template: {i} is the copy index, {j} the body within a feature copy.
    /// Multiple new bodies per feature copy require {j}. Originals keep their names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_name_template: Option<String>,
    /// First copy index for {i}, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_name_start: Option<u64>,
    /// The features to copy, by name or id. Used when `bodies` and `components` are left out or empty.
    #[serde(default)]
    pub features: Option<NameOrIdList>,
    /// The bodies to copy, by name. Used when `components` is left out or empty.
    #[serde(default)]
    pub bodies: Option<NameList>,
    /// The faces of a pocket, hole or boss of one body, by a point on each or their names: what
    /// they close in is copied, and each copy cut from or joined to that body. Where the picked
    /// faces alone do not close, the rest of the pocket or boss is taken too and the reply warns.
    /// Not with `features`, `bodies`, `components`, `occurrences` or `join`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces: Option<FaceRefs>,
    /// The body `faces` are on. Default: the one body the points lie on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The components to place more of, by id or name, each from its first placement. The reply
    /// then lists the new occurrences. Not with `occurrences`.
    #[serde(default)]
    pub components: Option<NameList>,
    /// Exact component placement paths from the root to place again. A new pattern whose paths are
    /// each a root-level placement (two of one component too), or all inside one subassembly's first
    /// placement, none a copy a pattern places, is a pattern of those components (a timeline feature whose copies follow the placements picked),
    /// unless the active component is placed moved or turned. Otherwise they are all placed once,
    /// as free placements, and the reply warns. Not with `components`.
    #[serde(default)]
    pub occurrences: Option<Vec<Vec<u64>>>,
    // `dir1` is optional in the type and required in the schema: left out, the handler refuses
    // the call with its own message ("`dir1` must be [x, y, z]"), which the check would otherwise
    // replace with "`dir1` is required". `count1` and `spacing1` are read as `dir1`; the
    // handler requires the ones `distance1` uses.
    /// The first direction.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "PatternDir")]
    pub dir1: Option<PatternDir>,
    /// How many along the first direction, the original included: a whole number or an
    /// expression that gives one. Not needed with `spacing_extent`.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "NumberExpr")]
    pub count1: Option<NumberExpr>,
    /// The step between neighbours along the first direction. Not needed with `count_extent`.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "LengthExpr")]
    pub spacing1: Option<LengthExpr>,
    // The handler reads `dir2`, `count2` and `spacing2` leniently: one it can't read is left
    // out, as `null` is. The contract refuses a value of the wrong form and lets `null` through.
    /// A second direction, for a grid. Default: none, a single row.
    #[serde(default)]
    pub dir2: Option<PatternDir>,
    /// How many along the second direction, the original included.
    #[serde(default)]
    pub count2: Option<NumberExpr>,
    /// The step between neighbours along the second direction.
    #[serde(default)]
    pub spacing2: Option<LengthExpr>,
    /// First direction's final position from a straight edge, planar face or plane. Also give `count1`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "GeoRefParam")]
    pub reference1: Option<GeoRefParam>,
    /// Nonnegative length to leave before `reference1`. Defaults to zero.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LengthExpr")]
    pub offset1: Option<LengthExpr>,
    /// Second direction's final position from geometry. Also give `dir2` and `count2`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "GeoRefParam")]
    pub reference2: Option<GeoRefParam>,
    /// Nonnegative length to leave before `reference2`. Defaults to zero.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LengthExpr")]
    pub offset2: Option<LengthExpr>,
    /// Where the original sits along the first direction. Default: right,
    /// the original at the start.
    #[serde(default, deserialize_with = "pattern_alignment", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "super::sketch_modify::alignment_schema")]
    pub alignment: Option<solidcraft_sketch::PatternAlignment>,
    /// Where the original sits along the second direction. Default: right.
    #[serde(default, deserialize_with = "pattern_alignment2", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "super::sketch_modify::alignment_schema")]
    pub alignment2: Option<solidcraft_sketch::PatternAlignment>,
    /// Flip the first direction; for an even count centred, selects the extra side.
    #[serde(default, deserialize_with = "reversed_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub reversed: Option<bool>,
    /// Flip the second direction.
    #[serde(default, deserialize_with = "pattern_reversed2", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub reversed2: Option<bool>,
    /// What sets the first direction's copies: `count_spacing` (the default: `count1` and
    /// `spacing1`), `count_extent` (`count1` and `extent1`; the spacing is the extent divided by
    /// one less than the count) or `spacing_extent` (`spacing1` and `extent1`; as many copies as
    /// fit, none past the extent's end), `count_list` (`count1` and `spacing_list1`), or
    /// `count_total` (`count1` and `extent1`, including seed width; body or feature seeds).
    #[serde(default, deserialize_with = "pattern_distance1")]
    pub distance1: Option<PatternDistanceParam>,
    /// What sets the second direction's copies, as `distance1`.
    #[serde(default, deserialize_with = "pattern_distance2")]
    pub distance2: Option<PatternDistanceParam>,
    /// The distance from the first copy to the last along the first direction, greater than
    /// zero, for `count_extent` and `spacing_extent`; occupied length for `count_total`.
    #[serde(default)]
    pub extent1: Option<LengthExpr>,
    /// The extent along the second direction.
    #[serde(default)]
    pub extent2: Option<LengthExpr>,
    /// `spacing_extent`: one more copy exactly at the extent's end when the spacing doesn't divide
    /// it, so only the last gap is shorter. Default false.
    #[serde(default, deserialize_with = "copy_at_end1")]
    pub copy_at_end1: Option<bool>,
    /// As `copy_at_end1`, along the second direction.
    #[serde(default, deserialize_with = "copy_at_end2")]
    pub copy_at_end2: Option<bool>,
    /// `count_list`: the gaps between neighbours along the first direction, each greater than
    /// zero, used in turn and from the start again: `[10, 20, 30]` with a count of 5 puts the
    /// copies at 10, 30, 60 and 70. Centred, the list runs out from the original on both sides.
    #[serde(default, deserialize_with = "spacing_list1")]
    pub spacing_list1: Option<Vec<LengthExpr>>,
    /// As `spacing_list1`, along the second direction.
    #[serde(default, deserialize_with = "spacing_list2")]
    pub spacing_list2: Option<Vec<LengthExpr>>,
    /// Join the bodies copied from and their copies where they touch or overlap, so a part
    /// patterned from one piece is one body at any count; copies that touch nothing stay bodies of
    /// their own (#21625). Default: false, every copy a body of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<bool>,
    /// One-based copy numbers to leave out. The original (1) always remains.
    #[serde(default, deserialize_with = "skipped_pattern_instances", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "skipped_pattern_instances_schema")]
    pub skip: Option<Vec<solidcraft_doc::PatternAddress>>,

    /// Individually omitted copies as [instance, source feature name or ID, zero-based member].
    /// The original is 1 and cannot be skipped; the first copy is 2. For bodies the source is 0.
    /// Saved placement steps and stable member identities can be sent back unchanged.
    #[serde(default, deserialize_with = "skipped_pattern_members", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "skipped_pattern_members_schema")]
    pub skip_members: Option<Value>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// A rectangular pattern direction's distance type, as `features::pattern_direction` reads it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatternDistanceParam {
    CountSpacing,
    CountExtent,
    CountTotal,
    SpacingExtent,
    CountList,
}

/// A distance type under `key`, with the handler's message; `null` is read as left out.
fn distance_at<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<PatternDistanceParam>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => serde_json::from_value(v)
            .map(Some)
            .map_err(|_| D::Error::custom(whole(format!("`{key}` must be count_spacing, count_extent, spacing_extent, count_list or count_total")))),
    }
}

/// A Copy at the end flag under `key`, with the handler's message; `null` is read as left out.
fn copy_at_end_at<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(format!("`{key}` must be true or false")))),
    }
}

fn pattern_distance1<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PatternDistanceParam>, D::Error> {
    distance_at(d, "distance1")
}

fn pattern_distance2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PatternDistanceParam>, D::Error> {
    distance_at(d, "distance2")
}

fn copy_at_end1<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    copy_at_end_at(d, "copy_at_end1")
}

fn copy_at_end2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    copy_at_end_at(d, "copy_at_end2")
}

/// A spacing list under `key`, with the handler's message; `null` is read as left out.
fn spacing_list_at<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<Vec<LengthExpr>>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => serde_json::from_value(v)
            .map(Some)
            .map_err(|_| D::Error::custom(whole(format!("`{key}` must be a list of spacings, each a number or an expression")))),
    }
}

fn spacing_list1<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<LengthExpr>>, D::Error> {
    spacing_list_at(d, "spacing_list1")
}

fn spacing_list2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<LengthExpr>>, D::Error> {
    spacing_list_at(d, "spacing_list2")
}

/// The most curves a pattern path lists, as `features::pattern_path` reads it.
const MAX_PATH_CURVES: usize = 1000;

/// Pattern on Path's `path`: 1 to 1000 curve ids, read through `NameList` (as
/// `params::string_list` reads them), with the handler's message for any other count, `null`
/// (read as no curves) included.
fn path_curves<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NameList>, D::Error> {
    super::features_more::names_in(d, 1..=MAX_PATH_CURVES, "`path` must list 1…1000 curve ids")
}

fn path_curves_schema(_: &mut SchemaGenerator) -> Schema {
    super::features_more::names_schema("The path's curve ids in the path sketch, in order along the path: 1 to 1000.", MAX_PATH_CURVES)
}

/// Pattern on Path's `sketch`, the other name of `path_sketch`: the handler reads it only when
/// `path_sketch` is left out, and names `path_sketch` when it refuses it.
fn path_sketch_alias<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SketchRef>, D::Error> {
    SketchRef::deserialize(Value::deserialize(d)?).map(Some).map_err(|_| D::Error::custom(whole("`path_sketch` must be a sketch id or name")))
}

/// Pattern on Path's `orientation`, as `features::pattern_path` reads it: one of its words, in
/// lower case, with its message; true when the copies turn with the path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathOrientationParam(pub bool);

// The words the handler takes, and whether each turns the copies with the path.
const PATH_ORIENTATIONS: [(&str, bool); 4] = [("identical", false), ("path", true), ("path_direction", true), ("along_path", true)];

impl<'de> Deserialize<'de> for PathOrientationParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(word) => PATH_ORIENTATIONS
                .iter()
                .find(|(w, _)| *w == word)
                .map(|(_, along)| PathOrientationParam(*along))
                .ok_or_else(|| D::Error::custom(whole(format!("unknown orientation `{word}` (identical or path)")))),
            // The handler ignores a value that isn't text; the contract refuses it.
            _ => Err(D::Error::custom("must be identical or path")),
        }
    }
}

impl JsonSchema for PathOrientationParam {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "PathOrientation".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let words: Vec<&str> = PATH_ORIENTATIONS.iter().map(|(w, _)| *w).collect();
        json_schema!({
            "description": "How each copy is turned: identical (the default), as the original, or path, turned with the path's direction (path_direction and along_path are aliases). Lower case.",
            "type": "string",
            "enum": words
        })
    }
}

/// Pattern on Path's `spacing_measured`: along the path, or the straight distance between
/// neighbours' starts on it, as a chain's links sit on their pins.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathSpacingMeasured {
    /// Along the path (the default).
    AlongPath,
    /// In a straight line from each copy's start on the path to the next one's.
    Straight,
}

fn path_required(schema: &mut Schema) {
    require(schema, "count");
}

/// Copy features, bodies or components along a chain of sketch curves, or along a chain of a body's
/// edges. Give one of `features`, `bodies` or `components`, the path (`path_sketch` and `path`, or
/// `path_body` and `path_edges`), and `spacing` or `distance`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = path_required)]
pub struct PatternPathParams {
    /// Copy name template: {i} is the copy index, {j} the body within a feature copy.
    /// Multiple new bodies per feature copy require {j}. Originals keep their names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_name_template: Option<String>,
    /// First copy index for {i}, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_name_start: Option<u64>,
    /// The features to copy, by name or id. Used when `bodies` and `components` are left out or empty.
    #[serde(default)]
    pub features: Option<NameOrIdList>,
    /// The bodies to copy, by name. Used when `components` is left out or empty.
    #[serde(default)]
    pub bodies: Option<NameList>,
    /// The components to place more of, by id or name, each from its first placement. The reply
    /// then lists the new occurrences. Not with `occurrences`.
    #[serde(default)]
    pub components: Option<NameList>,
    /// Exact component placement paths from the root to place again. A new pattern whose paths are
    /// each a root-level placement (two of one component too), or all inside one subassembly's first
    /// placement, none a copy a pattern places, is a pattern of those components (a timeline feature whose copies follow the placements picked),
    /// unless the active component is placed moved or turned. Otherwise they are all placed once,
    /// as free placements, and the reply warns. Not with `components`.
    #[serde(default)]
    pub occurrences: Option<Vec<Vec<u64>>>,
    /// The sketch holding the path, by id or name, also given as `sketch`. Not needed when the
    /// path is a body's edges.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "SketchRef")]
    pub path_sketch: Option<SketchRef>,
    /// `path_sketch`'s other name, read only when `path_sketch` is left out.
    #[serde(default, deserialize_with = "path_sketch_alias")]
    #[schemars(with = "SketchRef")]
    pub sketch: Option<SketchRef>,
    // Optional: the path is these curves or `path_edges`; with neither, the handler refuses the
    // call with its own message.
    #[serde(default, deserialize_with = "path_curves")]
    #[schemars(schema_with = "path_curves_schema")]
    pub path: Option<NameList>,
    /// The name of the body whose edges are the path, instead of a sketch's curves.
    #[serde(default, deserialize_with = "path_body_opt", skip_serializing_if = "Option::is_none")]
    pub path_body: Option<String>,
    /// The points on that body's edges that are the path, 1 to 1000.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PathEdgePoints")]
    pub path_edges: Option<PathEdgePoints>,
    // Optional in the type, required in the schema, for the handler's message (as `count1`).
    /// How many, the original included: a whole number or an expression that gives one.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "NumberExpr")]
    pub count: Option<NumberExpr>,
    // The handler takes `spacing` when it can read it, else `distance`, and refuses the call
    // when it can read neither; the contract refuses either given in the wrong form.
    /// Fit the count to the path instead of specifying spacing or distance.
    #[serde(default)]
    pub even_spacing: bool,
    /// The step along the path between neighbours. Used before `distance`.
    #[serde(default)]
    pub spacing: Option<LengthExpr>,
    /// The length along the path from the first copy to the last, instead of `spacing`.
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    /// The start point: how far along the path the original sits, the copies measured on from
    /// there. Default 0, the path's start. Give this or `start_fraction`, not both.
    #[serde(default)]
    pub start: Option<LengthExpr>,
    /// The start point as a fraction, 0 to 1, of the path's length, kept as the path changes.
    #[serde(default)]
    pub start_fraction: Option<NumberExpr>,
    /// How each copy is turned. Default: identical.
    #[serde(default)]
    pub orientation: Option<PathOrientationParam>,
    /// How the spacing is measured. Default: along_path.
    #[serde(default)]
    pub spacing_measured: Option<PathSpacingMeasured>,
    /// Run along the path from its other end. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// Entire placements to omit, using public instance numbers (2 is the first copy) or saved placement steps.
    #[serde(default, deserialize_with = "skipped_pattern_instances", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "skipped_pattern_instances_schema")]
    pub skip: Option<Vec<solidcraft_doc::PatternAddress>>,
    /// Individually omitted copies as [instance, source feature name or ID, zero-based member].
    /// The original is 1 and cannot be skipped; the first copy is 2. For bodies the source is 0.
    /// Saved placement steps and stable member identities can be sent back unchanged.
    #[serde(default, deserialize_with = "skipped_pattern_members", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "skipped_pattern_members_schema")]
    pub skip_members: Option<Value>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

// ---- Shell and Draft (#12752) ----
//
// Both read their faces with `features::face_points` ([`FaceRefs`]), Draft its neutral plane
// with `features::plane_param` ([`PlaneParam`]). The keys a handler needs are optional in the
// types and required in the schemas, so a call without one gets the handler's own message; a
// `null` goes to the key's type (`present`), which refuses it with that message.

/// Shell's `faces`: the faces to open, as [`FaceRefs`] reads them, or an empty list for a closed
/// hollow body, its void sealed inside.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellFaces(pub Option<FaceRefs>);

impl<'de> Deserialize<'de> for ShellFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(list) if list.is_empty() => Ok(ShellFaces(None)),
            v => FaceRefs::deserialize(v).map(|faces| ShellFaces(Some(faces))).map_err(D::Error::custom),
        }
    }
}

impl JsonSchema for ShellFaces {
    fn schema_name() -> Cow<'static, str> {
        "ShellFaces".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The faces to open, 1 to 4096 points or face names; or an empty list for a closed hollow body, its void sealed inside.",
            "anyOf": [{"type": "array", "maxItems": 0}, generator.subschema_for::<FaceRefs>()]
        })
    }
}

/// The values of Shell's `direction` (lowercased), as the handler reads them: empty text is
/// inside, the default.
const SHELL_DIRECTIONS: [&str; 4] = ["inside", "outside", "both", ""];

/// Shell's `direction`, with the handler's message for a word it doesn't know. The handler reads
/// a `direction` that isn't text as left out; the contract refuses it.
fn shell_direction<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) if SHELL_DIRECTIONS.contains(&s.to_ascii_lowercase().as_str()) => Ok(Some(s.to_ascii_lowercase())),
        _ => Err(D::Error::custom(whole("`direction` must be inside, outside or both"))),
    }
}

fn shell_direction_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Which way the walls grow from the body's faces: inside (the default; empty text too), outside or both. Matching ignores case.",
        "type": ["string", "null"],
        "enum": [SHELL_DIRECTIONS[0], SHELL_DIRECTIONS[1], SHELL_DIRECTIONS[2], SHELL_DIRECTIONS[3], null]
    })
}

fn faces_required(schema: &mut Schema) {
    require(schema, "faces");
}

/// Hollow a solid into walls of a thickness, opening the faces picked (none: a closed hollow
/// body). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = faces_required)]
pub struct ShellParams {
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message; a `null` goes to `ShellFaces` (`present`), which refuses it the same way.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ShellFaces")]
    pub faces: Option<ShellFaces>,
    /// The walls' thickness.
    pub thickness: LengthExpr,
    #[serde(default, deserialize_with = "shell_direction")]
    #[schemars(schema_with = "shell_direction_schema")]
    pub direction: Option<String>,
    /// The body to hollow, by name. Needed with no faces when the design has several bodies.
    #[serde(default)]
    pub body: Option<String>,
    /// True: each face picked opens its whole chain of smoothly joined faces too. Default: false.
    #[serde(default)]
    pub tangent_chain: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

fn faces_and_neutral_required(schema: &mut Schema) {
    require(schema, "faces");
    require(schema, "neutral");
}

fn neutral_plane<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PlaneParam>, D::Error> {
    let v = Value::deserialize(d)?;
    match super::types::plane_problem_named(&v, "neutral") {
        Some(why) => Err(D::Error::custom(why)),
        None => Ok(Some(PlaneParam(v))),
    }
}

/// Draft faces so the part comes out of its mould along the pull direction. By default,
/// faces tilt about their intersection with the neutral plane. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = faces_and_neutral_required)]
pub struct DraftParams {
    // Required in the schema (`faces_and_neutral_required`), optional in the type, as Shell's.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "FaceRefs")]
    pub faces: Option<FaceRefs>,
    /// The draft angle. Added to the wall's own slope. Tangent draft measures it from the pull
    /// direction instead, from 0° (the silhouette) up to but excluding 90°.
    pub angle: AngleExpr,
    /// The plane where tilted faces keep their size, or where a tangent draft ends.
    #[serde(default, deserialize_with = "neutral_plane")]
    #[schemars(with = "PlaneParam")]
    pub neutral: Option<PlaneParam>,
    /// The pull direction, [x, y, z]. Defaults to the neutral plane's normal.
    /// Tangent draft allows either direction perpendicular to that plane.
    #[serde(default)]
    pub pull: Option<Direction3>,
    /// Fill undercuts to the neutral plane with walls tangent to a sphere, an axial ring
    /// torus or a transverse cylindrical face on a convex extrusion. Changing the angle moves the
    /// reflect lines where these walls start. Defaults to false.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub tangent: Option<bool>,
    /// The body the faces are on, by name. Default: the body at each face.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// The most faces one Thread feature takes, as `solid.thread` reads `faces`.
const MAX_THREAD_FACES: usize = 1024;

/// The handler's reading of one Thread face pick: a point, or an object with a `point`.
fn thread_point(v: &Value) -> Option<cad_values::Vec3> {
    crate::params::vec3(v).or_else(|| v.get("point").and_then(crate::params::vec3))
}

/// Thread's `face`: a point on a cylindrical face, `[x, y, z]`, `{x, y, z}` or `{point}`, read as
/// the handler reads it, with its message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadFacePoint(pub cad_values::Vec3);

impl<'de> Deserialize<'de> for ThreadFacePoint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        thread_point(&Value::deserialize(d)?)
            .map(ThreadFacePoint)
            .ok_or_else(|| D::Error::custom(whole("`face` must be a point [x, y, z] on a cylindrical face")))
    }
}

impl JsonSchema for ThreadFacePoint {
    fn schema_name() -> Cow<'static, str> {
        "ThreadFacePoint".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "A point on the cylindrical face to thread, in mm: [x, y, z], {\"x\", \"y\", \"z\"} or {\"point\": [x, y, z]}. Give it or `faces`.",
            "anyOf": [point, {"type": "object", "properties": {"point": point}, "required": ["point"]}]
        })
    }
}

/// Thread's `faces`: 1 to 1024 entries `{body, point}`, read as the handler reads them, with its
/// messages. Whether a body exists, and whether the faces share a component, stay the handler's to
/// check.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadFaces(pub Vec<Value>);

impl<'de> Deserialize<'de> for ThreadFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let entries = v
            .as_array()
            .filter(|entries| !entries.is_empty() && entries.len() <= MAX_THREAD_FACES)
            .ok_or_else(|| D::Error::custom(whole("`faces` must contain between 1 and 1024 points on cylindrical faces")))?;
        if entries.iter().any(|e| thread_point(e).is_none()) {
            return Err(D::Error::custom(whole("`faces` must be finite points [x, y, z] on cylindrical faces")));
        }
        if entries.iter().any(|e| e.get("body").and_then(Value::as_str).is_none()) {
            return Err(D::Error::custom(whole("each entry of `faces` must be {body, point}")));
        }
        Ok(ThreadFaces(entries.clone()))
    }
}

impl JsonSchema for ThreadFaces {
    fn schema_name() -> Cow<'static, str> {
        "ThreadFaces".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "The cylindrical faces to thread with the same options, 1 to 1024, each {\"body\", \"point\"}: the body's exact world name or an unambiguous definition name, and a point on the face in mm. Every body must belong to the same component. An automatic size fits each face on its own. Not with `face`.",
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_THREAD_FACES,
            "items": {
                "type": "object",
                "properties": {"body": {"type": "string"}, "point": point},
                "required": ["body", "point"]
            }
        })
    }
}

/// A word Thread reads with an exact match (no trimming, case counts), with the handler's message
/// for any other text. A value that isn't text, which the handler reads as left out, is refused.
fn thread_word<'de, D: Deserializer<'de>>(d: D, words: &[&str], unknown: impl Fn(&str) -> String) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) if words.contains(&s.as_str()) => Ok(Some(s)),
        Value::String(s) => Err(D::Error::custom(whole(unknown(&s)))),
        _ => Err(D::Error::custom(format!("must be one of {}", words.join(", ")))),
    }
}

fn thread_hand<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    thread_word(d, &["right", "left", "both"], |h| format!("unknown hand `{h}` (right, left or both)"))
}

fn thread_hand_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Which way the thread turns: right, left, or both (a right- and a left-handed groove crossing, as on a reversing screw). Default: right.",
        "type": ["string", "null"],
        "enum": ["right", "left", "both", null]
    })
}

fn thread_steep_flank<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    thread_word(d, &["start", "end"], |h| format!("unknown steep_flank `{h}` (start or end)"))
}

fn thread_steep_flank_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "For buttress threads only, the series buttress_metric and buttress_inch and a custom thread of the S or Butt profile (refused with any other thread): which end of the thread the steep flank of the screw's teeth faces, start or end. Default: end, the way the thread's axis points.",
        "type": ["string", "null"],
        "enum": ["start", "end", null]
    })
}

fn thread_tip<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    thread_word(d, &["none", "start", "end", "both"], |t| match t {
        "chamfer" => "tip `chamfer` is now `both` (every free end), `start` (the start only) or `end` (the far end only)".to_string(),
        t => format!("unknown tip `{t}` (none, start, end or both)"),
    })
}

fn thread_tip_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Chamfered ends, on any thread, cosmetic or modelled: on a shaft a chamfered end as in ISO 4753, the last teeth tapering into the cone; in a hole a countersunk entry. none; start (the end the thread starts from, which must be free: not with an `offset`, which starts the thread inside the face); end (only the far end, which must be free); or both (each free end the thread reaches). A modelled thread's chamfered end is the same cut as a Chamfer of that rim after the Thread: the cone trims the thread's first teeth. Default: none.",
        "type": ["string", "null"],
        "enum": ["none", "start", "end", "both", null]
    })
}

fn thread_extent<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    thread_word(d, &["full", "length", "up_to"], |e| format!("unknown extent `{e}` (full, length or up_to)"))
}

fn thread_extent_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How far the thread runs: full (the whole face, with no `length` or `up_to`), length (needs `length`) or up_to (needs `up_to`). Default: length when `length` is given, up_to when `up_to` is, else full.",
        "type": ["string", "null"],
        "enum": ["full", "length", "up_to", null]
    })
}

/// Thread's `series`, as the handler reads it (`cmd::threads::series_named`: a series key or the
/// catalogue's name for one; trimmed, any case), with the handler's message for a name it doesn't
/// know. Blank text is left out, as the handler leaves it out; a value that isn't text, which the
/// handler reads as left out, is refused.
pub(super) fn thread_series<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) if crate::cmd::threads::series_named(&s).is_some() => Ok(Some(s)),
        Value::String(s) => Err(D::Error::custom(whole(crate::cmd::threads::unknown_series(&s)))),
        _ => Err(D::Error::custom("must be a thread series' id or name")),
    }
}

fn thread_series_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The thread's series, by its key (iso_metric_coarse, iso_metric_fine, mj, unc, unf, unef, un_constant_pitch, uns, unj, npt, nptf, npsm, npsl, npsh, bspp_g, bspt_r, pg, acme, stub_acme, trapezoidal, square, buttress_metric, buttress_inch, whitworth_bsw, whitworth_bsf, ba, knuckle, sti_inch, sti_metric, camera_filter, custom) or the catalogue's name for it (`UNC`, `Whitworth BSW`, `ISO metric coarse (M)`, `Custom`); matching ignores case and surrounding spaces. Without a designation the face is sized from the series' catalogue sizes; with one, the designation must name a thread of the series. custom is a thread off the standards' lists, made from its designation alone (`Custom 10x1.5x60`, `Custom Tr20x2.5`): it lists no sizes, so it needs one. Blank text is the same as left out. Default: the series `designation` names, else iso_metric_coarse.",
        "type": ["string", "null"]
    })
}

/// A key Thread reads as true or false only, refusing anything else (`null` too) with the
/// handler's message.
fn thread_bool<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(format!("`{key}` must be a boolean")))),
    }
}

fn single_face_selection<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    thread_bool(d, "single_face_selection")
}

fn continuous_flanks<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    thread_bool(d, "continuous_flanks")
}

fn cone_tip<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    thread_bool(d, "cone_tip")
}

fn start_on_face<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    thread_bool(d, "start_on_face")
}

/// Thread's `to_bottom`: true or false, and `null` is left out, with the handler's message.
fn thread_to_bottom<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole("`to_bottom` must be a boolean"))),
    }
}

/// Thread's `starts`, a whole number from 1 to 8, with the handler's message. `null` is left out.
fn thread_starts<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_u64()
            .filter(|n| (1..=8).contains(n))
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| D::Error::custom(whole("`starts` must be a whole number from 1 to 8"))),
    }
}

/// Thread's `ease_out`, as `runout_param` reads it: a length (a number or an expression),
/// `"standard"` or `"short"`; 0 is none.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadRunoutParam(pub Value);

impl<'de> Deserialize<'de> for ThreadRunoutParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let ok = matches!(&v, Value::String(t) if t == "standard" || t == "short") || crate::params::expr(&json!({ "v": v }), "v").is_some();
        if ok { Ok(ThreadRunoutParam(v)) } else { Err(D::Error::custom(whole("`ease_out` must be a length, \"standard\" or \"short\""))) }
    }
}

impl JsonSchema for ThreadRunoutParam {
    fn schema_name() -> Cow<'static, str> {
        "ThreadRunout".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let length = generator.subschema_for::<LengthExpr>();
        json_schema!({
            "description": "Modelled threads: the inner end, away from where the thread starts, fades out over this length (it may be shorter than a turn), its section moving out of the material as it turns. standard is 2.5 pitches and short 1.25 pitches (ISO 3508). It lies past the full-form length, up to a shoulder's clearance; at a free end it lies inside the face. 0 or left out: the groove stops square, ending in its own profile. The start never fades: it runs off its free end, plain or chamfered (`tip`).",
            "anyOf": [{"type": "string", "enum": ["standard", "short"]}, length]
        })
    }
}

/// Thread's `up_to`: a point (`[x, y, z]` or `{x, y, z}`), or else a plane as
/// `features::plane_param` reads it, with its message.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadUpTo(pub Value);

impl<'de> Deserialize<'de> for ThreadUpTo {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if crate::params::vec3(&v).is_some() {
            return Ok(ThreadUpTo(v));
        }
        match super::types::plane_problem_named(&v, "plane") {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(ThreadUpTo(v)),
        }
    }
}

impl JsonSchema for ThreadUpTo {
    fn schema_name() -> Cow<'static, str> {
        "ThreadUpTo".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let plane = generator.subschema_for::<PlaneParam>();
        json_schema!({
            "description": "Where the thread ends: a point in mm, such as on a shoulder face (the thread runs to its place along the axis), or a plane (the thread runs to where the plane crosses the axis). Not with `length`.",
            "anyOf": [point, plane]
        })
    }
}

/// Put a cosmetic or modelled thread on cylindrical faces: a shaft's (external) or a hole's
/// (internal). Cosmetic: the model is unchanged and `model.threads` lists the thread. Modelled
/// (`modeled: true`): the face is set to the thread's own size first (a shaft's to its major
/// diameter, a hole's to its minor: the middle of the class's limits with a class, else the basic
/// size; a taper thread's shaft thinner than its pipe is set to the pipe and its hole wider than
/// its tap drill to the drill, so its crests follow its taper), so a 6.2 mm shaft threaded M6 is
/// an M6 shaft, and the thread's profile is cut into the body there. A face that can't be set to
/// the size is refused, saying why. Past a free end the groove runs out a pitch into the air (or through a
/// chamfer). At a shoulder, a head or a blind hole's bottom it stops with its section clear of it.
/// One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ThreadParams {
    #[serde(default)]
    pub face: Option<ThreadFacePoint>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ThreadFaces")]
    pub faces: Option<ThreadFaces>,
    /// True: the Thread came from a single face picked on its own, and keeps replacing that one
    /// face when it is edited. Needs exactly one entry in `faces`. Default: false.
    #[serde(default, deserialize_with = "single_face_selection", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub single_face_selection: Option<bool>,
    #[serde(default, deserialize_with = "thread_series")]
    #[schemars(schema_with = "thread_series_schema")]
    pub series: Option<String>,
    /// Gone: always refused, with a note. Give `series` instead: a series key such as
    /// `iso_metric_coarse` or `unc`, or the catalogue's name for one.
    #[serde(default)]
    pub form: Option<Value>,
    /// The thread's tolerance class: one the thread service gives the thread on the face's side (a
    /// shaft's `6g` or `2A`, a hole's `6H` or `2B`). A side whose standard gives it one tolerance
    /// with no class letter takes it as `internal` or `external` (a G or Rp hole: `internal`); a
    /// taper thread takes none. A modelled thread is made at the middle of its tolerances; a
    /// cosmetic one carries it for drawings.
    /// A class the designation writes after the size (`1/4-20 UNC-2A`) is its class too; given
    /// both, they must agree. Blank text is the same as left out. Needs `designation`.
    #[serde(default)]
    pub class: Option<String>,
    /// The size, as the thread service reads it, of any series, kept as given: metric "M8", "M8x1",
    /// a custom "M7x0.9", "M16xPh3P1.5" (lead 3, pitch 1.5), "M8x1-LH" (left-handed); Unified
    /// "1/4-20 UNC", "1/4-20 UNC-2A" (with its class), "#10-32 UNF"; Whitworth
    /// "1/4 BSW" (or "1/4-20 BSW"), "7/32 BSF", "2BA"; pipe "G 1/2", "R 1/2" (external taper),
    /// "Rc 1/2" (internal taper), "Rp 1/2" (internal parallel), "1/2-14 NPT", "Pg 9"; power
    /// "Tr20x4", "Tr40x14(P7)", "1/2-10 ACME", "1/2-10 Stub ACME", "S20x4", "2.5-8 BUTT"; the
    /// knuckle thread "Rd 40 x 1/6", cosmetic only (its round form is no polygon to cut); a custom
    /// thread off the standards' lists (series `custom`): `Custom <d>x<P>x<angle>` in mm and
    /// degrees for a V (ISO 68-1's V at 20 to 90°), or `Custom <symbol><d>x<P>` in mm for `Tr`
    /// (30°), `Acme` (29°), `S` (3°/30° buttress), `Butt` (7°/45° buttress) or `Square`, in any
    /// case: "Custom 10x1.5x60", "Custom Tr20x2.5". Blank text is the same as left out.
    /// Also accepts a text parameter name or a text expression, as in sketch.text
    /// (`size_name` or `'M' + number(size, 0)`). A designation the thread service reads takes
    /// precedence. The expression is saved and evaluated on every rebuild, including configuration
    /// changes; an unknown evaluated designation is refused with its evaluated text. Default: the size of the series
    /// that fits the face, from its catalogue sizes: a shaft the size whose major diameter is
    /// nearest, a hole the size whose major diameter it is (a 12 mm hole is M12), else the size
    /// whose drill is nearest; past the series' largest size, the sizes its family lists beyond it
    /// at their coarsest pitch, ISO 261's for ISO metric (a 100 mm shaft is M100x6); a face past
    /// every size is refused (a custom thread has none: it needs its designation).
    #[serde(default)]
    pub designation: Option<String>,
    /// How many grooves, each a turn's starts-th further round: the lead is starts times the
    /// pitch. A whole number from 1 to 8. A designation that gives the lead gives the starts.
    /// Default: 1.
    #[serde(default, deserialize_with = "thread_starts")]
    #[schemars(with = "Option<u32>", range(min = 1, max = 8))]
    pub starts: Option<u32>,
    #[serde(default, deserialize_with = "thread_hand")]
    #[schemars(schema_with = "thread_hand_schema")]
    pub hand: Option<String>,
    #[serde(default, deserialize_with = "thread_steep_flank")]
    #[schemars(schema_with = "thread_steep_flank_schema")]
    pub steep_flank: Option<String>,
    #[serde(default, deserialize_with = "thread_tip")]
    #[schemars(schema_with = "thread_tip_schema")]
    pub tip: Option<String>,
    /// A chamfered end's angle to the axis, on any thread, cosmetic or modelled: a shaft's tip, a
    /// hole's countersunk entry. Default: 45 deg. Only with `tip: start`, `end` or `both`.
    #[serde(default)]
    pub chamfer_angle: Option<AngleExpr>,
    /// A chamfered end's depth, radial: on a shaft from the major diameter, in a hole from the
    /// minor. Default for a metric shaft: down to the external minor diameter d3 = d - 1.226869 P
    /// (ISO 724), the largest ISO 4753 allows; for every other thread as far past its root in
    /// proportion to its depth (1.226869 / 1.082532 of it). Only with `tip: start`, `end` or `both`.
    #[serde(default)]
    pub chamfer_depth: Option<LengthExpr>,
    /// Gone: always refused, with a note. A thread's start runs off its free end, plain or
    /// chamfered (`tip: start`); fade the inner end with `ease_out`.
    #[serde(default)]
    pub ease_in: Option<Value>,
    #[serde(default)]
    pub ease_out: Option<ThreadRunoutParam>,
    #[serde(default, deserialize_with = "thread_extent")]
    #[schemars(schema_with = "thread_extent_schema")]
    pub extent: Option<String>,
    /// How far the thread runs, from where it starts (the end it starts at, or `offset` in from it).
    /// Not with `up_to`.
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// How far in from the end it starts at (`from`) the thread starts, leaving that much of the face
    /// plain; `length` and `up_to` are measured from there. 0 or more, shorter than the face; not
    /// with `tip: start` or a taper pipe thread. Default: 0, the thread starts at that end.
    #[serde(default)]
    pub offset: Option<LengthExpr>,
    #[serde(default)]
    pub up_to: Option<ThreadUpTo>,
    /// A point near the end of the face the thread starts at, in mm. Default: the face's only free
    /// end (the one with no material past it); else the end the `face` point lies within a third of
    /// the face of. A pick in the middle of a face whose ends are alike is refused.
    #[serde(default)]
    pub from: Option<ThreadFromPoint>,
    /// True: set the face to the thread's own size and cut the thread into the body there, the
    /// thread service's groove of its series, at the middle of the class with one (a knuckle thread
    /// is refused: its round form is no polygon). False: a cosmetic thread, which leaves the model
    /// as it is. Default: false.
    #[serde(default)]
    pub modeled: Option<bool>,
    /// A modelled thread's clearance, radial, in mm: its whole profile moved that far away from
    /// the material, so a printed bolt and nut fit. 0 or more, less than the thread's depth; not on
    /// a taper pipe thread. Default: 0, the thread's own size.
    #[serde(default)]
    pub clearance: Option<LengthExpr>,
    /// False keeps the older construction: half-turn faces, and the groove cut before the chamfer.
    /// Default: true.
    #[serde(default, deserialize_with = "continuous_flanks", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub continuous_flanks: Option<bool>,
    /// False keeps the ring older designs cut their chamfered ends with, and so their faces; true
    /// cuts them as a Chamfer of the threaded rim does. Default: true.
    #[serde(default, deserialize_with = "cone_tip", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub cone_tip: Option<bool>,
    /// False keeps the start older designs' modelled grooves have, on the world axes; true starts
    /// the groove on the side of a Cylinder or of an extruded sketch circle on the frame that
    /// cylinder was built on, round the axis on its y axis and along it at the end its axis starts
    /// from, so it turns with the part. Any other face, such as an imported one, keeps the start
    /// on the world axes. Default: true.
    #[serde(default, deserialize_with = "start_on_face", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub start_on_face: Option<bool>,
    /// A modelled internal thread only (`modeled: true`): at a blind hole's bottom the groove
    /// runs down to the bottom, its last turn trimmed at the bottom's plane, instead of stopping
    /// clear of it. A square end only: not with `ease_out`. Default: false.
    #[serde(default, deserialize_with = "thread_to_bottom")]
    #[schemars(with = "Option<bool>")]
    pub to_bottom: Option<bool>,
    /// True: an automatic size keeps the rule of designs saved before a hole was sized by its
    /// nominal diameter (a 12 mm hole is M14). Set on those threads, so they stay as they were when
    /// edited. Ignored with a `designation`. Default: false.
    #[serde(default)]
    pub old_auto_size: Option<bool>,
    // Not `FeatureCommon`: a thread makes no body, so `body_name` and `body_names` would do nothing.
    // `participants` stays because `timeline.redefine` passes a feature's own back.
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A
    /// thread finds its faces by their points (and the bodies `faces` names), whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
}

/// What `solid.thread` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ThreadFeatureResult {
    /// The new feature's id.
    pub feature: u64,
    /// The new feature's name.
    pub name: String,
    /// The cosmetic thread on the first face, if any, or `null` for a modelled thread (which is the
    /// body's groove, not an annotation). `model.threads` lists both kinds.
    pub thread: Option<super::inspect::ModelThread>,
    /// With `faces`: each face's cosmetic thread, in the order given (empty for a modelled thread).
    /// Left out with `face`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Vec<super::inspect::ModelThread>>,
    /// A warning from the evaluation, such as a groove that could not be run down to a shoulder.
    /// Left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `solid.mirror` returns.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum MirrorResult {
    /// With `features` or `bodies`: the Mirror feature.
    Feature(Box<FeatureResult>),
    /// With `components`: the mirrored occurrences.
    Components(MirrorComponentsResult),
}

/// What a feature command returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FeatureResult {
    /// The new feature's id.
    pub feature: u64,
    /// The new feature's name.
    pub name: String,
    /// Every body after the feature.
    pub bodies: Vec<String>,
    /// The bodies the feature made.
    pub created_bodies: Vec<String>,
    /// Bodies that were there before and now have other geometry.
    pub changed_bodies: Vec<String>,
    /// Bodies that are gone.
    pub removed_bodies: Vec<String>,
    /// A warning from the evaluation (a Boolean that needed a retry, a reference found again
    /// elsewhere), or `null`.
    pub warning: Option<String>,
    /// The component a feature made with `operation: new_component`. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// A join that split pieces into bodies of their own because they touch the others only along
    /// an edge or at a point (its `touching: separate`): what to tell the user, and the edit that
    /// makes them one body instead. Left out otherwise, also when the join kept pieces that touch
    /// nothing in one body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<FeatureNotice>,
    /// An informational message: a hole's start moved to the first face, or a cut or intersect
    /// split a body into pieces (each with its volume; the first keeps the body's name, #29302).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// How long the feature took to evaluate, in milliseconds; `null` when that is not known (its
    /// result was taken from a design file that keeps no times, and not evaluated since).
    pub ms: Option<f64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
    /// A new fillet's or chamfer's edge picks, in the order given: the edge each one took and
    /// how far the pick was from it. A pick farther off than a five-hundredth of its body's size
    /// (at least 0.001 mm) is also named in `warning`. Left out by every other feature.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<PickedEdge>,
    /// A boundary surface's sides with g1 or g2, `u` before `v`: how the surface meets the faces
    /// beside each. Left out by every other feature, and where no side has either.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<BoundarySide>,
    /// Why the feature fails to build, when it was kept in its failed state
    /// (`Session::set_keep_failed_features`, #34504). Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A fillet or chamfer made with `after` and `allow_errors: true`: the later features it
    /// broke; empty when it broke none. Left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<Vec<super::edit::BrokenFeature>>,
}

/// How one side of a boundary surface meets the faces beside it, measured on the surface as built.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoundarySide {
    /// The curve: `U1` is the first of `u`, `V2` the second of `v`.
    pub curve: String,
    /// The body its edges are on.
    pub body: String,
    /// The continuity asked for: g1 or g2.
    pub continuity: String,
    /// Each of the curve's edges, as `inspect.continuity` reports a seam at its default stations
    /// and tolerances: the largest gap, angle and curvature difference, each with its place in the
    /// world. Of an edge that runs on past the surface's corners, the part between them. `edge` is
    /// the edge's index in `body`, or with `operation: join` in the joined body, where one edge can
    /// be several seams.
    pub edges: Vec<super::surface_analysis::EdgeReport>,
    /// Edges left out of the measurement.
    pub skipped: usize,
    /// Edges that could not be measured.
    pub unmeasured: usize,
}

/// Where one edge pick of a fillet or chamfer landed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PickedEdge {
    /// The point picked.
    pub pick: [f64; 3],
    /// The body the edge is on.
    pub body: String,
    /// The edge's name (as `model.faces` names its faces); empty when it has none.
    pub edge: String,
    /// The edge's index in its body's edge order (as `body_topology` lists them).
    pub index: usize,
    /// The distance from the pick to the edge, in mm; `null` where none is measured (a seam).
    pub distance: Option<f64>,
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
