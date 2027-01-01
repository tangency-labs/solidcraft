//! Assembly dialogs: New Component, Joint, As-built Joint, Joint Origin, Rigid Group, Drive
//! Joints, Motion Link, Gear, Rack and Pinion, Screw, Cam (`dialogs_coupling`) and Interference. Joint origins are picked by hovering geometry: a face
//! snaps to its centre (or a round face to the centre of its nearer end), an edge to its middle
//! (a round edge to its centre), a vertex to itself; the snap shows as a glyph with its z axis
//! before the click. Joints and drives preview on the placed (world) model: the moving
//! component shows where it goes, and with Animate the joint plays its motion.

use crate::ui_kit::type_face::RichTextExt as _;
use cad_geom::det::DetMath;
use std::collections::{HashMap, HashSet};

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Control, Field};
use crate::ui_kit::BackingTooltipExt as _;
use cad_values::Vec3;
use egui::{Color32, Pos2, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::Session;
use solidcraft_engine::cmd::{automatic_joint_name, joint_name_for_kind};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::joints::{Constraint, Coupling, JointKind, JointOrigin, Size, Snap, XRef};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::geom::{Aabb3, Mesh};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::preview::{Built, Colors};
use crate::selection::{
    AXES, BODIES, CONSTRUCTION_POINTS, EDGES, FACES, ORIGIN, PLANAR_FACES, PLANES, POINTS, PROFILES, SelInput, SelectionExt as _, VERTICES,
    items as sel_items, point_value as pt, polyline_mid, same_item,
};
use solidcraft_theme::Tokens;

use crate::viewport::Proj;

pub(crate) const ALIGNMENTS: crate::selection::Accept = FACES | EDGES | AXES | PLANES;

mod markers;
#[path = "dialogs_trace.rs"]
mod trace;
pub use markers::{WorldFrames, joint_frames_world, origins_world, world_frames};
pub(crate) use trace::stop_text;
pub use trace::{TraceForm, picked_point};

/// Joint types in the order the Type box lists them (command names).
pub const TYPES: [&str; 13] = [
    "rigid",
    "revolute",
    "slider",
    "cylindrical",
    "pin_slot",
    "planar",
    "ball",
    "parallel",
    "perpendicular",
    "angle",
    "point_on_plane",
    "point_on_line",
    "line_on_plane",
];
const TYPE_LABELS: [&str; 13] = [
    "Rigid",
    "Revolute",
    "Slider",
    "Cylindrical",
    "Pin-slot",
    "Planar",
    "Ball",
    "Parallel",
    "Perpendicular",
    "Angle",
    "Point on plane",
    "Point on line",
    "Line on plane",
];
/// A joint type's label, as the Type box lists it ("Pin-slot", "Point on plane").
pub(crate) fn kind_label(kind: JointKind) -> &'static str {
    // The Browser also needs these labels, once per visible joint. Parse the command spellings once.
    static KINDS: std::sync::LazyLock<[Option<JointKind>; TYPES.len()]> = std::sync::LazyLock::new(|| TYPES.map(JointKind::parse));
    KINDS.iter().position(|k| *k == Some(kind)).and_then(|i| TYPE_LABELS.get(i)).copied().unwrap_or("")
}

/// What a joint type does, in the language of the UI. The id matches `TYPES`.
fn kind_body(name: &str) -> &'static str {
    match name {
        "rigid" => tr!("joint.kind.rigid"),
        "revolute" => tr!("joint.kind.revolute"),
        "slider" => tr!("joint.kind.slider"),
        "cylindrical" => tr!("joint.kind.cylindrical"),
        "pin_slot" => tr!("joint.kind.pin_slot"),
        "planar" => tr!("joint.kind.planar"),
        "ball" => tr!("joint.kind.ball"),
        "parallel" => tr!("joint.kind.parallel"),
        "perpendicular" => tr!("joint.kind.perpendicular"),
        "angle" => tr!("joint.kind.angle"),
        "point_on_plane" => tr!("joint.kind.point_on_plane"),
        "point_on_line" => tr!("joint.kind.point_on_line"),
        "line_on_plane" => tr!("joint.kind.line_on_plane"),
        _ => "",
    }
}

/// The joint menu and viewport use the same normalized pictograms.
fn kind_icons(host: &mut impl ToolBody, selected: &mut usize) {
    let choices = TYPES
        .iter()
        .zip(TYPE_LABELS)
        .filter_map(|(name, label)| {
            let symbol = crate::joint_symbols::symbol(JointKind::parse(name)?);
            let label = solidcraft_ui_text::tr_label(label);
            Some(solidcraft_ui_intent::form::SymbolOption {
                key: format!("joint-kind:{name}"),
                label: label.to_owned(),
                help: format!("{label}\n{}", kind_body(name)),
                lines: symbol.lines,
                dots: symbol.dots,
            })
        })
        .collect();
    host.show([Field::control("joint_symbols", Control::SymbolChoices { label: "Type", choices, selected })]);
}

/// A joint as the joint lists name it: its name, and its type in the user's language.
pub(crate) fn joint_choice(name: &str, kind: JointKind) -> String {
    format!("{name} ({})", solidcraft_ui_text::tr_label(kind_label(kind)))
}

/// What a joint origin input accepts: snaps on faces, edges and vertices, the world origin, a
/// sketch point (so a joint can be placed on the design origin or a hole centre, like Fusion's),
/// and the design's planes, axes and construction points.
pub const SNAPS: crate::selection::Accept =
    FACES | EDGES | VERTICES | ORIGIN | POINTS | PLANES | AXES | CONSTRUCTION_POINTS | crate::selection::SNAP_POINTS;
/// Commands whose effect is where occurrences sit (previewed on the placed model).
const MOVES: &[&str] = &[
    "joint.create",
    "joint.as_built",
    "joint.drive",
    "joint.edit",
    "joint.limits",
    "joint.dynamics",
    "joint.rigid_group",
    "joint.gear",
    "joint.rack_pinion",
    "joint.screw",
    "joint.cam",
    "assembly.constraint.create",
    "assembly.constraint.edit",
    "occurrence.align",
    "occurrence.move",
    "scan.align",
    "parts.insert",
    "parts.fastener",
];

#[derive(Clone, Debug)]
pub enum Asm {
    FromBodies {
        /// The features and sketches that built each body go into its component too (#37135).
        history: bool,
    },
    NewComponent {
        name: String,
        activate: bool,
    },
    Joint(Box<JointForm>),
    JointOrigin {
        /// Robot exports write it as a frame of its own.
        frame: bool,
        name: String,
        /// Between Two Faces mode: two planar faces and an optional snap projected onto their midplane (#22615).
        between_faces: bool,
        hover: Hover,
    },
    /// `whole_components`: each component picked whole, as As-Built keeps them (#23189).
    RigidGroup {
        whole_components: Vec<WholeComponent>,
    },
    /// `focus`: the first value takes the keyboard (its text selected) on the next frame.
    Drive {
        joint: usize,
        values: Vec<String>,
        drafts: std::collections::BTreeMap<u64, Vec<String>>,
        focus: bool,
    },
    MotionLink {
        a: usize,
        b: usize,
        ia: usize,
        ib: usize,
        ratio: String,
        offset: String,
        /// Ratio and offset are defined by the ordered driving/driven joint values.
        drafts: std::collections::BTreeMap<[(u64, usize); 2], (String, String)>,
        /// Editing motion link this instead of adding a new one (#6825).
        editing: Option<usize>,
    },
    Coupling(Box<crate::dialogs_coupling::CouplingForm>),
    Cam(Box<crate::dialogs_coupling::cam::CamForm>),
    Constrain(Box<crate::dialogs_constrain::ConstrainForm>),
    Interference {
        result: Option<Value>,
        overlaps: Vec<Mesh>,
        of: Vec<Sel>,
        /// Pairs closer than this (mm, as typed) are listed too.
        clearance: String,
        /// Compute's check under way (its reply lands here).
        check: Option<Check>,
        /// The listed pair selected to decide on (#32248, #39281), and why, as typed.
        decide: crate::dialogs_clash::Decide,
        /// The design the result is for: a result for a design since changed (undo, a script)
        /// is dropped, so its Accept and Unmark never act on pairs it no longer lists.
        design: Design,
    },
    /// Socket Reach (#21884): a socket's space about a picked circular edge, and the parts in it.
    SocketReach {
        /// The socket's outside diameter and the length checked, as typed.
        diameter: String,
        length: String,
        /// From the other side of the edge.
        flip: bool,
        result: Option<Value>,
        /// The socket's space, then the part of each blocking body in it, in world placement.
        shown: Vec<Mesh>,
        /// The picks the result is for.
        of: Vec<Sel>,
        /// The design the result is for.
        design: Design,
        /// The diameter, length and flip the result, or the check under way, is for.
        asked: (String, String, bool),
        check: Option<Check>,
    },
    /// Motion Trace: a picked point's path, previewed; OK keeps it as a 3D sketch spline.
    Trace(Box<TraceForm>),
}

/// The design a check's result is for: the document, and the model's revision, since a move not
/// yet captured, and putting it back, move parts while the document stays as it was.
pub type Design = (std::sync::Weak<solidcraft_engine::doc::Document>, u64);

fn design_now(app: &SolveApp) -> Design {
    (std::sync::Arc::downgrade(&app.session.doc), app.session.model_revision())
}

/// Whether `design` is still the one on show.
fn still_shown((doc, revision): &Design, app: &SolveApp) -> bool {
    *revision == app.session.model_revision() && doc.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, &app.session.doc))
}

/// Interference's check off the window thread: where it leaves its reply (the check's and the
/// shared volumes' meshes), the design and the picks it checked, and when it started.
#[derive(Clone, Debug)]
pub struct Check {
    reply: std::sync::Arc<std::sync::Mutex<Option<(Value, Vec<Mesh>)>>>,
    design: Design,
    of: Vec<Sel>,
    started: f64,
    /// The clearance it checks with (mm).
    clearance: f64,
}

/// The snap under the cursor, remembered for the selection it was found for.
pub type Hover = Option<(Sel, Option<SnapPt>)>;

/// A search off the window thread: where it leaves its reply, and what it searched.
#[derive(Clone, Debug)]
pub struct Search {
    reply: std::sync::Arc<std::sync::Mutex<Option<Result<Value, String>>>>,
    searched: Searched,
}

/// The design and the joint (the commands OK would run for it) a search was for.
#[derive(Clone, Debug)]
pub struct Searched {
    design: std::sync::Weak<solidcraft_engine::doc::Document>,
    joint: Vec<(String, Value)>,
}

impl Searched {
    fn now(app: &SolveApp, f: &JointForm, inputs: &[SelInput]) -> Result<Searched, String> {
        Ok(Searched { design: std::sync::Arc::downgrade(&app.session.doc), joint: edit_commands(app, f, inputs)? })
    }

    /// Whether the design and the dialog's joint are still the ones searched.
    fn current(&self, app: &SolveApp, f: &JointForm, inputs: &[SelInput]) -> bool {
        self.design.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, &app.session.doc))
            && edit_commands(app, f, inputs).is_ok_and(|now| now == self.joint)
    }
}

/// As-built, Rigid Group: a component picked whole, by its Browser row or selected when the dialog opened.
#[derive(Clone, Debug, PartialEq)]
pub struct WholeComponent {
    /// The placement that was picked: the occurrence ids from the root.
    pub path: Vec<u64>,
    /// Its bodies, those of its sub-components included.
    pub bodies: Vec<String>,
    /// The bodies the pick put into Components (not those already there): a second click on its
    /// row takes out only these (#30313).
    pub added: Vec<String>,
}

/// The Joint and As-built Joint dialogs.
#[derive(Clone, Debug)]
pub struct JointForm {
    pub name: String,
    /// The automatic name Edit Joint put in the field for the type picked. While the field still
    /// shows it, OK leaves the name to `joint.edit`, which takes one no joint has by then.
    kind_name: Option<String>,
    pub as_built: bool,
    /// Editing this joint, including its primary origins, secondary alignment and limits.
    pub editing: Option<u64>,
    pub kind: usize,
    /// Edit Joint: the sides as the dialog opened on them. A side still that pick is not sent,
    /// so it keeps its origin exactly.
    pub sides: [Option<Sel>; 2],
    /// Between Two Faces mode per primary UI row (0: Component 1, 1: Component 2). Default false (#22615).
    pub between_faces: [bool; 2],
    /// Edit Joint: loaded Between Two Faces picks `[face1, face2, snap]` per backend side.
    pub between_sides: [Option<[Option<Sel>; 3]>; 2],
    /// Flip B relative to the mate (faces apart instead of together).
    pub flip: bool,
    /// A revolute joint turns B the other way for the same value (#33564).
    pub reverse: bool,
    /// Edit Joint: derive flip, offsets and angle to keep both occurrences in their current world poses.
    pub keep_in_place: bool,
    pub angle: String,
    /// Edit Joint: the angle as the dialog opened on it. Sent only when changed, so a side moved
    /// without it turns B as joint.create would.
    pub angle_shown: String,
    /// Offset X, Y (along world axes, #23822) and Z (along the joint's z), as typed.
    pub offset: [String; 3],
    /// Edit Joint: Offset X and Y as the dialog opened on them; `None` when side A's frame could
    /// not be found, so they show (and are sent) as the joint keeps them.
    pub offset_shown: Option<[String; 2]>,
    /// Per joint value: limited, minimum, maximum.
    pub limits: Vec<(bool, String, String)>,
    /// Per-type limits and dynamics retain their angular or linear meaning across switches.
    value_drafts: std::collections::BTreeMap<usize, JointValueDraft>,
    /// Find Limits: the search under way (`joint.find_limits`'s reply lands here).
    pub search: Option<Search>,
    /// What Find Limits found for each value (a line under its rows).
    pub found: Vec<String>,
    /// What the last search said about them all: parts already in each other, or why it failed.
    pub found_note: Option<String>,
    /// The design and the joint (as the dialog had it) the found limits are for.
    pub searched: Option<Searched>,
    /// Edit Joint: open Position on the first frame so X/Y/Z are visible (#18791).
    /// The section remains collapsible and its ordinary toggle state is unchanged.
    pub show_position: bool,
    /// Edit Joint Limits: open the Limits section when the dialog first draws.
    pub show_limits: bool,
    /// First frame of this opening, independent of other dialogs and their notes.
    pub limits_first_frame: Option<u64>,
    /// Per joint value: effort, velocity, damping, friction, as typed (empty: not set). Shown
    /// when editing: a joint being created has no id to set them on yet.
    pub dynamics: Vec<[String; 4]>,
    pub animate: bool,
    /// Animation phase, 0…1.
    pub phase: f64,
    pub hover: Hover,
    /// Temporary hover mode in this dialog's Options section.
    preview_alignment_on_hover: bool,
    /// A new joint that moves a part captures the move at once (#26617): `joint.create`'s `capture`.
    pub capture_position: bool,
    /// Saved secondary references while editing; picked replacements live in the inputs.
    pub alignment: [Option<Value>; 2],
    pub reverse_alignment: [bool; 2],
    /// UI row -> backend A/B side. References and inversion remain backend-indexed.
    pub alignment_order: [usize; 2],
    pub alignment_order_ready: bool,
    pub alignment_origin_problem: Option<&'static str>,
    pub alignment_origins: Option<[u64; 2]>,
    pub alignment_revision: u64,
    /// Primary-origin resolution is reused until the authored picks or source revision change.
    alignment_primary_key: Option<u64>,
    alignment_primary_cache: [Option<JointOrigin>; 2],
    /// Edit Joint, per side: why the joint's own origin can't be found, and what to pick again
    /// for it (#32614). Worked out again when the picks, the alignments or the design change.
    lost_sides: [LostSide; 2],
    lost_sides_key: Option<u64>,
    /// Backend A/B -> primary UI row, captured when this creation dialog opens.
    pub primary_order: [usize; 2],
    /// Whether to match planar or round faces in this joint.
    match_faces: bool,
    /// Whether to animate placement in this joint's preview.
    pub(crate) animate_placement: bool,
    /// The type the dialog had before two matching faces were picked.
    before_face_match: Option<usize>,
    /// As-built: each component picked whole (its Browser row, or the component selected when
    /// the dialog opened). Its bodies are one side, not parts to separate; a record goes once any
    /// of its bodies leaves Components.
    pub whole_components: Vec<WholeComponent>,
    /// Edit Joint on a joint that a flexible subassembly has from its linked design: the commands
    /// OK had when the window opened. That design keeps the joint's settings, so they are refused
    /// here; while they are still the same nothing was changed, and none is sent (#45568). `None`
    /// for any other joint.
    linked_as_opened: Option<Vec<(String, Value)>>,
}

/// See [`JointForm::lost_sides`]. Both `None` for a side that is found.
#[derive(Clone, Debug, Default)]
struct LostSide {
    saved: Option<String>,
    now: Option<(LostPick, String)>,
}

/// What of a lost side is to be picked again.
#[derive(Clone, Copy, Debug)]
enum LostPick {
    /// The side's own reference, the Component row.
    Component,
    /// The side's alignment, in this of the two Alignment rows.
    Alignment(usize),
}

#[derive(Clone, Debug, Default)]
struct JointValueDraft {
    limits: Vec<(bool, String, String)>,
    dynamics: Vec<[String; 4]>,
}

impl JointForm {
    fn new(as_built: bool, doc: &solidcraft_engine::doc::Document) -> JointForm {
        JointForm {
            name: String::new(),
            kind_name: None,
            as_built,
            editing: None,
            kind: 0,
            sides: [None, None],
            between_faces: [false, false],
            between_sides: [None, None],
            flip: false,
            reverse: false,
            keep_in_place: false,
            angle: "0 deg".into(),
            angle_shown: "0 deg".into(),
            offset: std::array::from_fn(|_| crate::length_input::default(doc, "0")),
            offset_shown: None,
            limits: Vec::new(),
            value_drafts: Default::default(),
            search: None,
            found: Vec::new(),
            found_note: None,
            searched: None,
            show_position: false,
            show_limits: false,
            limits_first_frame: None,
            dynamics: Vec::new(),
            animate: false,
            phase: 0.0,
            hover: None,
            preview_alignment_on_hover: true,
            capture_position: true,
            alignment: [None, None],
            reverse_alignment: [false; 2],
            alignment_order: [0, 1],
            alignment_order_ready: false,
            alignment_origin_problem: None,
            alignment_origins: None,
            alignment_revision: 0,
            alignment_primary_key: None,
            alignment_primary_cache: [None, None],
            lost_sides: Default::default(),
            lost_sides_key: None,
            primary_order: [0, 1],
            match_faces: false,
            animate_placement: false,
            before_face_match: None,
            whole_components: Vec::new(),
            linked_as_opened: None,
        }
    }

    /// Apply made this joint and the window stays open for the next one (#42511): the type, how the
    /// parts are picked and the Options stay. The name, Flip, the alignments, the position, the
    /// limits and what was found for them belong to the pair of parts just joined.
    pub(crate) fn start_next(&mut self, doc: &solidcraft_engine::doc::Document) {
        let mut next = JointForm {
            kind: self.kind,
            between_faces: self.between_faces,
            preview_alignment_on_hover: self.preview_alignment_on_hover,
            capture_position: self.capture_position,
            primary_order: self.primary_order,
            ..JointForm::new(self.as_built, doc)
        };
        next.fit_limits(doc);
        *self = next;
    }

    fn select_kind(&mut self, kind: usize, doc: &solidcraft_engine::doc::Document) {
        if self.kind == kind {
            return;
        }
        (self.search, self.found_note, self.searched) = (None, None, None);
        self.found.clear();
        let (old, old_index) = (self.joint_kind(), self.kind);
        let new = TYPES.get(kind).and_then(|t| JointKind::parse(t)).unwrap_or(old);
        self.follow_kind_name(new, doc);
        let draft = JointValueDraft { limits: std::mem::take(&mut self.limits), dynamics: std::mem::take(&mut self.dynamics) };
        let saved = self.value_drafts.remove(&kind).unwrap_or_default();
        self.limits = saved.limits;
        self.dynamics = saved.dynamics;
        self.kind = kind;
        self.fit_limits(doc);
        // A value both types have under the same name (a Revolute's and a Cylindrical's angle, a
        // Slider's and a Cylindrical's distance) means the same thing in both: the limits and
        // dynamics typed for it stay (owner, 2026-12-17). An angle never becomes a length.
        for (i, name) in self.joint_kind().dofs().iter().enumerate() {
            let Some(from) = old.dofs().iter().position(|n| n == name) else { continue };
            if let Some(row) = draft.limits.get(from).filter(|row| row.0) {
                self.limits[i] = row.clone();
            }
            if let Some(row) = draft.dynamics.get(from).filter(|row| row.iter().any(|v| !v.trim().is_empty())) {
                self.dynamics[i] = row.clone();
            }
        }
        self.value_drafts.insert(old_index, draft);
    }

    /// Edit Joint's Name field follows the type while it shows the name the joint has, or got from
    /// a type picked here: back at the joint's own type it is the joint's own name again. A name
    /// typed in the field, or one the user gave the joint before, stays (#36080).
    fn follow_kind_name(&mut self, to: JointKind, doc: &solidcraft_engine::doc::Document) {
        let Some(joint) = self.editing.and_then(|id| doc.joint(id)) else { return };
        if self.name == joint.name || self.shows_kind_name() {
            self.kind_name = joint_name_for_kind(doc, joint, to);
            self.name = self.kind_name.clone().unwrap_or_else(|| joint.name.clone());
        }
    }

    fn shows_kind_name(&self) -> bool {
        self.kind_name.as_deref() == Some(self.name.trim())
    }

    /// The name OK gives the joint while the Name field is empty.
    fn unnamed(&self, doc: &solidcraft_engine::doc::Document) -> String {
        match self.editing.and_then(|id| doc.joint(id)) {
            Some(joint) => joint_name_for_kind(doc, joint, self.joint_kind()).unwrap_or_else(|| joint.name.clone()),
            None => automatic_joint_name(doc, self.joint_kind()),
        }
    }

    pub(crate) fn length_fields(&mut self) -> Vec<&mut String> {
        let kind = self.joint_kind();
        let mut fields: Vec<_> = self.offset.iter_mut().collect();
        for (kind, limits) in std::iter::once((kind, &mut self.limits))
            .chain(self.value_drafts.iter_mut().filter_map(|(index, draft)| Some((JointKind::parse(TYPES.get(*index)?)?, &mut draft.limits))))
        {
            for (i, (_, lo, hi)) in limits.iter_mut().enumerate() {
                if !kind.is_angle(i) {
                    fields.extend([lo, hi]);
                }
            }
        }
        fields
    }
    pub(crate) fn joint_kind(&self) -> JointKind {
        TYPES.get(self.kind).and_then(|t| JointKind::parse(t)).unwrap_or(JointKind::Rigid)
    }

    fn matched_face_kind(&self, app: &SolveApp, inputs: &[SelInput]) -> Option<JointKind> {
        if !self.match_faces
            || self.editing.is_some()
            || self.as_built
            || self.between_faces != [false; 2]
            || inputs.iter().skip(self.alignment_base()).any(|input| !input.items.is_empty())
        {
            return None;
        }
        let kind = |row| {
            let input: &SelInput = inputs.get(row)?;
            let snap = snap_in(app, input, input.items.first()?)?;
            match snap.kind {
                SnapKind::FaceCenter if snap.param.get("face").is_some() => Some(JointKind::Planar),
                SnapKind::CircleCenter if snap.param.get("circle").is_some() => Some(JointKind::Cylindrical),
                _ => None,
            }
        };
        let first = kind(0)?;
        let second = kind(1)?;
        if first == second {
            return Some(first);
        }
        let round_row = usize::from(first == JointKind::Planar);
        let Sel::Face { body, index, .. } = inputs.get(round_row)?.items.first()? else { return None };
        let state = crate::open_meshing::session_world(&app.session);
        let body = state.body(body)?;
        solidcraft_engine::kernel::cylinder_face(&body.body, *index).map(|_| JointKind::LineOnPlane)
    }

    fn side_start(&self, row: usize) -> usize {
        if row == 0 { 0 } else { self.side_len(0) }
    }

    fn side_len(&self, row: usize) -> usize {
        if self.between_faces[row] { 3 } else { 1 }
    }

    pub(crate) fn alignment_base(&self) -> usize {
        self.side_len(0) + self.side_len(1)
    }

    /// Whether a required primary pick (Component 1 / Component 2, or both faces in Between Two
    /// Faces mode) is still missing. While a required side is missing, no value field (such as
    /// Angle) takes keyboard focus (#35034).
    pub(crate) fn awaits_required_pick(&self, inputs: &[SelInput]) -> bool {
        if self.as_built {
            return false;
        }
        (0..2).any(|row| {
            let start = self.side_start(row);
            if self.between_faces[row] {
                sel_items(inputs, start).is_empty() || sel_items(inputs, start + 1).is_empty()
            } else {
                sel_items(inputs, start).is_empty()
            }
        })
    }

    /// Assembly constraints keep their reference geometry until converted to a plain joint.
    fn lateral_offsets(&self, doc: &solidcraft_engine::doc::Document) -> bool {
        self.editing
            .and_then(|id| doc.assembly.joints.iter().find(|j| j.id == id))
            .is_none_or(|j| j.constraint.is_none() || j.kind != self.joint_kind())
    }

    /// Limits rows sized to the joint's values.
    fn fit_limits(&mut self, doc: &solidcraft_engine::doc::Document) {
        let k = self.joint_kind();
        let n = k.dofs().len();
        while self.limits.len() < n {
            let i = self.limits.len();
            self.limits.push(if k.is_angle(i) {
                (false, "-90 deg".into(), "90 deg".into())
            } else {
                (false, crate::length_input::in_design_unit(doc, "0"), crate::length_input::in_design_unit(doc, "20"))
            });
        }
        self.limits.truncate(n);
        self.dynamics.resize_with(n, Default::default);
    }
}

impl Asm {
    pub fn title(&self) -> &'static str {
        match self {
            Asm::FromBodies { .. } => "cmd.component_from_bodies",
            Asm::NewComponent { .. } => "NEW COMPONENT",
            Asm::Joint(j) if j.editing.is_some() => "EDIT JOINT",
            Asm::Joint(j) if j.as_built => "AS-BUILT JOINT",
            Asm::Joint(_) => "JOINT",
            Asm::JointOrigin { .. } => "JOINT ORIGIN",
            Asm::RigidGroup { .. } => "RIGID GROUP",
            Asm::Drive { .. } => "DRIVE JOINTS",
            Asm::MotionLink { .. } => "MOTION LINK",
            Asm::Coupling(f) => match f.command {
                "joint.gear" => "GEAR",
                "joint.rack_pinion" => "RACK AND PINION",
                _ => "SCREW",
            },
            Asm::Cam(_) => "CAM",
            Asm::Constrain(_) => "CONSTRAIN",
            Asm::Interference { .. } => "INTERFERENCE",
            Asm::SocketReach { .. } => "SOCKET REACH",
            Asm::Trace(_) => "MOTION TRACE",
        }
    }

    pub fn previews(&self) -> bool {
        matches!(self, Asm::Joint(_) | Asm::Drive { .. } | Asm::RigidGroup { .. } | Asm::Coupling(_) | Asm::Cam(_) | Asm::Constrain(_))
    }
}

/// The dialog for an assembly command: its state and selection inputs.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let s = &app.session;
    let (asm, inputs) = match id {
        "component.from_bodies" => (Asm::FromBodies { history: false }, vec![SelInput::new("Bodies", crate::selection::BODY_OR_FEATURE, true)]),
        "component.create" => (
            Asm::NewComponent { name: String::new(), activate: true },
            vec![SelInput::new("Bodies (optional)", crate::selection::BODY_OR_FEATURE, true)],
        ),
        "joint.create" => {
            let mut form = JointForm::new(false, &app.session.doc);
            form.match_faces = app.joint_match_faces;
            let moving_first = app.preferences.joint_moving_first;
            if moving_first {
                form.primary_order = [1, 0];
            }
            (
                Asm::Joint(Box::new(form)),
                vec![
                    SelInput::new("Component 1", SNAPS, false),
                    SelInput::new("Component 2", SNAPS, false),
                    SelInput::new("dialog.alignment_1_optional", ALIGNMENTS, false),
                    SelInput::new("dialog.alignment_2_optional", ALIGNMENTS, false),
                ],
            )
        }
        "joint.as_built" => (
            Asm::Joint(Box::new(JointForm::new(true, &app.session.doc))),
            vec![SelInput::new("Components", BODIES, true), SelInput::new("Position", SNAPS, false)],
        ),
        "joint.origin" => {
            (Asm::JointOrigin { name: String::new(), frame: false, between_faces: false, hover: None }, vec![SelInput::new("Snap", SNAPS, false)])
        }
        "joint.rigid_group" => (Asm::RigidGroup { whole_components: Vec::new() }, vec![SelInput::new("Components", BODIES, true)]),
        "joint.drive" => {
            let joint = picked_drive_joint(app);
            (Asm::Drive { joint, values: current_values(s, joint), focus: true, drafts: Default::default() }, vec![])
        }
        "motion.trace" => (Asm::Trace(Box::new(trace::form(s, picked_joint(app, false)))), vec![SelInput::new("Point", SNAPS, false)]),
        "joint.motion_link" => {
            let moving = movable(s);
            let a = moving.first().copied().unwrap_or_default();
            let b = moving.get(1).copied().unwrap_or(a);
            (Asm::MotionLink { drafts: Default::default(), a, b, ia: 0, ib: 0, ratio: "1".into(), offset: "0".into(), editing: None }, vec![])
        }
        "joint.gear" | "joint.rack_pinion" | "joint.screw" => crate::dialogs_coupling::start(app, id)?,
        "joint.cam" => crate::dialogs_coupling::cam::start(app),
        "assembly.constraint.create" => crate::dialogs_constrain::start(app)?,
        "inspect.interference" => (
            Asm::Interference {
                result: None,
                overlaps: Vec::new(),
                of: Vec::new(),
                clearance: crate::dialogs_clash::first_clearance(&s.doc),
                check: None,
                decide: Default::default(),
                design: Default::default(),
            },
            vec![SelInput::new("Bodies (all if none)", crate::selection::BODY_OR_FEATURE, true)],
        ),
        "inspect.socket_reach" => (
            Asm::SocketReach {
                diameter: crate::length_input::model(&s.doc, 19.0),
                length: crate::length_input::model(&s.doc, 30.0),
                flip: false,
                result: None,
                shown: Vec::new(),
                of: Vec::new(),
                design: Default::default(),
                asked: Default::default(),
                check: None,
            },
            vec![SelInput::new("Circular edge", EDGES, false), SelInput::new("Bodies to ignore", BODIES, true)],
        ),
        _ => return None,
    };
    Some((Kind::Assembly(asm), inputs))
}

/// What an open dialog starts on when the control channel's `ui.start` passes `params`. Drive
/// Joints takes `joint` (id or name) and `values` (numbers: degrees or millimetres; text: an
/// expression), as `joint.drive` does. Nothing is driven until OK.
pub fn preset(s: &Session, k: &mut Asm, p: &Value) -> Result<(), String> {
    let Asm::Drive { joint, values, .. } = k else { return Err(format!("{} takes no params yet", k.title())) };
    let o = p.as_object().ok_or("`params` must be an object")?;
    if let Some(key) = o.keys().find(|k| !matches!(k.as_str(), "joint" | "values")) {
        return Err(format!("unknown param `{key}` (Drive Joints takes joint, values)"));
    }
    if let Some(v) = o.get("joint") {
        let key = match v {
            Value::Number(n) => n.to_string(),
            Value::String(x) => x.clone(),
            _ => return Err("`joint` must be an id or a name".into()),
        };
        let i = s.doc.assembly.joints.iter().position(|j| j.id.to_string() == key || j.name == key).ok_or_else(|| format!("no joint `{key}`"))?;
        let j = &s.doc.assembly.joints[i];
        if j.kind == JointKind::Rigid {
            return Err(format!("joint `{key}` is rigid: it has nothing to drive"));
        }
        if !drivable(s).contains(&i) {
            return Err(if j.suppressed {
                format!("joint `{key}` is suppressed: it has nothing to drive")
            } else {
                format!("joint `{key}` is fully constrained: it has nothing to drive")
            });
        }
        *joint = i;
        *values = current_values(s, i);
    }
    if let Some(v) = o.get("values") {
        let j = s.doc.assembly.joints.get(*joint).ok_or("no joint that moves yet")?;
        let list = v.as_array().ok_or("`values` must be a list")?;
        if list.len() > values.len() {
            return Err(format!("`{}` takes {} value(s)", j.name, values.len()));
        }
        for (i, (slot, v)) in values.iter_mut().zip(list).enumerate() {
            *slot = match v {
                Value::Number(n) => {
                    let x = n.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9).ok_or("values must be finite numbers")?;
                    num(x, if j.kind.is_angle(i) { "deg" } else { "mm" })
                }
                Value::String(t) if t.len() <= 1000 => t.clone(),
                _ => return Err("values must be numbers or expressions".into()),
            };
        }
    }
    Ok(())
}

/// The joint picked in the browser, else the first that moves (an index into the design's
/// joints). With `rigid`, a picked rigid joint comes before the first that moves: Drive Joints
/// opened on one says why it can't drive it (#6981).
fn picked_joint(app: &SolveApp, rigid: bool) -> usize {
    let s = &app.session;
    let list = movable(s);
    let picked: Vec<usize> = app.tree.picked_joints.iter().filter_map(|id| s.doc.assembly.joints.iter().position(|j| j.id == *id)).collect();
    let moving = picked.iter().copied().find(|i| list.contains(i));
    moving.or(picked.first().copied().filter(|_| rigid)).or(list.first().copied()).unwrap_or(0)
}

/// Indices (into the design's joints) of joints that move (not rigid).
fn movable(s: &Session) -> Vec<usize> {
    s.doc.assembly.joints.iter().enumerate().filter(|(_, j)| j.kind != JointKind::Rigid).map(|(i, _)| i).collect()
}

/// Indices (into the design's joints) of joints that can move in Drive Joints.
fn drivable(s: &Session) -> Vec<usize> {
    let ok = crate::joint_symbols::drivable(s);
    s.doc.assembly.joints.iter().enumerate().filter(|(_, j)| ok.contains(&j.id)).map(|(i, _)| i).collect()
}

/// The joint Drive Joints opens on: a picked drivable joint, else any picked joint (so opening
/// Drive Joints on a rigid, suppressed or 0-DOF joint explains why it cannot be driven), else
/// the first drivable joint. When nothing is drivable and nothing is picked, returns `0` for
/// empty / single-joint / all-rigid designs (#6981) or `joints.len()` when multiple joints are
/// all constrained so no arbitrary joint is blamed.
fn picked_drive_joint(app: &SolveApp) -> usize {
    let s = &app.session;
    let list = drivable(s);
    let picked: Vec<usize> = app.tree.picked_joints.iter().filter_map(|id| s.doc.assembly.joints.iter().position(|j| j.id == *id)).collect();
    picked.iter().copied().find(|i| list.contains(i)).or_else(|| picked.first().copied()).or_else(|| list.first().copied()).unwrap_or_else(|| {
        if s.doc.assembly.joints.len() <= 1 || s.doc.assembly.joints.iter().all(|j| j.kind == JointKind::Rigid) {
            0
        } else {
            s.doc.assembly.joints.len()
        }
    })
}

fn drive_empty_message(s: &Session) -> &'static str {
    if s.doc.assembly.joints.iter().any(|j| j.kind != JointKind::Rigid && !j.suppressed) {
        tr!("drive.all_constrained")
    } else {
        solidcraft_ui_text::tr_label("no joint that moves yet")
    }
}

fn drive_blocked_message(j: &solidcraft_engine::doc::joints::Joint) -> String {
    if j.kind == JointKind::Rigid {
        tr!("drive.rigid", joint = j.name.as_str())
    } else if j.suppressed {
        tr!("drive.suppressed", joint = j.name.as_str())
    } else {
        tr!("drive.fully_constrained", joint = j.name.as_str())
    }
}

/// A joint's values as the Drive dialog shows them (degrees, millimetres).
fn current_values(s: &Session, index: usize) -> Vec<String> {
    let Some(j) = s.doc.assembly.joints.get(index) else { return Vec::new() };
    (0..j.kind.dofs().len())
        .map(|i| {
            let v = j.values.get(i).copied().unwrap_or(0.0);
            if j.kind.is_angle(i) { num(v.to_degrees(), "deg") } else { crate::length_input::model(&s.doc, v) }
        })
        .collect()
}

/// A value with its unit, without trailing zeros ("12 mm", "37.5 deg").
pub(crate) fn num(v: f64, unit: &str) -> String {
    format!("{} {unit}", crate::dialogs_coupling::trim(v))
}

/// The two side inputs of the Joint dialog (Joint and Edit Joint): the picks of each origin.
fn between_faces_param(app: &SolveApp, inputs: &[SelInput], start: usize) -> Result<Value, String> {
    let text = |id: &str| solidcraft_ui_text::tr_by_id(id).to_string();
    let a = inputs.get(start).and_then(|i| i.items.first()).ok_or_else(|| text("joint_origin.pick_faces"))?;
    let b = inputs.get(start + 1).and_then(|i| i.items.first()).ok_or_else(|| text("joint_origin.pick_faces"))?;
    let face = |sel: &Sel| {
        let snap = picked_snap(app, sel).ok_or_else(|| text("constrain.center_walls"))?;
        snap.param.get("face").is_some().then_some(snap.param).ok_or_else(|| text("constrain.center_walls"))
    };
    let (a_param, b_param) = (face(a)?, face(b)?);
    if a_param.get("path") != b_param.get("path") || a_param.get("occurrence") != b_param.get("occurrence") {
        return Err(text("constrain.center_two_walls"));
    }
    if same_item(a, b) {
        return Err(text("constrain.center_distinct"));
    }
    let mut param = json!({"faces": [a_param["face"], b_param["face"]]});
    for key in ["occurrence", "path"] {
        if let Some(value) = a_param.get(key) {
            param[key] = value.clone();
        }
    }
    if let Some(snap_input) = inputs.get(start + 2)
        && let Some(snap_sel) = snap_input.items.first()
        && let Some(snap) = snap_in(app, snap_input, snap_sel)
    {
        if snap.param.get("occurrence") != a_param.get("occurrence") || snap.param.get("path") != a_param.get("path") {
            return Err(text("joint_origin.snap_same_part"));
        }
        param["snap"] = snap.param;
    }
    Ok(param)
}

/// Resolve a between-faces origin parameter into a viewport snap glyph (world coordinates)
/// using the engine's exact resolver (no app-side geometry maths).
fn between_faces_snap_pt(app: &SolveApp, param: &Value) -> Option<SnapPt> {
    let origin = app.session.joint_origin_for_alignment(param).ok()?;
    let m = app.session.doc.origin_world(&app.session.model.state(), &origin).ok()?;
    let m = match origin_placement(&app.session, &origin).and_then(|path| shown_to_design(&app.session, &path)) {
        Some(to_design) => solidcraft_kernel::affine::then(&m, &solidcraft_kernel::affine::inverse(&to_design).ok()?).ok()?,
        None => m,
    };
    Some(SnapPt {
        at: Vec3::new(m[3][0], m[3][1], m[3][2]),
        z: Vec3::new(m[2][0], m[2][1], m[2][2]),
        kind: SnapKind::FaceCenter,
        param: param.clone(),
    })
}

/// Joint Origin's Mode, above the picks: each mode has its own (a snap, or two faces and a snap
/// between them).
pub(crate) fn joint_origin_mode_row(app: &SolveApp, host: &mut impl ToolBody, d: &mut Dialog) {
    let Kind::Assembly(Asm::JointOrigin { between_faces, .. }) = &mut d.kind else { return };
    let mut mode = usize::from(*between_faces);
    let modes = [tr!("joint_origin.mode_simple"), tr!("joint_origin.mode_between_faces")];
    host.show([Field::choice("jo_mode", tr!("joint_origin.mode"), &mut mode, &modes)]);
    if (mode == 1) != *between_faces {
        *between_faces = mode == 1;
        sync_joint_origin_inputs(app, *between_faces, &mut d.inputs, &mut d.active);
    }
}

fn sync_joint_origin_inputs(app: &SolveApp, between_faces: bool, inputs: &mut Vec<SelInput>, active: &mut usize) {
    let planar = |sel: &Sel| match sel {
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(&app.session, body, *index).is_some(),
        _ => false,
    };
    if between_faces {
        let mut first = inputs.first().cloned().unwrap_or_else(|| SelInput::new("joint_origin.face_1", PLANAR_FACES, false));
        first.label = "joint_origin.face_1";
        first.accept = PLANAR_FACES;
        first.items.retain(planar);
        first.from_face.clear();
        let second = SelInput::new("joint_origin.face_2", PLANAR_FACES, false);
        let snap = SelInput::new("joint_origin.snap_optional", SNAPS, false);
        *inputs = vec![first, second, snap];
        *active = inputs.iter().position(|i| i.items.is_empty()).unwrap_or(0);
    } else {
        let kept =
            inputs.get(2).filter(|i| !i.items.is_empty()).or_else(|| inputs.first()).cloned().unwrap_or_else(|| SelInput::new("Snap", SNAPS, false));
        let mut single = SelInput::new("Snap", SNAPS, false);
        single.items = kept.items;
        single.from_face = kept.from_face;
        *inputs = vec![single];
        *active = 0;
    }
}

fn sync_joint_side_inputs(app: &SolveApp, was: [bool; 2], f: &JointForm, inputs: &mut Vec<SelInput>, active: &mut usize) {
    let planar = |sel: &Sel| match sel {
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(&app.session, body, *index).is_some(),
        _ => false,
    };
    let old_base = (if was[0] { 3 } else { 1 }) + (if was[1] { 3 } else { 1 });
    let align: Vec<SelInput> = if inputs.len() >= old_base {
        inputs[old_base..].to_vec()
    } else {
        vec![SelInput::new("dialog.alignment_1_optional", ALIGNMENTS, false), SelInput::new("dialog.alignment_2_optional", ALIGNMENTS, false)]
    };
    let mut rebuilt = Vec::new();
    let mut cursor = 0;
    for (row, &was_between) in was.iter().enumerate() {
        let old_len = if was_between { 3 } else { 1 };
        let old_slice = inputs.get(cursor..cursor + old_len).unwrap_or(&[]);
        cursor += old_len;
        if f.between_faces[row] {
            let (l1, l2, ls) = if row == 0 {
                ("joint.side_1_face_1", "joint.side_1_face_2", "joint.side_1_snap")
            } else {
                ("joint.side_2_face_1", "joint.side_2_face_2", "joint.side_2_snap")
            };
            if was_between && old_slice.len() == 3 {
                rebuilt.extend_from_slice(old_slice);
            } else {
                let mut f1 = SelInput::new(l1, PLANAR_FACES, false);
                if let Some(old) = old_slice.first() {
                    f1.items = old.items.iter().filter(|s| planar(s)).cloned().collect();
                }
                rebuilt.push(f1);
                rebuilt.push(SelInput::new(l2, PLANAR_FACES, false));
                rebuilt.push(SelInput::new(ls, SNAPS, false));
            }
        } else {
            let label = if row == 0 { "Component 1" } else { "Component 2" };
            if !was_between && let Some(old) = old_slice.first() {
                rebuilt.push(old.clone());
            } else {
                let mut single = SelInput::new(label, SNAPS, false);
                if let Some(old) = old_slice.get(2).filter(|i| !i.items.is_empty()).or_else(|| old_slice.first()) {
                    single.items = old.items.clone();
                    single.from_face = old.from_face.clone();
                }
                rebuilt.push(single);
            }
        }
    }
    rebuilt.extend(align);
    *inputs = rebuilt;
    let primary_end = f.alignment_base();
    *active = inputs.iter().take(primary_end).position(|i| i.items.is_empty()).unwrap_or(0);
}

/// The pick a joint side shows in the side inputs: the face, edge, plane, or axis of its own
/// occurrence that the side's snap names (the piece nearest its pick, when the name has
/// several), else the face or edge nearest the pick. A point or frame side names no face, so it
/// shows its component.
pub(crate) fn side_pick(app: &SolveApp, o: &JointOrigin) -> Option<Sel> {
    let s = &app.session;
    let (pick, face, edge) = match &o.snap {
        Snap::FaceCenter { pick, face, .. } | Snap::CircleCenter { pick, face, .. } => (*pick, face.as_deref(), None),
        Snap::Edge { pick, edge, .. } => (*pick, None, edge.as_deref()),
        Snap::Plane { plane, .. } => {
            let name = match plane.as_ref() {
                solidcraft_engine::doc::PlaneRef::Origin { name } => Some(name.clone()),
                solidcraft_engine::doc::PlaneRef::Datum { datum } => Some(datum.key()),
                solidcraft_engine::doc::PlaneRef::Construction { feature, .. } => {
                    let id = feature.0;
                    s.doc
                        .feature(id)
                        .map(|f| f.name.clone())
                        .or_else(|| s.model.state().construct.iter().find(|c| c.feature == id).map(|c| c.name.clone()))
                }
                _ => None,
            }?;
            if matches!(plane.as_ref(), solidcraft_engine::doc::PlaneRef::Datum { .. }) {
                return Some(Sel::Plane { name, feature: None });
            }
            let name = if o.occurrence == 0 {
                name
            } else {
                let occ_name = s.doc.occurrences.iter().find(|occ| occ.id == o.occurrence).map(|occ| occ.name.as_str()).unwrap_or("");
                if occ_name.is_empty() { name } else { format!("{occ_name}/{name}") }
            };
            return Some(Sel::Plane { name, feature: None });
        }
        Snap::Axis { axis, pick, .. } => {
            if let solidcraft_engine::doc::joints::AxisRef::Target(solidcraft_engine::doc::joints::AxisTarget::Geo { geo }) = axis.as_ref() {
                match geo {
                    solidcraft_engine::doc::construct::GeoRef::Face { at, name, .. } => {
                        return placed_geometry_pick(s, o, pick.unwrap_or(*at), name.as_deref(), None);
                    }
                    solidcraft_engine::doc::construct::GeoRef::Edge { at, name } => {
                        return placed_geometry_pick(s, o, pick.unwrap_or(*at), None, name.as_deref());
                    }
                    _ => {}
                }
            }
            let name = match axis.as_ref() {
                solidcraft_engine::doc::joints::AxisRef::Name(name) => Some(name.clone()),
                solidcraft_engine::doc::joints::AxisRef::Target(solidcraft_engine::doc::joints::AxisTarget::Origin { axis }) => Some(axis.clone()),
                solidcraft_engine::doc::joints::AxisRef::Target(solidcraft_engine::doc::joints::AxisTarget::Construction { feature }) => {
                    s.doc.feature(feature.0).map(|f| f.name.clone())
                }
                solidcraft_engine::doc::joints::AxisRef::Target(solidcraft_engine::doc::joints::AxisTarget::Datum { datum }) => Some(datum.key()),
                _ => None,
            }?;
            if matches!(axis.as_ref(), solidcraft_engine::doc::joints::AxisRef::Target(solidcraft_engine::doc::joints::AxisTarget::Datum { .. })) {
                return Some(Sel::Axis { name, feature: None });
            }
            let name = if o.occurrence == 0 {
                name
            } else {
                let occ_name = s.doc.occurrences.iter().find(|occ| occ.id == o.occurrence).map(|occ| occ.name.as_str()).unwrap_or("");
                if occ_name.is_empty() { name } else { format!("{occ_name}/{name}") }
            };
            return Some(Sel::Axis { name, feature: None });
        }
        Snap::SketchPoint { sketch, point, .. } => {
            let path = origin_placement(s, o)?;
            let comp = s.doc.feature(*sketch).map_or(0, |f| f.component);
            if comp != 0 && path != s.feature_path(comp) {
                return Some(Sel::PlacedSketchPoint { sketch: *sketch, id: point.clone(), path });
            }
            return Some(Sel::SketchPoint { id: format!("{sketch}:{point}") });
        }
        Snap::Point { .. } | Snap::Frame { .. } => return Some(Sel::Occurrence { path: origin_placement(s, o)? }),
        // A between-faces reference is two faces, which no one pick stands for; the dialog
        // keeps the constraint's own saved reference (its origins, as an edit loads them).
        Snap::BetweenFaces { .. } => return None,
    };
    placed_geometry_pick(s, o, pick, face, edge)
}

/// Each face of a saved between-faces origin, as a separate pick in Constrain or Edit Joint.
pub(crate) fn between_face_picks(app: &SolveApp, o: &JointOrigin) -> Option<[Option<Sel>; 2]> {
    let Snap::BetweenFaces { a, b, .. } = &o.snap else { return None };
    Some([a, b].map(|f| placed_geometry_pick(&app.session, o, f.pick, Some(&f.face), None)))
}

/// The saved optional snap reference of a between-faces origin, as a pick in Edit Joint.
fn between_snap_pick(app: &SolveApp, o: &JointOrigin) -> Option<Sel> {
    let Snap::BetweenFaces { snap: Some(inner), .. } = &o.snap else { return None };
    side_pick(app, &JointOrigin { occurrence: o.occurrence, inside: o.inside.clone(), snap: inner.as_ref().clone() })
}

fn placed_geometry_pick(s: &Session, o: &JointOrigin, pick: Vec3, face: Option<&str>, edge: Option<&str>) -> Option<Sel> {
    // The pick is in its part's coordinates; the placed bodies are in the world, where they show.
    let path = origin_placement(s, o)?;
    let at = if moves_shown(s) && !path.is_empty() { s.occurrence_placement(&path).ok()?.world } else { s.doc.path_placement(&path)?.1 };
    let p = solidcraft_engine::doc::apply_point(&at, pick);
    let st = crate::open_meshing::session_world(s);
    let own = bodies_placed_at(s, &st, &path);
    let named = match (face, edge) {
        (Some(name), _) => own.iter().filter_map(|b| named_face(b, name, p)).min_by(|a, b| a.0.total_cmp(&b.0)),
        (None, Some(name)) => own.iter().filter_map(|b| named_edge(b, name, p)).min_by(|a, b| a.0.total_cmp(&b.0)),
        (None, None) => None,
    };
    named.map(|(_, sel)| sel).or_else(|| nearest_pick(&own, p, matches!(o.snap, Snap::Edge { .. })))
}

/// The bodies of `st` whose [`placement_of_body`] is `path`, from one walk of the placements
/// (asking it of each body walked the whole design every time).
fn bodies_placed_at<'a>(s: &Session, st: &'a solidcraft_engine::doc::ModelState, path: &[u64]) -> Vec<&'a solidcraft_engine::doc::ModelBody> {
    let mut first: HashMap<&str, &solidcraft_engine::doc::ModelBody> = HashMap::new();
    for b in &st.bodies {
        first.entry(b.name.as_str()).or_insert(b);
    }
    let mut table: Option<HashMap<String, Vec<u64>>> = None;
    let mut own = Vec::new();
    for b in &st.bodies {
        // `st.body(name)` finds the first body of that name, whichever one is asked.
        let at = if s.doc.model_body_component(first[b.name.as_str()]) == 0 {
            path.is_empty()
        } else {
            let table = table.get_or_insert_with(|| {
                #[cfg(test)]
                FRAME_WALKS.with(|c| c.set(c.get() + 1));
                let mut t = HashMap::new();
                for (world, _, _, p, _) in s.doc.body_frames_with_source(&s.model.state()) {
                    t.entry(world).or_insert(p);
                }
                t
            });
            table.get(&b.name).is_some_and(|p| !p.is_empty() && p == path)
        };
        if at {
            own.push(b);
        }
    }
    own
}

/// The distance from `p` to the face `f` of `m`, measured to its triangles.
fn face_dist(m: &Mesh, f: usize, p: Vec3) -> Option<f64> {
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, tf)| **tf as usize == f)
        .filter_map(|(t, _)| m.tri(t))
        .map(|[a, c, e]| cad_geom::simplify::closest_on_triangle(p, a, c, e).dist(p))
        .reduce(f64::min)
}

/// The distance from `p` to the mesh edge `i` of `m`.
fn edge_dist(m: &Mesh, i: usize, p: Vec3) -> Option<f64> {
    m.edges.get(i)?.windows(2).map(|w| p.dist_to_segment(w[0], w[1])).reduce(f64::min)
}

/// The face of `b` the name `name` names, the piece nearest `p` when it has several.
fn named_face(b: &solidcraft_engine::doc::ModelBody, name: &str, p: Vec3) -> Option<(f64, Sel)> {
    let m = b.mesh();
    let names = solidcraft_engine::doc::naming::face_names(b);
    names
        .iter()
        .enumerate()
        .filter(|(_, n)| n.as_str() == name)
        .filter_map(|(f, _)| face_dist(&m, f, p).map(|d| (d, Sel::Face { body: b.name.clone(), index: f, point: p })))
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The edge of `b` the name `name` names (a split edge: the piece nearest `p`).
fn named_edge(b: &solidcraft_engine::doc::ModelBody, name: &str, p: Vec3) -> Option<(f64, Sel)> {
    let m = b.mesh();
    let names = solidcraft_engine::doc::naming::edge_names(b);
    let index = match names.iter().position(|n| n == name) {
        Some(i) => i,
        None => {
            let at = solidcraft_engine::doc::naming::find_edge(b, name, p).ok()?;
            (0..m.edges.len())
                .min_by(|x, y| edge_dist(&m, *x, at).unwrap_or(f64::INFINITY).total_cmp(&edge_dist(&m, *y, at).unwrap_or(f64::INFINITY)))?
        }
    };
    let d = edge_dist(&m, index, p)?;
    Some((d, Sel::Edge { body: b.name.clone(), index, point: p }))
}

/// The face (or edge) of the bodies `own` nearest `p`.
fn nearest_pick(own: &[&solidcraft_engine::doc::ModelBody], p: Vec3, edges: bool) -> Option<Sel> {
    let mut best: Option<(f64, Sel)> = None;
    for b in own {
        let m = b.mesh();
        if edges {
            for i in 0..m.edges.len() {
                let Some(d) = edge_dist(&m, i, p) else { continue };
                if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                    best = Some((d, Sel::Edge { body: b.name.clone(), index: i, point: p }));
                }
            }
        } else {
            for (t, f) in m.triangles.iter().zip(&m.tri_face) {
                let Some([a, c, e]) = m.tri(t) else { continue };
                let d = cad_geom::simplify::closest_on_triangle(p, a, c, e).dist(p);
                if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                    best = Some((d, Sel::Face { body: b.name.clone(), index: *f as usize, point: p }));
                }
            }
        }
    }
    best.map(|(_, sel)| sel)
}

/// The Joint, As-built Joint or Edit Joint window is open.
pub(crate) fn joint_window_open(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Assembly(Asm::Joint(_))))
}

/// A right-click in the 3D view while the Joint window is open: a menu to hide or isolate the part
/// under the pointer, or beside the parts to show everything again (#40808). False when no such
/// window is open, or when a right-click confirms the dialog's input instead (Preferences).
pub(crate) fn open_part_menu(app: &mut SolveApp, proj: &Proj, at: Pos2) -> bool {
    if app.preferences.right_click_confirms || !joint_window_open(app) {
        return false;
    }
    let body = crate::viewport::body_under(app, proj, at);
    crate::context_menu::open_for(app, at, crate::context_menu::Target::JointPart { body });
    true
}

/// The Edit Joint dialog for a joint (by id). Its two sides show as the Joint dialog's do, each
/// pre-filled with the pick it sits on.
pub fn edit_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
    let mut f = JointForm::new(false, &app.session.doc);
    f.name = j.name.clone();
    f.editing = Some(id);
    f.show_position = true;
    f.sides = [side_pick(app, &j.a), side_pick(app, &j.b)];
    let mut inputs = Vec::new();
    for (i, origin) in [&j.a, &j.b].into_iter().enumerate() {
        if let Some([fa, fb]) = between_face_picks(app, origin) {
            f.between_faces[i] = true;
            let snap = between_snap_pick(app, origin);
            let picks = [fa, fb, snap];
            f.between_sides[i] = Some(picks.clone());
            let (l1, l2, ls) = if i == 0 {
                ("joint.side_1_face_1", "joint.side_1_face_2", "joint.side_1_snap")
            } else {
                ("joint.side_2_face_1", "joint.side_2_face_2", "joint.side_2_snap")
            };
            for (label, accept, pick) in [(l1, PLANAR_FACES, picks[0].clone()), (l2, PLANAR_FACES, picks[1].clone()), (ls, SNAPS, picks[2].clone())] {
                let mut inp = SelInput::new(label, accept, false);
                inp.items = pick.into_iter().collect();
                inputs.push(inp);
            }
        } else {
            let mut inp = SelInput::new(if i == 0 { "Component 1" } else { "Component 2" }, SNAPS, false);
            inp.items = f.sides[i].iter().cloned().collect();
            inputs.push(inp);
        }
    }
    inputs.extend([SelInput::new("dialog.alignment_1_optional", ALIGNMENTS, false), SelInput::new("dialog.alignment_2_optional", ALIGNMENTS, false)]);
    f.kind = TYPES.iter().position(|t| JointKind::parse(t) == Some(j.kind)).unwrap_or(0);
    f.flip = j.flip;
    f.reverse = j.reverse;
    for (i, origin) in [&j.a, &j.b].into_iter().enumerate() {
        if let Snap::FaceCenter { x: Some(XRef::Planar { planar_face, reverse }), .. }
        | Snap::CircleCenter { x: Some(XRef::Planar { planar_face, reverse }), .. }
        | Snap::Plane { x: Some(XRef::Planar { planar_face, reverse }), .. }
        | Snap::Axis { x: Some(XRef::Planar { planar_face, reverse }), .. }
        | Snap::SketchPoint { x: Some(XRef::Planar { planar_face, reverse }), .. } = &origin.snap
        {
            f.alignment[i] = Some(json!({"face": planar_face, "occurrence": origin.occurrence}));
            f.reverse_alignment[i] = *reverse;
        } else if let Snap::FaceCenter { x: Some(XRef::Reference { reference, reverse }), .. }
        | Snap::CircleCenter { x: Some(XRef::Reference { reference, reverse }), .. }
        | Snap::Plane { x: Some(XRef::Reference { reference, reverse }), .. }
        | Snap::Axis { x: Some(XRef::Reference { reference, reverse }), .. }
        | Snap::SketchPoint { x: Some(XRef::Reference { reference, reverse }), .. } = &origin.snap
        {
            f.alignment[i] = Some(json!({"reference":reference,"occurrence":origin.occurrence}));
            f.reverse_alignment[i] = *reverse;
        }
    }
    // An offset or angle typed as an expression shows (and is sent back) as that expression, so
    // the joint keeps following its parameters.
    f.angle = j.exprs.angle.clone().unwrap_or_else(|| num(j.angle.to_degrees(), "deg"));
    f.angle_shown = f.angle.clone();
    f.offset_shown = shown_offsets(app, j);
    [f.offset[0], f.offset[1]] = match &f.offset_shown {
        Some(shown) => shown.clone(),
        None => [
            j.exprs.offset_x.clone().unwrap_or_else(|| crate::length_input::model(&app.session.doc, j.offset_xy[0])),
            j.exprs.offset_y.clone().unwrap_or_else(|| crate::length_input::model(&app.session.doc, j.offset_xy[1])),
        ],
    };
    f.offset[2] = j.exprs.offset.clone().unwrap_or_else(|| crate::length_input::model(&app.session.doc, j.offset));
    f.fit_limits(&app.session.doc);
    for (i, l) in f.limits.iter_mut().enumerate() {
        if let Some(Some((lo, hi))) = j.limits.get(i) {
            let fmt = |v: f64| if j.kind.is_angle(i) { num(v.to_degrees(), "deg") } else { crate::length_input::model(&app.session.doc, v) };
            // An end typed as an expression shows (and is sent back) as that expression (#20242).
            let [lo_expr, hi_expr] = j.exprs.limit(i);
            *l = (true, lo_expr.map_or_else(|| fmt(*lo), str::to_string), hi_expr.map_or_else(|| fmt(*hi), str::to_string));
        }
    }
    for (i, row) in f.dynamics.iter_mut().enumerate() {
        if let Some(Some(d)) = j.dynamics.get(i) {
            let fmt = |v: Option<f64>| v.map(|x| x.to_string()).unwrap_or_default();
            *row = [fmt(d.effort), fmt(d.velocity), fmt(d.damping), fmt(d.friction)];
        }
    }
    let mut dialog = Dialog::new(Kind::Assembly(Asm::Joint(Box::new(f))), inputs);
    resolve_alignment_order(&app.session, &mut dialog, None);
    if linked_joints(&app.session.doc).any(|joint| joint == id) {
        let keep = |dialog: &mut Dialog, opened| {
            if let Kind::Assembly(Asm::Joint(f)) = &mut dialog.kind {
                f.linked_as_opened = Some(opened);
            }
        };
        keep(&mut dialog, Vec::new());
        let opened = crate::dialogs::apply_commands(app, &dialog).unwrap_or_default();
        keep(&mut dialog, opened);
    }
    Some(dialog)
}

/// The joints Joint Limits can open: those that move, by id, named as the joint lists name them.
/// A suppressed joint moves nothing, so it is one of them only while it is picked.
pub(crate) fn limit_choices(app: &SolveApp) -> Vec<(u64, String)> {
    let joints = app.session.doc.assembly.joints.iter().filter(|j| j.kind != JointKind::Rigid);
    joints.filter(|j| !j.suppressed || app.tree.picked_joints.contains(&j.id)).map(|j| (j.id, joint_choice(&j.name, j.kind))).collect()
}

/// Whether a joint lets a part move, so that Reach Point has something to drag.
pub(crate) fn any_joint_moves(app: &SolveApp) -> bool {
    app.session.doc.assembly.joints.iter().any(|j| !j.suppressed && j.kind != JointKind::Rigid)
}

/// Edit Joint with its Limits section open (Joint Limits and the browser's Edit Joint Limits).
pub fn edit_joint_limits(app: &SolveApp, id: u64) -> Option<Dialog> {
    let mut d = edit_joint(app, id)?;
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.show_limits = true;
    }
    Some(d)
}

/// The Edit dialog for a motion link (by its index, as `joint.list` numbers them): the gear,
/// rack, screw or cam dialog for a coupled link, the Motion Link one otherwise (#6825).
pub fn edit_link(app: &SolveApp, index: usize) -> Option<Dialog> {
    let s = &app.session;
    let l = s.doc.assembly.links.get(index)?;
    // A round-face pick is not kept in the form; leaving the size out of the box while editing
    // makes the engine keep the old one, the picked face included.
    let size_text = |sz: &Size| match sz {
        Size::Length(v) => crate::length_input::model(&s.doc, *v),
        Size::Expr(e) => e.clone(),
        Size::Circle(_) => String::new(),
    };
    let is_angle = |id: u64, i: usize| s.doc.assembly.joints.iter().find(|j| j.id == id).is_some_and(|j| j.kind.is_angle(i));
    if l.coupling.is_none() {
        // A plain link as `joint.list` shows it: ratio per degree where a turns, offset in b's units.
        let unit = |angle: bool| if angle { 1f64.to_radians() } else { 1.0 };
        let scale = unit(is_angle(l.b, l.ib)) / unit(is_angle(l.a, l.ia));
        let pos = |id: u64| s.doc.assembly.joints.iter().position(|j| j.id == id);
        let (Some(a), Some(b)) = (pos(l.a), pos(l.b)) else { return None };
        // An offset typed as an expression comes back as typed, so applying keeps it following.
        let offset = match &l.offset_expr {
            Some(e) => e.clone(),
            None if is_angle(l.b, l.ib) => num(l.offset.to_degrees(), "deg"),
            None => crate::length_input::model(&s.doc, l.offset),
        };
        let ratio = crate::dialogs_coupling::trim(l.ratio / scale);
        return Some(Dialog::new(
            Kind::Assembly(Asm::MotionLink { drafts: Default::default(), a, b, ia: l.ia, ib: l.ib, ratio, offset, editing: Some(index) }),
            vec![],
        ));
    }
    let (kind, inputs) = match l.coupling.as_ref()? {
        Coupling::Gear { ra, rb, internal, reverse } => (
            Asm::Coupling(Box::new(crate::dialogs_coupling::CouplingForm {
                command: "joint.gear",
                a: l.a,
                b: l.b,
                sizes: [size_text(ra), size_text(rb)],
                internal: *internal,
                reverse: *reverse,
                picked: [None, None],
                animate: false,
                phase: 0.0,
                editing: Some(index),
            })),
            vec![SelInput::new("Gear 1 (optional)", FACES | EDGES, false), SelInput::new("Gear 2 (optional)", FACES | EDGES, false)],
        ),
        Coupling::RackPinion { radius, reverse } => (
            Asm::Coupling(Box::new(crate::dialogs_coupling::CouplingForm {
                command: "joint.rack_pinion",
                a: l.a,
                b: l.b,
                sizes: [size_text(radius), String::new()],
                internal: false,
                reverse: *reverse,
                picked: [None, None],
                animate: false,
                phase: 0.0,
                editing: Some(index),
            })),
            vec![SelInput::new("Pinion (optional)", FACES | EDGES, false)],
        ),
        Coupling::Screw { pitch, reverse } => (
            Asm::Coupling(Box::new(crate::dialogs_coupling::CouplingForm {
                command: "joint.screw",
                a: l.a,
                b: l.b,
                sizes: [size_text(pitch), String::new()],
                internal: false,
                reverse: *reverse,
                picked: [None, None],
                animate: false,
                phase: 0.0,
                editing: Some(index),
            })),
            vec![],
        ),
        Coupling::Cam(c) => {
            use solidcraft_engine::doc::joints::cam::Follower;
            let follower = match &c.follower {
                Follower::Roller { .. } => 1,
                Follower::Flat => 2,
                Follower::Knife => 0,
            };
            let radius = match &c.follower {
                Follower::Roller { radius } => size_text(radius),
                _ => crate::dialogs::length_default(s, "5"),
            };
            (
                Asm::Cam(Box::new(crate::dialogs_coupling::cam::CamForm {
                    a: l.a,
                    b: l.b,
                    editing: Some(index),
                    follower,
                    radius,
                    flip: c.reverse,
                    picked: None,
                    animate: false,
                    phase: 0.0,
                })),
                vec![
                    SelInput::new("Profile", PROFILES | EDGES, true),
                    SelInput::new("Roller (optional)", FACES | EDGES, false),
                    SelInput::new("Tip (optional)", FACES | EDGES | VERTICES, false),
                ],
            )
        }
    };
    Some(Dialog::new(Kind::Assembly(kind), inputs))
}

/// Edit Joint with its motion playing (the browser's Animate Joint).
pub fn animate_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let mut d = edit_joint(app, id)?;
    if let Kind::Assembly(Asm::Joint(f)) = &mut d.kind {
        f.animate = true;
    }
    Some(d)
}

/// Frame the two components a joint connects (the browser's Find in Window).
pub fn find_joint(app: &mut SolveApp, id: u64) {
    let s = &app.session;
    let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id) else { return };
    let bb = occurrence_bounds(s, &[j.a.occurrence, j.b.occurrence]);
    if bb.is_empty() {
        return;
    }
    let mut cam = app.cam;
    cam.fit(&solidcraft_engine::render::view_bounds(&bb));
    app.animate_to(cam);
}

/// The box around the bodies of occurrences (and of the occurrences inside them), where they
/// are placed; occurrence 0 is the root, holding the bodies outside every occurrence.
pub fn occurrence_bounds(s: &Session, occs: &[u64]) -> Aabb3 {
    let model = s.model.state();
    let world = crate::open_meshing::session_world(s);
    let mut bb = Aabb3::default();
    for (name, _, path, _) in s.doc.body_frames(&model) {
        let on = occs.iter().any(|o| if *o == 0 { path.is_empty() } else { path.contains(o) });
        if on && let Some(b) = world.body(&name) {
            bb = bb.union(&b.mesh_bounds());
        }
    }
    bb
}

/// The Drive Joints dialog on a joint (by id).
pub fn drive_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let joint = app.session.doc.assembly.joints.iter().position(|j| j.id == id)?;
    Some(Dialog::new(
        Kind::Assembly(Asm::Drive { joint, values: current_values(&app.session, joint), focus: true, drafts: Default::default() }),
        vec![],
    ))
}

// ---- snaps ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapKind {
    FaceCenter,
    CircleCenter,
    EdgeMid,
    Vertex,
}

/// A joint origin snap (world): where it sits, its z axis, and the command's origin parameter.
#[derive(Clone, Debug)]
pub struct SnapPt {
    pub at: Vec3,
    pub z: Vec3,
    pub kind: SnapKind,
    pub param: Value,
}

/// New Component with bodies picked: makes the component, then moves the bodies into it as
/// part of the same undo step, with the moves in one History folder named after the component
/// when there are two or more (#21840). `None` when the window has no bodies picked, so it runs
/// as any other window. A refused move takes the new component back out and leaves the undo and
/// redo steps, the active component and the selection as they were before OK.
pub(crate) fn run_new_component(app: &mut SolveApp, k: &Asm, inputs: &[SelInput]) -> Option<Result<(), String>> {
    if !matches!(k, Asm::NewComponent { .. }) {
        return None;
    }
    let commands = match commands(app, k, inputs) {
        Ok(commands) => commands,
        Err(error) => return Some(Err(error)),
    };
    let ((create, create_params), moves) = commands.split_first()?;
    if moves.is_empty() {
        return None;
    }
    // (at once: it reads each answer. OK waited for the weld beads, [`crate::weld_wait::holds_ok`])
    Some(app.at_once(|app| {
        // What a refused move puts back: the create drops redo steps (and at the undo limit the
        // oldest undo step), and taking the component out again leaves the root active.
        let s = &app.session;
        let (undo, redo) = (s.undo.clone(), s.redo.clone());
        let (active, path) = (s.active_component, s.active_occurrence_path.clone());
        let (selection, all_bodies) = (s.selection.clone(), s.selection_all_bodies);
        let made = app.run(create, create_params.clone())?;
        let history = std::mem::take(&mut app.session.undo);
        let mut features = Vec::new();
        for (moving, move_params) in moves {
            let mut params = move_params.clone();
            if let Some(id) = made.get("component") {
                params["component"] = id.clone();
            }
            match app.run(moving, params) {
                Ok(moved) => {
                    if let Some(added) = moved["features"].as_array() {
                        features.extend(added.iter().cloned());
                    }
                }
                Err(error) => {
                    app.session.undo = history;
                    if let Err(why) = app.run("edit.undo", json!({})) {
                        return Err(format!("{error}; the new component could not be taken back out: {why}"));
                    }
                    let s = &mut app.session;
                    (s.undo, s.redo) = (undo, redo);
                    (s.active_component, s.active_occurrence_path) = (active, path);
                    (s.selection, s.selection_all_bodies) = (selection, all_bodies);
                    return Err(error);
                }
            }
        }
        if features.len() > 1
            && let Err(error) = app.run("timeline.group", json!({ "name": made["name"], "features": features }))
        {
            app.set_status(error, true);
        }
        app.session.undo = history;
        Ok(())
    }))
}

/// The occurrence placing a world body (0: the root design), the instance its name says.
pub(crate) fn occurrence_of_body(s: &Session, body: &str) -> Option<u64> {
    placement_of_body(s, body).map(|path| path.last().copied().unwrap_or(0))
}

#[cfg(test)]
thread_local! {
    /// Walks of the design's placements, by [`placement_of_body`] and [`bodies_placed_at`].
    static FRAME_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The placement of a world body: the occurrence ids from the root (empty: the root design).
/// The world name tells the instance, a copy of a sub-assembly placed more than once included.
pub(crate) fn placement_of_body(s: &Session, body: &str) -> Option<Vec<u64>> {
    let st = crate::open_meshing::session_world(s);
    let b = st.body(body)?;
    if s.doc.model_body_component(b) == 0 {
        return Some(Vec::new());
    }
    #[cfg(test)]
    FRAME_WALKS.with(|c| c.set(c.get() + 1));
    let model = s.model.state();
    let (_, _, _, path, _) = s.doc.body_frames_with_source(&model).into_iter().find(|(world, ..)| world == body)?;
    (!path.is_empty()).then_some(path)
}

/// The placement a joint origin's part is at: its occurrence's first placement, then the
/// occurrences it is inside.
pub(crate) fn origin_placement(s: &Session, o: &JointOrigin) -> Option<Vec<u64>> {
    if o.occurrence == 0 {
        return Some(Vec::new());
    }
    let occurrence = s.doc.occurrences.iter().find(|p| p.id == o.occurrence)?;
    let mut path = s.doc.first_path(occurrence.parent);
    path.push(occurrence.id);
    path.extend(&o.inside);
    s.doc.path_placement(&path)?;
    Some(path)
}

/// Whether parts may show away from where the design has them: an exploded view, a move not
/// captured yet or a previewed motion.
fn moves_shown(s: &Session) -> bool {
    !s.pending_moves.is_empty() || s.pending_poses.is_some()
}

/// Takes a world point of the placement `path` from where the part shows to where the design has
/// it, which is where commands read a pick (#32223). `None` where the two are the same.
fn shown_to_design(s: &Session, path: &[u64]) -> Option<solidcraft_engine::doc::Mat> {
    if path.is_empty() || !moves_shown(s) {
        return None;
    }
    let shown = s.occurrence_placement(path).ok()?.world;
    let (_, placed) = s.doc.path_placement(path)?;
    solidcraft_kernel::affine::then(&solidcraft_kernel::affine::inverse(&shown).ok()?, &placed).ok()
}

/// Centre and unit normal of the circle through a polyline's points, if it lies on one.
pub fn circle_of(pts: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let n = pts.len();
    if n < 4 {
        return None;
    }
    let (a, b, c) = (*pts.first()?, *pts.get(n / 3)?, *pts.get(2 * n / 3)?);
    let (ab, ac) = (b - a, c - a);
    let nn = ab.cross(ac);
    let l2 = nn.len2();
    if l2 < 1e-18 {
        return None;
    }
    let center = a + (nn.cross(ab) * ac.len2() + ac.cross(nn) * ab.len2()) / (2.0 * l2);
    let r = center.dist(a);
    if !r.is_finite() || r > 1e6 {
        return None;
    }
    let tol = (r * 2e-3).max(1e-6);
    let normal = nn.normalized()?;
    pts.iter().all(|p| (p.dist(center) - r).abs() < tol && (*p - center).dot(normal).abs() < tol).then_some((center, normal))
}

/// Axis of a straight edge. Its largest component points positive so reversing the
/// tessellation does not reverse a joint's drive direction.
fn straight_edge_axis(pts: &[Vec3]) -> Option<Vec3> {
    let (a, b) = (*pts.first()?, *pts.last()?);
    let dir = (b - a).normalized()?;
    let tol = 1e-6 * a.dist(b).max(1.0);
    if !pts.iter().all(|p| (*p - a).cross(dir).len() < tol) {
        return None;
    }
    let leading = [dir.x, dir.y, dir.z].into_iter().max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
    Some(if leading < 0.0 { -dir } else { dir })
}

/// Normal of the mesh face `f` near `p`.
pub(crate) fn face_normal_near(m: &Mesh, f: u32, p: Vec3) -> Option<Vec3> {
    m.triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, tf)| **tf == f)
        .filter_map(|(t, _)| m.tri(t))
        .min_by(|a, b| ((a[0] + a[1] + a[2]) / 3.0).dist(p).total_cmp(&((b[0] + b[1] + b[2]) / 3.0).dist(p)))
        .and_then(|[a, b, c]| (b - a).cross(c - a).normalized())
}

/// The hover label tag: "Plane" or "Axis" when picking planes or axes, else the snap kind's name.
pub(crate) fn snap_tag(s: &SnapPt) -> &'static str {
    if s.param.get("plane").is_some() {
        tr!("ui.plane")
    } else if s.param.get("axis").is_some() {
        tr!("ui.axis")
    } else {
        snap_name(s.kind)
    }
}

/// The snap a picked item stands for: `at` and `z` in world coordinates as the viewport shows
/// them, `param` where the design has the part.
pub fn snap_of(s: &Session, sel: &Sel) -> Option<SnapPt> {
    let model_st = s.model.state();
    let st = crate::open_meshing::session_world(s);
    let (body, mut snap) = match sel {
        Sel::Plane { name, .. } => {
            // A datum side round-trips through its key: the pick stands for that placement's datum.
            if let Some(datum) = solidcraft_engine::doc::construct::DatumRef::parse_key(name) {
                let occ = datum.path.last().copied().unwrap_or(0);
                let t = if occ == 0 { solidcraft_engine::doc::IDENTITY } else { solidcraft_engine::doc::joints::occurrence_world(&s.doc, occ) };
                let (at, z) = match datum.item.geom() {
                    solidcraft_engine::doc::construct::ConstructGeom::Plane(p) => (
                        solidcraft_engine::doc::apply_point(&t, p.origin),
                        solidcraft_engine::doc::apply_vector(&t, p.normal()).normalized().unwrap_or(Vec3::Z),
                    ),
                    _ => return None,
                };
                return Some(SnapPt { at, z, kind: SnapKind::FaceCenter, param: json!({"occurrence": occ, "plane": name}) });
            }
            let (occ, plane_name) = if let Some((prefix, plane_name)) = name.rsplit_once('/') {
                let occ = s
                    .doc
                    .occurrences
                    .iter()
                    .find(|o| o.name == prefix || o.id.to_string() == prefix)
                    .map(|o| o.id)
                    .or_else(|| s.doc.find_component(prefix).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id))
                    .unwrap_or(0);
                (occ, plane_name)
            } else {
                let occ = model_st
                    .construct
                    .iter()
                    .find(|c| c.name == *name)
                    .and_then(|c| {
                        let comp = s.doc.feature(c.feature).map(|f| f.component).unwrap_or(0);
                        if comp == 0 { Some(0) } else { s.doc.occurrence_of(comp).map(|o| o.id) }
                    })
                    .unwrap_or(0);
                (occ, name.as_str())
            };
            let upper = plane_name.to_ascii_uppercase();
            let (local_origin, local_normal) = if matches!(upper.as_str(), "XY" | "XZ" | "YZ") {
                let p = cad_values::Plane::named(&upper)?;
                (p.origin, p.normal().normalized().unwrap_or(Vec3::Z))
            } else {
                let selected_component = if occ == 0 { 0 } else { s.doc.occurrences.iter().find(|o| o.id == occ).map(|o| o.component).unwrap_or(0) };
                let c = model_st.construct.iter().find(|c| {
                    c.name == plane_name
                        && s.doc.feature(c.feature).map(|f| f.component) == Some(selected_component)
                        && matches!(&c.geom, solidcraft_engine::doc::construct::ConstructGeom::Plane(_))
                })?;
                match &c.geom {
                    solidcraft_engine::doc::construct::ConstructGeom::Plane(p) => (p.origin, p.normal().normalized().unwrap_or(Vec3::Z)),
                    _ => return None,
                }
            };
            let t = if occ == 0 { solidcraft_engine::doc::IDENTITY } else { solidcraft_engine::doc::joints::occurrence_world(&s.doc, occ) };
            let at = solidcraft_engine::doc::apply_point(&t, local_origin);
            let z = solidcraft_engine::doc::apply_vector(&t, local_normal).normalized().unwrap_or(Vec3::Z);
            ("", SnapPt { at, z, kind: SnapKind::FaceCenter, param: json!({"occurrence": occ, "plane": plane_name}) })
        }
        Sel::Axis { name, .. } => {
            if let Some(datum) = solidcraft_engine::doc::construct::DatumRef::parse_key(name) {
                let occ = datum.path.last().copied().unwrap_or(0);
                let t = if occ == 0 { solidcraft_engine::doc::IDENTITY } else { solidcraft_engine::doc::joints::occurrence_world(&s.doc, occ) };
                let (at, z) = match datum.item.geom() {
                    solidcraft_engine::doc::construct::ConstructGeom::Axis { origin, dir } => (
                        solidcraft_engine::doc::apply_point(&t, origin),
                        solidcraft_engine::doc::apply_vector(&t, dir).normalized().unwrap_or(Vec3::Z),
                    ),
                    _ => return None,
                };
                return Some(SnapPt { at, z, kind: SnapKind::EdgeMid, param: json!({"occurrence": occ, "axis": name}) });
            }
            let (occ, axis_name) = if let Some((prefix, axis_name)) = name.rsplit_once('/') {
                let occ = s
                    .doc
                    .occurrences
                    .iter()
                    .find(|o| o.name == prefix || o.id.to_string() == prefix)
                    .map(|o| o.id)
                    .or_else(|| s.doc.find_component(prefix).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id))
                    .unwrap_or(0);
                (occ, axis_name)
            } else {
                let occ = model_st
                    .construct
                    .iter()
                    .find(|c| c.name == *name)
                    .and_then(|c| {
                        let comp = s.doc.feature(c.feature).map(|f| f.component).unwrap_or(0);
                        if comp == 0 { Some(0) } else { s.doc.occurrence_of(comp).map(|o| o.id) }
                    })
                    .unwrap_or(0);
                (occ, name.as_str())
            };
            let upper = axis_name.to_ascii_uppercase();
            let (local_origin, local_dir) = if matches!(upper.as_str(), "X" | "Y" | "Z") {
                let d = match upper.as_str() {
                    "X" => Vec3::X,
                    "Y" => Vec3::Y,
                    _ => Vec3::Z,
                };
                (Vec3::ZERO, d)
            } else {
                let c = model_st.construct.iter().find(|c| c.name == axis_name)?;
                match &c.geom {
                    solidcraft_engine::doc::construct::ConstructGeom::Axis { origin, dir } => (*origin, dir.normalized().unwrap_or(Vec3::Z)),
                    _ => return None,
                }
            };
            let t = if occ == 0 { solidcraft_engine::doc::IDENTITY } else { solidcraft_engine::doc::joints::occurrence_world(&s.doc, occ) };
            let at = solidcraft_engine::doc::apply_point(&t, local_origin);
            let z = solidcraft_engine::doc::apply_vector(&t, local_dir).normalized().unwrap_or(Vec3::Z);
            ("", SnapPt { at, z, kind: SnapKind::EdgeMid, param: json!({"occurrence": occ, "axis": axis_name}) })
        }
        Sel::ConstructionPoint { name, .. } => {
            let c = model_st.construct.iter().find(|c| c.name == *name)?;
            let p = match &c.geom {
                solidcraft_engine::doc::construct::ConstructGeom::Point(p) => *p,
                _ => return None,
            };
            let comp = s.doc.feature(c.feature).map(|f| f.component).unwrap_or(0);
            let occ = if comp == 0 { 0 } else { s.doc.occurrence_of(comp).map(|o| o.id).unwrap_or(0) };
            let t = if occ == 0 { solidcraft_engine::doc::IDENTITY } else { solidcraft_engine::doc::joints::occurrence_world(&s.doc, occ) };
            let at = solidcraft_engine::doc::apply_point(&t, p);
            let z = solidcraft_engine::doc::apply_vector(&t, Vec3::Z).normalized().unwrap_or(Vec3::Z);
            ("", SnapPt { at, z, kind: SnapKind::Vertex, param: json!({"occurrence": occ, "point": pt(at), "z": pt(z)}) })
        }
        Sel::Face { body, index, point } => {
            let b = st.body(body)?;
            let faces = b.joint_faces().ok()?;
            let f = faces.iter().find(|f| f.index == *index)?;
            match f.plane_normal {
                Some(n) => (body.as_str(), SnapPt { at: f.centroid, z: n, kind: SnapKind::FaceCenter, param: json!({"face": pt(*point)}) }),
                None => {
                    let (at, z) = solidcraft_engine::doc::joints::round_face_end_near(&b.body, *index, *point).or_else(|| {
                        let c = solidcraft_engine::kernel::cylinder_face(&b.body, *index)
                            .or_else(|| solidcraft_engine::kernel::cylinder_face_at(&b.body, *point))?;
                        let sv = (*point - c.axis_point).dot(c.axis);
                        let (at, dir) = if (sv - c.start).abs() <= (c.end - sv).abs() { (c.start, -1.0) } else { (c.end, 1.0) };
                        Some((c.axis_point + c.axis * at, c.axis * dir))
                    })?;
                    (body.as_str(), SnapPt { at, z, kind: SnapKind::CircleCenter, param: json!({"circle": pt(*point)}) })
                }
            }
        }
        Sel::Edge { body, index, point } => {
            let b = st.body(body)?;
            let m = b.mesh();
            let e = m.edges.get(*index)?;
            let circle = solidcraft_engine::kernel::edge_circle(&b.body, *index).map(|ec| (ec.center, ec.axis.vec())).or_else(|| circle_of(e));
            match circle {
                Some((c, n)) => {
                    // The axis points out of the material: away from the faces' side.
                    let faces = m.edge_faces.get(*index).cloned().unwrap_or_default();
                    let out = faces.iter().filter_map(|f| face_normal_near(&m, *f, *point)).fold(Vec3::ZERO, |a, x| a + x);
                    let z = if out.dot(n) < 0.0 { -n } else { n };
                    // Its round end, kept by name so it follows the hole or boss as the part
                    // changes (a point where it has none).
                    (body.as_str(), SnapPt { at: c, z, kind: SnapKind::CircleCenter, param: json!({"circle": pt(c), "z": pt(z)}) })
                }
                None => {
                    let mid = polyline_mid(e);
                    let z = straight_edge_axis(e)
                        .or_else(|| m.edge_faces.get(*index).and_then(|fs| fs.first()).and_then(|f| face_normal_near(&m, *f, mid)))
                        .unwrap_or(Vec3::Z);
                    // Its middle, kept by the edge's name.
                    (body.as_str(), SnapPt { at: mid, z, kind: SnapKind::EdgeMid, param: json!({"edge": pt(mid), "z": pt(z)}) })
                }
            }
        }
        Sel::Vertex { body, point } => {
            // A woken centre (a flat face's, a round edge's) is kept by that face or edge, so it
            // follows the part as a pick of the face or edge does (#11231).
            if let Some(source) = centre_source(&st, body, *point) {
                return snap_of(s, &source);
            }
            // The corner of the edges meeting there, kept by their names, z along the part's +Z
            // as a point's is.
            let z = occurrence_of_body(s, body)
                .map_or(Vec3::Z, |o| solidcraft_engine::doc::apply_vector(&solidcraft_engine::doc::joints::occurrence_world(&s.doc, o), Vec3::Z));
            let mut param = json!({"edge": pt(*point), "corner": pt(*point), "z": pt(z)});
            // A woken point on a part that is no corner (an edge's middle, #11231) is kept by the
            // edge it lies on, so it follows that edge as a pick of the edge does.
            let tol = 1e-6 * (1.0 + point.len());
            if st
                .body(body)
                .is_some_and(|b| !b.mesh().edges.iter().any(|e| [e.first(), e.last()].into_iter().flatten().any(|q| q.dist(*point) <= tol)))
                && let Value::Object(m) = &mut param
            {
                m.remove("corner");
            }
            (body.as_str(), SnapPt { at: *point, z: Vec3::Z, kind: SnapKind::Vertex, param })
        }
        Sel::SketchPoint { id } => {
            // A sketch point's world position, its plane's normal as the joint's z, kept by its
            // sketch and id so it follows the sketch and parameter edits as the part changes.
            let (sketch, point) = match id.split_once(':') {
                Some((sketch, point)) => (sketch.parse().ok()?, point),
                None => (s.active_sketch?, id.as_str()),
            };
            let ss = st.sketch(sketch)?;
            let at = ss.plane.to_world(ss.sketch.point(ss.sketch.resolve_point(point)?)?);
            let z = ss.plane.normal();
            let mut snap = SnapPt { at, z, kind: SnapKind::Vertex, param: json!({"sketch": sketch, "point": point}) };
            // On the copy of its part the sketch is drawn at: a copy placed on top of it has the
            // same bodies there, and the point alone would find the first.
            let component = s.doc.feature(sketch).map_or(0, |f| f.component);
            if component != 0 {
                placed_on(&mut snap, &s.feature_path(component));
            }
            return Some(snap);
        }
        Sel::PlacedSketchPoint { sketch, id, path } => {
            // The same point on another copy of its part: where that copy has it, held by that copy.
            let (at, z) = st.placed_sketch_point(*sketch, path, id)?;
            let mut snap = SnapPt { at, z, kind: SnapKind::Vertex, param: json!({"sketch": *sketch, "point": id}) };
            placed_on(&mut snap, path);
            return Some(snap);
        }
        _ => return None,
    };
    // The placement picked on, so a part in a sub-assembly placed more than once is found on the
    // copy it was picked on (#11426).
    if let Some(path) = placement_of_body(s, body) {
        // A vertex's z is its part's own +Z, read from the design already.
        let directions: &[&str] = if matches!(sel, Sel::Vertex { .. }) { &[] } else { &["z"] };
        param_to_design(s, &mut snap.param, &path, directions);
        placed_on(&mut snap, &path);
    }
    Some(snap)
}

/// The points of a snap's `param`, and its `directions`, taken from where the placement `path`
/// shows to where the design has it ([`shown_to_design`]).
fn param_to_design(s: &Session, param: &mut Value, path: &[u64], directions: &[&str]) {
    let Some(to_design) = shown_to_design(s, path) else { return };
    let vec3 = solidcraft_engine::params::vec3;
    for key in ["face", "circle", "edge", "corner", "point", "on"] {
        if let Some(at) = param.get(key).and_then(vec3) {
            param[key] = pt(solidcraft_engine::doc::apply_point(&to_design, at));
        }
    }
    for key in directions {
        if let Some(d) = param.get(*key).and_then(vec3) {
            param[*key] = pt(solidcraft_engine::doc::apply_vector(&to_design, d));
        }
    }
}

/// `snap` held by the placement `path` (occurrence ids from the root), not the one found nearest
/// its point.
fn placed_on(snap: &mut SnapPt, path: &[u64]) {
    if let Value::Object(m) = &mut snap.param {
        m.insert("occurrence".into(), json!(path.last().copied().unwrap_or(0)));
        if !path.is_empty() {
            m.insert("path".into(), json!(path));
        }
    }
}

/// A pick in a joint origin input, given the woken snap points (#11227, #11476):
/// - an edge of the woken flat face is the face's point on it (a straight edge's middle, a
///   hole's centre), so it lies on the face as the face's other points do;
/// - a woken point that is its item's own snap (a hole's centre, an edge's middle, a face's
///   centre) stands for that item, or for a face of its body crossed on the way to its centre:
///   the joint keeps it by name, as a pick of the item itself would. Any other woken point (a
///   corner, an arc's end, a cylinder's far end) stays a point.
///
/// Only the woken item's own body counts: another body's point or edge there is that body's.
/// `snaps`: whether the dialog's active input takes joint snaps ([`takes_snaps`]). The caller
/// says so, because the overlay draws with the dialog held apart from `app`.
pub(crate) fn woken_pick(app: &SolveApp, snaps: bool, sel: Sel) -> Sel {
    use solidcraft_engine::snap::SnapKind as Kind;
    let woken = &app.viewport.woken;
    if !snaps {
        return sel;
    }
    if let Some(slot) = woken.slot(&sel) {
        return placement_of_body(&app.session, &slot.point.body).and_then(|path| slot.sketch_point(&app.session, &path)).unwrap_or(sel);
    }
    if let (Sel::Edge { body, .. }, Some(Sel::Face { body: face_body, .. })) = (&sel, woken.item.as_ref())
        && body == face_body
        && let Some(own) = picked_snap(app, &sel)
        && let Some(p) =
            woken.points.iter().find(|p| matches!(p.kind, Kind::Middle | Kind::Centre) && p.at.dist(own.at) <= 1e-4 * (1.0 + own.at.len()))
    {
        return Sel::Vertex { body: body.clone(), point: p.at };
    }
    let Sel::Vertex { body, point } = &sel else { return sel };
    let tol = 1e-4 * (1.0 + point.len());
    let of_body = |i: &&Sel| matches!(i, Sel::Edge { body: b, .. } | Sel::Face { body: b, .. } if b == body);
    if !woken.points.iter().any(|p| p.at.dist(*point) <= tol) {
        return sel;
    }
    // A picked axis midpoint is never the near end. In a far-from-origin
    // assembly the ordinary pick tolerance can span the whole cylinder.
    if woken.points.iter().any(|p| p.kind == Kind::AxisMiddle && p.at == *point && &p.body == body) {
        return sel;
    }
    // The rim's item, or a face of its body crossed on the way to its centre.
    [&woken.item, &woken.face]
        .into_iter()
        .flatten()
        .filter(of_body)
        .find(|item| picked_snap(app, item).is_some_and(|s| s.at.dist(*point) <= tol))
        .cloned()
        .unwrap_or(sel)
}

/// Whether a dialog's active input takes joint snaps (a joint's origin, a trace's point).
pub(crate) fn takes_snaps(d: &Dialog) -> bool {
    d.active_input().is_some_and(|i| i.accept == SNAPS)
}

/// The flat face or round edge of `body` whose centre is at `at`, if one is.
fn centre_source(st: &solidcraft_engine::doc::ModelState, body: &str, at: Vec3) -> Option<Sel> {
    let b = st.body(body)?;
    let near = |p: Vec3| p.dist(at) <= 1e-6 * (1.0 + at.len());
    let m = b.mesh();
    if let Some((i, e)) = m.edges.iter().enumerate().find(|(i, e)| {
        solidcraft_engine::kernel::edge_circle(&b.body, *i).map(|ec| ec.center).or_else(|| circle_of(e).map(|(c, _)| c)).is_some_and(near)
    }) {
        return Some(Sel::Edge { body: body.into(), index: i, point: *e.first()? });
    }
    let tol = (b.body.size() * 2e-3).max(1e-3);
    let f = b.body.faces(tol).ok()?.into_iter().find(|f| f.plane_normal.is_some() && near(f.centroid))?;
    Some(Sel::Face { body: body.into(), index: f.index, point: f.centroid })
}

/// Each pick's snap, measured once for the world state, design and open sketch it was measured in.
#[derive(Default)]
pub(crate) struct SnapMemo(std::sync::Mutex<Snaps>);

#[derive(Default)]
struct Snaps {
    world: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    doc: std::sync::Weak<solidcraft_engine::doc::Document>,
    active_sketch: Option<u64>,
    /// Least recently used first.
    snaps: Vec<(Sel, Option<SnapPt>)>,
}

/// Snaps kept: the picks, and the hovered items since the last one picked.
const SNAPS_KEPT: usize = 16;

/// [`snap_of`] from the app's memo while the world it was measured in stands.
pub(crate) fn picked_snap(app: &SolveApp, sel: &Sel) -> Option<SnapPt> {
    let s = &app.session;
    let Ok(mut memo) = app.snaps.0.lock() else { return snap_of(s, sel) };
    let world = std::sync::Arc::downgrade(&crate::open_meshing::session_world(s));
    let doc = std::sync::Arc::downgrade(&s.doc);
    if !(memo.world.ptr_eq(&world) && memo.doc.ptr_eq(&doc) && memo.active_sketch == s.active_sketch) {
        *memo = Snaps { world, doc, active_sketch: s.active_sketch, snaps: Vec::new() };
    }
    if let Some(i) = memo.snaps.iter().position(|(x, _)| x == sel) {
        let hit = memo.snaps.remove(i);
        let snap = hit.1.clone();
        memo.snaps.push(hit);
        return snap;
    }
    let snap = snap_of(s, sel);
    if memo.snaps.len() >= SNAPS_KEPT {
        memo.snaps.remove(0);
    }
    memo.snaps.push((sel.clone(), snap.clone()));
    snap
}

/// Where a woken point picked in a joint origin input came from: a corner, edge
/// middle or hole centre on a flat face (#11476), or a point halfway along a
/// cylinder and the direction of its axis. `None` for the flat face's own centre
/// (that one is picked as the face, [`woken_pick`]). `snaps`: the active input takes joint
/// origins (the caller knows: the overlay holds the dialog apart from `app`).
pub(crate) fn face_point_source(
    app: &SolveApp,
    snaps: bool,
    sel: &Sel,
) -> Option<(solidcraft_engine::snap::SnapKind, solidcraft_engine::snap::SnapSource)> {
    use solidcraft_engine::snap::SnapKind as Kind;
    let Sel::Vertex { body, point } = sel else { return None };
    let woken = &app.viewport.woken;
    if snaps && let Some(slot) = woken.slot(sel) {
        return Some((Kind::Middle, slot.source.clone()));
    }
    let middle = woken.points.iter().any(|p| p.kind == Kind::AxisMiddle && p.at == *point && &p.body == body);
    let source = if middle { woken.face.as_ref().or(woken.item.as_ref()) } else { woken.item.as_ref() };
    let item = source.filter(|i| snaps && matches!(i, Sel::Face { body: owner, .. } if owner == body))?;
    let tol = 1e-4 * (1.0 + point.len());
    let scratch = crate::viewport::interaction_session(app);
    solidcraft_engine::snap::placement_points_from(scratch.as_ref().unwrap_or(&app.session), item)
        .into_iter()
        .find(|(p, from)| {
            let eligible = if middle { p.kind == Kind::AxisMiddle } else { matches!(p.kind, Kind::End | Kind::Middle | Kind::Centre) };
            eligible && from.normal.is_some() && p.at.dist(*point) <= tol
        })
        .map(|(p, from)| (p.kind, from))
}

/// A face's corner, edge middle or hole centre as a joint origin that lies on the face: z along
/// the face's outward normal, the face, edge and corner kept by name (`joint.create`'s `edge`
/// with `on` and no `z`; a hole's `circle`).
fn face_tied(s: &Session, sel: &Sel, kind: solidcraft_engine::snap::SnapKind, from: &solidcraft_engine::snap::SnapSource) -> Option<SnapPt> {
    use solidcraft_engine::snap::SnapKind as Kind;
    let Sel::Vertex { body, point } = sel else { return None };
    let (face, normal) = (from.face?, from.normal?);
    let (kind, param) = match kind {
        Kind::End => (SnapKind::Vertex, json!({"edge": pt(from.edge?), "corner": pt(*point), "on": pt(face)})),
        // A slot middle belongs to one opening. Keep the pick when its faces lack exact names.
        Kind::Middle if from.edge.is_none() => {
            let mut param = json!({"point": pt(*point), "z": pt(normal)});
            if let Some(names) = from.slot_names(s, body) {
                param["slot_faces"] = json!(names);
            }
            (SnapKind::Vertex, param)
        }
        Kind::Middle => (SnapKind::EdgeMid, json!({"edge": pt(from.edge?), "on": pt(face)})),
        // No physical edge or rim through the middle. Preserve the point and the cylinder
        // direction in this placement, without retargeting the joint to an end.
        Kind::AxisMiddle => (SnapKind::Vertex, json!({"point": pt(*point), "z": pt(normal)})),
        Kind::Centre => (SnapKind::CircleCenter, json!({"circle": pt(*point), "z": pt(normal)})),
        _ => return None,
    };
    let mut snap = SnapPt { at: *point, z: normal, kind, param };
    if let Some(path) = placement_of_body(s, body) {
        param_to_design(s, &mut snap.param, &path, &["z"]);
        placed_on(&mut snap, &path);
    }
    Some(snap)
}

/// The snap an input's pick stands for: tied to the face it came from when a hovered face
/// offered it ([`SelInput::from_face`]), else the pick's own snap ([`picked_snap`]).
pub fn snap_in(app: &SolveApp, input: &SelInput, sel: &Sel) -> Option<SnapPt> {
    input
        .from_face
        .iter()
        .find(|(x, ..)| x == sel)
        .and_then(|(_, kind, from)| face_tied(&app.session, sel, *kind, from))
        .or_else(|| picked_snap(app, sel))
}

/// The snap under the pointer in a joint origin input: tied to the hovered face when the face
/// offered it, else the pick's own snap ([`picked_snap`]).
fn snap_hovered(app: &SolveApp, sel: &Sel) -> Option<SnapPt> {
    if let Some((kind, from)) = face_point_source(app, true, sel) {
        // Woken points and their provenance already belong to the displayed pose.
        let scratch = crate::viewport::interaction_session(app);
        if let Some(snap) = face_tied(scratch.as_ref().unwrap_or(&app.session), sel, kind, &from) {
            return Some(snap);
        }
    }
    let authored = authored_hover(app, sel);
    picked_snap(app, &authored).map(|snap| placed_snap(app, &authored, snap))
}

// ---- Offset X and Offset Y (#23822) ----
//
// A joint keeps its lateral offsets along side A's own frame (`Joint::offset_frame_a`), whose x
// is whatever `any_perp` gives for the picked face. The dialog shows them along world axes
// instead: Offset X and Y are where Component 1's origin sits from Component 2's, along world X
// and Y laid onto the joint's plane. It turns them into A's frame when it sends them and back
// when Edit Joint opens, so what a joint keeps (and where saved designs put their parts) is
// unchanged.

/// The world directions Offset X and Offset Y go along on a joint plane with normal `n`: world X
/// and Y laid onto the plane, with world Z in place of the one the normal is closest to
/// (solidcore's `query::joint_offset::offset_axes`). `None` for a normal that is no direction.
pub(crate) fn offset_axes(n: Vec3) -> Option<[Vec3; 2]> {
    let [u, v] = solidcraft_kernel::joint_offset::joint_offset_axes([n.x, n.y, n.z]).ok()?;
    Some([Vec3::new(u[0], u[1], u[2]), Vec3::new(v[0], v[1], v[2])])
}

/// How Offset X and Y become the joint's own offsets: `frame = m · shown` (solidcore's
/// `query::joint_offset::offset_map`). `a` is side A's solved frame in the world (its axes don't
/// depend on the offsets: they only move A's point within its plane); `sign` is -1 when side A
/// is the dialog's Component 2.
fn offset_map(a: &[[f64; 4]; 4], sign: f64) -> Result<[[f64; 2]; 2], String> {
    solidcraft_kernel::joint_offset::joint_offset_map(a, sign).map_err(|e| e.to_string())
}

/// The map's inverse (`shown = m⁻¹ · frame`); `None` when it has none.
fn offset_unmap(m: &[[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    (det.abs() > 1e-9).then(|| [[m[1][1] / det, -m[0][1] / det], [-m[1][0] / det, m[0][0] / det]])
}

/// Where each output of the map is one input either way round (a joint plane square to a world
/// axis): per output, that input and its sign. Then expressions can be kept as typed.
fn offset_swap(m: &[[f64; 2]; 2]) -> Option<[(usize, f64); 2]> {
    let one = |row: &[f64; 2]| -> Option<(usize, f64)> {
        let near = |v: f64, to: f64| (v - to).abs() < 1e-9;
        match (near(row[0].abs(), 1.0) && near(row[1], 0.0), near(row[0], 0.0) && near(row[1].abs(), 1.0)) {
            (true, false) => Some((0, row[0].signum())),
            (false, true) => Some((1, row[1].signum())),
            _ => None,
        }
    };
    Some([one(&m[0])?, one(&m[1])?]).filter(|r| r[0].0 != r[1].0)
}

/// `text` with the sign `s`: as typed, or negated (`-(…)`, undoing one already there).
pub(crate) fn signed_text(text: &str, s: f64) -> String {
    let t = text.trim();
    if t.is_empty() {
        return "0".into();
    }
    if s > 0.0 {
        return t.into();
    }
    match t.strip_prefix("-(").and_then(|r| r.strip_suffix(')')).filter(|inner| !inner.contains(['(', ')'])) {
        Some(inner) => inner.trim().into(),
        None => format!("-({t})"),
    }
}

/// A plain zero (`0`, `0 mm`, blank), not an expression that is zero now.
fn plain_zero(text: &str) -> bool {
    let t = text.trim();
    t.is_empty() || plain_number(t).is_some_and(|v| v == 0.0)
}

/// The value of a plain number with an optional unit word (`10`, `2.5 mm`, `-1 in`); `None` for
/// an expression.
fn plain_number(text: &str) -> Option<f64> {
    let t = text.trim();
    let (number, unit) = t.split_at(t.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(t.len()));
    let unit_only = unit.trim().chars().all(|c| c.is_ascii_alphabetic() || c == '"' || c == '\'');
    if unit_only { number.parse::<f64>().ok() } else { None }
}

/// The joint's own `offset_x` and `offset_y` for Offset X and Y shown as `texts` (worth
/// `values`). Where each of A's axes is one world axis they are the texts as typed (or negated).
/// Elsewhere, when a text is an expression, each is that row of the map as an expression (say
/// `0.7071067811865476 * (gap)` on a part turned 45 degrees about Z), so the joint still follows
/// its parameters; plain numbers give the values.
fn frame_offsets(m: &[[f64; 2]; 2], texts: [&str; 2], values: [f64; 2]) -> [Value; 2] {
    if let Some(swap) = offset_swap(m) {
        return swap.map(|(i, s)| if plain_zero(texts[i]) { json!(0.0) } else { json!(signed_text(texts[i], s)) });
    }
    if texts.iter().all(|t| t.trim().is_empty() || plain_number(t).is_some()) {
        return std::array::from_fn(|r| json!(m[r][0] * values[0] + m[r][1] * values[1]));
    }
    std::array::from_fn(|r| {
        let terms: Vec<String> = (0..2)
            .filter(|&i| m[r][i].abs() > 1e-12 && !plain_zero(texts[i]))
            .map(
                |i| if (m[r][i].abs() - 1.0).abs() < 1e-12 { signed_text(texts[i], m[r][i]) } else { format!("{} * ({})", m[r][i], texts[i].trim()) },
            )
            .collect();
        if terms.is_empty() { json!(0.0) } else { json!(terms.join(" + ")) }
    })
}

/// A `solved_a_frame` kept with the design it was found in: by session, revision, command and
/// the design itself, as the live preview asks for it every frame.
struct SolvedA {
    key: String,
    design: std::sync::Weak<solidcraft_engine::doc::Document>,
    frame: Result<[[f64; 4]; 4], String>,
}

thread_local! {
    /// The last `solved_a_frame`: typing an offset doesn't change it.
    static SOLVED_A: std::cell::RefCell<Option<SolvedA>> = const { std::cell::RefCell::new(None) };
}

/// Side A's frame in the world once the joint `id` (or, with `None`, the joint `cmd` makes) has
/// placed its parts without lateral offsets, from the command run on a copy of the session.
fn solved_a_frame(s: &Session, cmd: &str, p: &Value, id: Option<u64>) -> Result<[[f64; 4]; 4], String> {
    let mut p = p.clone();
    p["offset_x"] = json!(0.0);
    p["offset_y"] = json!(0.0);
    let key = format!("{}:{}:{cmd}:{p}", s.uid, s.revision);
    let same = |c: &SolvedA| c.key == key && c.design.upgrade().is_some_and(|d| std::sync::Arc::ptr_eq(&d, &s.doc));
    if let Some(found) = SOLVED_A.with(|c| c.borrow().as_ref().filter(|c| same(c)).map(|c| c.frame.clone())) {
        return found;
    }
    let found = solve_a_frame(s, cmd, &p, id);
    SOLVED_A.with(|c| *c.borrow_mut() = Some(SolvedA { key, design: std::sync::Arc::downgrade(&s.doc), frame: found.clone() }));
    found
}

fn solve_a_frame(s: &Session, cmd: &str, p: &Value, id: Option<u64>) -> Result<[[f64; 4]; 4], String> {
    let mut scratch = s.scratch();
    scratch.execute(cmd, p).map_err(|e| e.to_string())?;
    let joints = &scratch.doc.assembly.joints;
    let j = match id {
        Some(id) => joints.iter().find(|j| j.id == id),
        None => joints.iter().max_by_key(|j| j.id),
    };
    let j = j.ok_or("the joint was not made")?;
    scratch.doc.origin_world(&scratch.model.state(), &j.a).map_err(|e| e.to_string())
}

/// Edit Joint: a joint's offsets as Offset X and Y show them, as expressions where they can be
/// kept so; `None` when side A's frame can't be found (the dialog then shows them as kept).
fn shown_offsets(app: &SolveApp, j: &solidcraft_engine::doc::joints::Joint) -> Option<[String; 2]> {
    let doc = &app.session.doc;
    let m = offset_map(&doc.origin_world(&app.session.model.state(), &j.a).ok()?, 1.0).ok()?;
    let exprs = [j.exprs.offset_x.as_deref(), j.exprs.offset_y.as_deref()];
    if let Some(swap) = offset_swap(&m) {
        // frame[r] = s · shown[i] with s = ±1, so shown[i] = s · frame[r].
        let mut out: [String; 2] = Default::default();
        for (r, (i, s)) in swap.into_iter().enumerate() {
            let text = exprs[r].map_or_else(|| crate::length_input::model(doc, j.offset_xy[r]), str::to_string);
            out[i] = if plain_zero(&text) { text } else { signed_text(&text, s) };
        }
        return Some(out);
    }
    let inv = offset_unmap(&m)?;
    Some(std::array::from_fn(|i| crate::length_input::model(doc, inv[i][0] * j.offset_xy[0] + inv[i][1] * j.offset_xy[1])))
}

// ---- rows ----

/// Keep the repair message beside the picks. Changing from a component to an
/// alignment hides the snap controls and must not scroll the message out of view.
pub(crate) fn joint_error_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { return };
    refresh_lost_sides(&app.session, f, &d.inputs);
    for (i, line) in joint_error_lines(app, f).iter().enumerate() {
        let target = format!("dialog:joint_error_{i}");
        host.show([Field::error_status(&format!("joint_error_{i}"), line).target(&target)]);
    }
}

/// The dialog's own rows (after the selection inputs); true when Enter was pressed in a value.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Asm, inputs: &mut Vec<SelInput>, active: &mut usize) -> bool {
    let mut enter = false;
    // The dialog is temporarily taken out of app while its rows are drawn.
    // Use the form itself, just as the preview does when the dialog is present.
    let offset_draft = matches!(&*k, Asm::Joint(f) if unfinished_offset(app, f, |id| host.editing_value(id)));
    let problem = joint_problem(app, k, inputs, offset_draft);
    match k {
        Asm::FromBodies { history } => {
            let mut select_all = false;
            host.show([
                Field::hint("body_hint", tr!(app, "ui.components_from_bodies_hint")),
                Field::action("select_all", tr!(app, "ui.select_all"), true, &mut select_all),
                Field::toggle("history", tr!(app, "ui.components_from_bodies_history"), history)
                    .with_help(tr!(app, "ui.components_from_bodies_history_hint")),
            ]);
            if select_all && let Some(input) = inputs.first_mut() {
                // Transfers take definition names, rather than the names of repeated placements.
                input.items = app.session.model.state().bodies.iter().map(|body| Sel::Body { name: body.name.clone() }).collect();
                *active = 0;
            }
        }
        Asm::NewComponent { name, activate } => {
            enter |= host.show([
                Field::text("name", "Name", name, solidcraft_ui_text::tr_label("Component1")),
                Field::section("component_options", "Options", true, vec![Field::toggle("activate", "Activate", activate)]),
            ]);
        }
        Asm::Joint(f) => {
            let picked = sel_items(inputs, 0);
            keep_held_whole_picks(&mut f.whole_components, picked);
            // As-built: exactly two components picked, the position comes next. Counted as OK
            // counts them: a component with two bodies, or with a sub-component, is one. With more,
            // Components stays active so one can be taken out there (#23704).
            if f.as_built && *active == 0 && occurrences(&app.session, picked, &f.whole_components).len() == 2 {
                *active = 1;
            }
            // Picks that make no joint say why, under them, and offer the way out (#1239).
            if let Some((why, bodies)) = problem {
                let mut from_bodies = false;
                host.show([Field::warning("joint_problem", &why)]);
                if !bodies.is_empty() {
                    host.show([Field::action("from_bodies", tr!("cmd.component_from_bodies"), true, &mut from_bodies)
                        .with_help(tr!("joint.from_bodies_hint"))]);
                }
                if from_bodies {
                    let _ = app.run("component.from_bodies", json!({ "bodies":bodies }));
                }
            } else if let Some(held) = grounded_sides(app, f, inputs) {
                // Both picked parts are grounded: the joint would move neither (#12867). Say so,
                // and offer to unground the second, so the preview shows the joint placing it.
                let mut unground = false;
                let label = tr!("joint.unground_part", occurrence = &held.name);
                host.show([Field::hint("both_grounded", &held.why), Field::action("unground", &label, true, &mut unground).target("joint:unground")]);
                if unground {
                    let _ = app.run("occurrence.ground", json!({ "occurrence":held.occurrence,"grounded":false }));
                }
            }
            if f.editing.is_none() && !f.as_built {
                host.show([
                    Field::toggle("match_faces", "joint.match_faces", &mut f.match_faces).with_help(tr!(app, "joint.match_faces_help")),
                    Field::toggle("animate_placement", "joint.animate_placement", &mut f.animate_placement)
                        .with_help(tr!(app, "joint.animate_placement_help")),
                ]);
                app.joint_match_faces = f.match_faces;
            }
            let face_match = f.matched_face_kind(app, inputs);
            if let Some(kind) = face_match {
                f.before_face_match.get_or_insert(f.kind);
                if let Some(index) = TYPES.iter().position(|name| JointKind::parse(name) == Some(kind)) {
                    f.select_kind(index, &app.session.doc);
                }
            } else if let Some(previous) = f.before_face_match.take() {
                f.select_kind(previous, &app.session.doc);
            }
            let mut selected = f.kind;
            let mut labels = TYPE_LABELS;
            if face_match == Some(JointKind::LineOnPlane) {
                labels[selected] = "constrain.rule_tangent";
            }
            host.show([Field::choice("jt_type", "Type", &mut selected, &labels).enabled(face_match.is_none())]);
            if face_match.is_none() {
                kind_icons(host, &mut selected);
                f.select_kind(selected, &app.session.doc);
            }
            let hint = f.unnamed(&app.session.doc);
            enter |= host.show([Field::text("name", "Name", &mut f.name, &hint)]);
            f.fit_limits(&app.session.doc);
            if let Some(kind) = face_match {
                if matches!(kind, JointKind::Planar | JointKind::LineOnPlane) {
                    enter |= host.show([Field::expr("joint_offset_z", "ui.offset", &mut f.offset[2], "")]);
                }
                host.show([
                    Field::toggle("flip", "Flip", &mut f.flip),
                    Field::toggle("capture_position", "joint.capture_position", &mut f.capture_position),
                ]);
            } else if !f.as_built {
                let base = f.alignment_base();
                let selected = f
                    .alignment_order
                    .iter()
                    .enumerate()
                    .find_map(|(row, side)| (f.alignment[*side].is_some() || !sel_items(inputs, row + base).is_empty()).then_some(*side));
                let mut reverse = f.reverse_alignment[0] ^ f.reverse_alignment[1];
                let previous = reverse;
                host.show([Field::toggle("invert_alignment", "dialog.invert_alignment", &mut reverse)
                    .enabled(selected.is_some())
                    .target("dialog:invert-alignment")]);
                if previous != reverse
                    && let Some(side) = selected
                {
                    f.reverse_alignment[side] = !f.reverse_alignment[side];
                }
                if let Some(problem) = f.alignment_origin_problem {
                    host.show([Field::hint("alignment_problem", solidcraft_ui_text::tr_by_id(problem))]);
                }
                enter |= host.show([Field::expr("angle", "Angle", &mut f.angle, "").enabled(!f.keep_in_place)]);
                let mut turn = false;
                host.show([Field::action("angle_quarter_turn", "+90°", !f.keep_in_place, &mut turn)]);
                if turn {
                    f.angle = quarter_turn(&f.angle);
                }
                let lateral = f.lateral_offsets(&app.session.doc);
                let offsets = JOINT_OFFSETS
                    .into_iter()
                    .zip(&mut f.offset)
                    .enumerate()
                    .filter(|(axis, _)| lateral || *axis == 2)
                    .map(|(_, ((id, label), v))| {
                        let field = Field::expr(id, label, v, "");
                        if lateral { field.with_help(tr!(app, "ui.joint_offset_axes_hint")) } else { field }
                    })
                    .collect();
                enter |= host.show([Field::section("joint_position", "Position", false, offsets)
                    .reveal(std::mem::take(&mut f.show_position))
                    .enabled(!f.keep_in_place)]);
                let turns = f.joint_kind() == JointKind::Revolute;
                let was_between = f.between_faces;
                let [b0, b1] = &mut f.between_faces;
                let mut options = vec![Field::toggle("flip", "Flip", &mut f.flip)];
                if turns {
                    options.push(Field::toggle("reverse", "Reverse Direction", &mut f.reverse));
                }
                if f.editing.is_some() {
                    options.push(Field::toggle("keep_in_place", "joint.keep_in_place", &mut f.keep_in_place));
                } else {
                    options.push(Field::toggle("capture_position", "joint.capture_position", &mut f.capture_position));
                }
                options.extend([
                    Field::toggle("hover", "dialog.preview_alignment_on_hover", &mut f.preview_alignment_on_hover),
                    Field::toggle("between_first", "joint.side_1_between_faces", b0),
                    Field::toggle("between_second", "joint.side_2_between_faces", b1),
                ]);
                host.show([Field::section("joint_options", "Options", true, options)]);
                if was_between != f.between_faces {
                    sync_joint_side_inputs(app, was_between, f, inputs, active);
                }
            }
            let kind = f.joint_kind();
            if kind != JointKind::Rigid {
                let mut toggle_animation = false;
                let label = if f.animate { tr!("ui.joint_stop") } else { tr!("ui.joint_play") };
                host.show([Field::action("animate", label, true, &mut toggle_animation)
                    .target("dialog:Animate")
                    .with_help(solidcraft_ui_text::tr_label("Play the joint's motion in the view"))]);
                if toggle_animation {
                    f.animate = !f.animate;
                }
                if f.editing.is_some() {
                    poll_limit_search(app, host, f, inputs);
                }
                let keys: Vec<_> = kind
                    .dofs()
                    .iter()
                    .map(|name| {
                        (
                            format!("{} limits", capital(name)),
                            format!("{name}_limits"),
                            format!("{name}_min"),
                            format!("{name}_max"),
                            format!("{name}_note"),
                        )
                    })
                    .collect();
                let mut limits = Vec::new();
                for (i, ((on, lo, hi), (label, key, min, max, note_key))) in f.limits.iter_mut().zip(&keys).enumerate() {
                    let enabled = *on;
                    limits.push(Field::toggle(key, label, on));
                    if enabled {
                        limits.push(Field::expr(min, "  Minimum", lo, ""));
                        limits.push(Field::expr(max, "  Maximum", hi, ""));
                    }
                    if let Some(note) = f.found.get(i).filter(|note| !note.is_empty()) {
                        limits.push(Field::hint(note_key, note));
                    }
                }
                let mut search_action = false;
                let searching = f.search.is_some();
                if f.editing.is_some() {
                    if searching {
                        limits.push(Field::hint("finding", tr!("joint.finding_limits")));
                    }
                    limits.push(
                        Field::action("find_limits", if searching { tr!("ui.cancel") } else { tr!("joint.find_limits") }, true, &mut search_action)
                            .with_help(tr!("joint.find_limits_hint")),
                    );
                    if let Some(note) = &f.found_note {
                        limits.push(Field::hint("limit_result", note));
                    }
                }
                let reveal = std::mem::take(&mut f.show_limits);
                let limits = [Field::section("joint_limits", "Limits", false, limits).reveal(reveal)];
                enter |=
                    if reveal || f.limits_first_frame.is_some() { host.show_in_view(limits, &mut f.limits_first_frame) } else { host.show(limits) };
                if search_action && let Some(id) = f.editing {
                    if searching {
                        f.search = None;
                    } else {
                        find_limits(app, f, id, inputs);
                    }
                }
                if f.editing.is_some() {
                    let labels = ["Effort", "Velocity", "Damping", "Friction"];
                    let keys: Vec<_> = kind.dofs().iter().map(|name| (capital(name), labels.map(|field| format!("{name}_{field}")))).collect();
                    let mut fields = Vec::new();
                    for (i, (row, (name, ids))) in f.dynamics.iter_mut().zip(&keys).enumerate() {
                        fields.push(Field::hint(name, name));
                        let units = if kind.is_angle(i) { ["N m", "rad/s", "N m s/rad", "N m"] } else { ["N", "m/s", "N s/m", "N"] };
                        for (((id, label), value), unit) in ids.iter().zip(labels).zip(row.iter_mut()).zip(units) {
                            fields.push(Field::text(id, label, value, unit));
                        }
                    }
                    enter |= host.show([Field::section("joint_dynamics", "Dynamics", false, fields)]);
                }
            } else {
                f.show_limits = false;
                f.limits_first_frame = None;
                f.animate = false;
            }
            if f.animate {
                play_on(app, host, &mut f.phase, 3.0, 48.0);
            }
        }
        Asm::JointOrigin { name, frame, .. } => {
            // Its Mode stands above the picks it chooses (`joint_origin_mode_row`).
            enter |= host.show([
                Field::text("origin_name", "Name", name, solidcraft_ui_text::tr_label("Joint Origin1")),
                Field::toggle("robot_frame", "Export as a robot frame", frame),
            ]);
        }
        Asm::RigidGroup { whole_components } => {
            keep_held_whole_picks(whole_components, sel_items(inputs, 0));
        }
        Asm::Drive { joint, values, drafts, focus } => {
            let s = &app.session;
            let list = drivable(s);
            // A rigid, suppressed, or fully constrained (0 DOF) joint cannot be driven: say why,
            // and offer Edit Joint / Edit Constraint when applicable (#6981). Nothing is driven
            // (no preview, OK stays off) until a drivable joint is chosen.
            let blocked = s
                .doc
                .assembly
                .joints
                .get(*joint)
                .filter(|_| !list.contains(joint))
                .map(|j| (j.id, drive_blocked_message(j), j.suppressed, j.constraint.is_some()));
            if let Some((id, why, suppressed, is_constraint)) = &blocked {
                let mut edit = false;
                host.show([Field::hint("drive_blocked", why)]);
                if !suppressed {
                    let label = if *is_constraint { tr!("cmd.assembly_constraint_edit") } else { solidcraft_ui_text::tr_label("Edit Joint") };
                    host.show([Field::action("edit_joint", label, true, &mut edit).target("drive:edit_joint")]);
                }
                if edit
                    && let Some(dialog) = open_joint(app, *id)
                    && let Kind::Assembly(e) = dialog.kind
                {
                    *k = e;
                    *inputs = dialog.inputs;
                    *active = dialog.active;
                    return false;
                }
            }
            if list.is_empty() {
                if blocked.is_none() {
                    host.show([Field::hint("drive_empty", drive_empty_message(s))]);
                }
                return false;
            }
            let labels: Vec<String> = list.iter().filter_map(|i| s.doc.assembly.joints.get(*i)).map(|j| joint_choice(&j.name, j.kind)).collect();
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            // On a non-drivable joint the box shows none of the drivable joints until one is chosen.
            let mut pos = list.iter().position(|i| i == joint).unwrap_or(list.len());
            host.show([Field::choice("drv_joint", "Joint", &mut pos, &refs)]);
            if let Some(&pick) = list.get(pos)
                && (pick != *joint || values.is_empty())
            {
                if pick != *joint
                    && let Some(previous) = s.doc.assembly.joints.get(*joint)
                {
                    drafts.insert(previous.id, std::mem::take(values));
                }
                *joint = pick;
                *values = s.doc.assembly.joints.get(pick).and_then(|next| drafts.remove(&next.id)).unwrap_or_else(|| current_values(s, pick));
            }
            if !list.contains(joint) {
                return false;
            }
            let Some(j) = s.doc.assembly.joints.get(*joint).cloned() else { return false };
            for (i, v) in values.iter_mut().enumerate() {
                let angle = j.kind.is_angle(i);
                let unit_kind = if angle { ValueKind::Angle } else { ValueKind::Length };
                let name = j.kind.dofs().get(i).copied().unwrap_or("value");
                let label = capital(name);
                let key = format!("drive_{}_{}", j.id, name);
                enter |= if i == 0 {
                    host.show([Field::control(&key, Control::FocusedExpression { id: "sc_drive_value", label: &label, value: v, select_all: focus })])
                } else {
                    host.show([Field::expr(&key, &label, v, "")])
                };
                // A slider over the limits (or a turn, or ±100 mm).
                let (lo, hi) = match j.limits.get(i).copied().flatten() {
                    Some((a, b)) => (a.min(b), a.max(b)),
                    None if angle => (-std::f64::consts::PI, std::f64::consts::PI),
                    None => (-100.0, 100.0),
                };
                let cur = crate::length_input::eval(&s.doc, v, unit_kind).ok().filter(|x| x.is_finite()).unwrap_or(0.0);
                let (mut shown, scale) = if angle { (cur.to_degrees(), 1f64.to_degrees()) } else { (cur, 1.0) };
                let slider = format!("{key}_slider");
                host.scrub_source(&slider, v, |host| {
                    let mut changed = false;
                    host.show([Field::control(
                        &slider,
                        Control::Scrub {
                            value: &mut shown,
                            range: lo * scale..=hi * scale,
                            target: &format!("drive_slider:{i}"),
                            changed: &mut changed,
                        },
                    )]);
                    changed.then(|| if angle { format!("{shown:.1} deg") } else { crate::length_input::model(&s.doc, shown) })
                });
                // The slider's range: the joint's limits, or the default span when it has none.
                let limited = j.limits.get(i).copied().flatten().is_some();
                let fmt = |x: f64| {
                    if !angle {
                        return crate::prefs::show_mm(app, x, 1);
                    }
                    let (x, unit) = (x.to_degrees(), "°");
                    if x.fract().abs() < 1e-6 { format!("{x:.0}{unit}") } else { format!("{x:.1}{unit}") }
                };
                let range_text = format!("{} … {}{}", fmt(lo), fmt(hi), if limited { "  (limits)" } else { "  (no limits)" });
                host.show([Field::hint(&format!("{key}_range"), &range_text)]);
            }
            // The preview drove the joint: where it stopped short, and why (a closed loop or a
            // contact set), so the values asked for are not taken for where it is.
            if let Some(why) = app.preview.stopped.as_ref().and_then(drive_stop) {
                host.show([Field::hint("drive_stopped", &why)]);
            }
            // The moved parts' old place, drawn as a ghost; remembered between uses (#5905).
            host.show([Field::toggle("drive_ghost", "Show ghost", &mut app.preferences.drive_joints_ghost)]);
        }
        Asm::MotionLink { a, b, ia, ib, ratio, offset, drafts, .. } => {
            let s = &app.session;
            let joints = &s.doc.assembly.joints;
            let moving = movable(s);
            if moving.len() < 2 {
                host.show([Field::hint("motion_link_joints", solidcraft_ui_text::tr_label("needs two joints"))]);
                return false;
            }
            let labels: Vec<_> = moving.iter().filter_map(|&i| joints.get(i).map(|j| j.name.as_str())).collect();
            let roles = |a: usize, ia: usize, b: usize, ib: usize| Some([(joints.get(a)?.id, ia), (joints.get(b)?.id, ib)]);
            let previous = roles(*a, *ia, *b, *ib);
            for (l, sel, idx, id) in [("Joint 1", &mut *a, &mut *ia, "ml_a"), ("Joint 2", &mut *b, &mut *ib, "ml_b")] {
                let mut selected = moving.iter().position(|n| n == sel).unwrap_or(labels.len());
                host.show([Field::choice(id, l, &mut selected, &labels)]);
                if let Some(&next) = moving.get(selected)
                    && next != *sel
                {
                    *sel = next;
                    *idx = 0;
                }
                let dofs = joints.get(*sel).map(|j| j.kind.dofs()).unwrap_or(&[]);
                if dofs.len() > 1 {
                    let caps: Vec<_> = dofs.iter().map(|d| capital(d)).collect();
                    let refs: Vec<_> = caps.iter().map(String::as_str).collect();
                    host.show([Field::choice(&format!("{id}_i"), "  Value", idx, &refs)]);
                } else {
                    *idx = 0;
                }
            }
            let current = roles(*a, *ia, *b, *ib);
            if current != previous {
                if let Some(old) = previous {
                    drafts.insert(old, (std::mem::take(ratio), std::mem::take(offset)));
                }
                (*ratio, *offset) = current.and_then(|key| drafts.remove(&key)).unwrap_or_else(|| ("1".into(), "0".into()));
            }
            let scope = format!("{}_{}_{}_{}", *a, *ia, *b, *ib);
            enter |= host
                .show([Field::expr(&format!("ratio_{scope}"), "Ratio", ratio, ""), Field::expr(&format!("offset_{scope}"), "Offset", offset, "")]);
        }
        Asm::Coupling(f) => enter |= crate::dialogs_coupling::rows(app, host, f, inputs),
        Asm::Cam(f) => enter |= crate::dialogs_coupling::cam::rows(app, host, f, inputs),
        Asm::Constrain(f) => enter |= crate::dialogs_constrain::rows(app, host, f, inputs, active),
        Asm::Interference { result, overlaps, of, clearance, check, decide, design } => {
            let picked: Vec<Sel> = inputs.first().map(|i| i.items.clone()).unwrap_or_default();
            if let Some(c) = check.take() {
                match c.reply.lock().map(|mut r| r.take()).map_err(|_| ()) {
                    Ok(None) => {
                        *check = Some(c);
                        host.request_frame_after(std::time::Duration::from_millis(100));
                    }
                    // Done: shown unless the design changed meanwhile (a script, the control
                    // channel, undo). A poisoned lock (its thread panicked) leaves nothing.
                    Ok(Some((r, o))) => {
                        if still_shown(&c.design, app) {
                            (*result, *overlaps, *of, *design) = (Some(r), o, c.of, c.design);
                            decide.clearance = c.clearance;
                        }
                        host.request_frame_after(std::time::Duration::ZERO);
                    }
                    Err(()) => {}
                }
            }
            // A result for a design since changed (undo, a script, an agent) is dropped with its
            // shapes, as Socket Reach's: Compute runs it again.
            if result.is_some() && !still_shown(design, app) {
                (*result, *overlaps) = (None, Vec::new());
            }
            enter |= host.show([Field::expr("clearance", "Clearance", clearance, "")]);
            let mut action = false;
            let label = if let Some(started) = check.as_ref().map(|c| c.started) {
                let seconds = ((crate::now_ms() - started) / 1000.0).floor().max(0.0);
                host.show([Field::hint("interference_running", &tr!("dialog.computing", seconds = &format!("{seconds:.0}")))]);
                tr!("ui.cancel")
            } else if result.is_some() && *of != picked {
                tr!("dialog.compute_again")
            } else {
                tr!("dialog.compute")
            };
            host.show([Field::action("interference_check", label, true, &mut action)]);
            if action {
                if check.is_some() {
                    *check = None;
                } else {
                    (*result, *overlaps) = (None, Vec::new());
                    *check = Some(interference(app, &picked, clearance));
                }
                host.request_frame_after(std::time::Duration::ZERO);
            }
            if check.is_none()
                && let Some(r) = result.as_ref()
            {
                let pairs = crate::dialogs_clash::pairs(r, crate::dialogs_clash::kept(app));
                interference_rows(app, host, r, &pairs, decide);
                // Decide on the selected pair, or save the check (#39281).
                let ran = r["error"].is_null() && decide.show(app, host, &pairs, of.is_empty());
                if let Some(text) = interference_csv(r) {
                    let mut copy = false;
                    host.show([Field::action("interference_copy", tr!("dialog.interference_copy_csv"), true, &mut copy)]);
                    if copy {
                        app.clipboard_text = Some(text);
                        app.set_status(tr!("dialog.interference_csv_copied"), false);
                    }
                }
                // The design is another one now: the check runs again.
                if ran {
                    (*result, *overlaps) = (None, Vec::new());
                    *check = Some(interference(app, &picked, clearance));
                    host.request_frame_after(std::time::Duration::ZERO);
                }
            }
        }
        Asm::SocketReach { diameter, length, flip, result, shown, of, design, asked, check } => {
            let picked: Vec<Sel> = inputs.iter().flat_map(|i| i.items.clone()).collect();
            if let Some(c) = check.take() {
                match c.reply.lock().map(|mut r| r.take()).map_err(|_| ()) {
                    Ok(None) => {
                        *check = Some(c);
                        host.request_frame_after(std::time::Duration::from_millis(100));
                    }
                    // Shown unless the design changed meanwhile, as Interference's.
                    Ok(Some((r, m))) => {
                        if still_shown(&c.design, app) {
                            (*result, *shown, *of, *design) = (Some(r), m, c.of, c.design);
                        }
                        host.request_frame_after(std::time::Duration::ZERO);
                    }
                    Err(()) => {}
                }
            }
            enter |= host.show([Field::expr("diameter", "Diameter", diameter, ""), Field::expr("length", "Length", length, "")]);
            enter |= host.show([Field::toggle("flip", "Flip", flip)]);
            // A result for other picks, another diameter, length or side, or a design since changed
            // (undo, a script, an agent) is not this socket's: dropped with its shapes, so the
            // dialog never shows it beside inputs it wasn't for.
            let changed = !still_shown(design, app);
            let stale = result.is_some() && (changed || *of != picked || *asked != (diameter.clone(), length.clone(), *flip));
            if stale {
                (*result, *shown) = (None, Vec::new());
            }
            let mut action = false;
            let label = if let Some(started) = check.as_ref().map(|c| c.started) {
                let seconds = ((crate::now_ms() - started) / 1000.0).floor().max(0.0);
                host.show([Field::hint("socket_reach_running", &tr!("dialog.computing", seconds = &format!("{seconds:.0}")))]);
                tr!("ui.cancel")
            } else if stale {
                tr!("dialog.compute_again")
            } else {
                tr!("dialog.compute")
            };
            host.show([Field::action("socket_reach_check", label, true, &mut action)]);
            if action {
                if check.is_some() {
                    *check = None;
                } else {
                    (*result, *shown) = (None, Vec::new());
                    *asked = (diameter.clone(), length.clone(), *flip);
                    *check = Some(socket_reach(app, inputs, diameter, length, *flip));
                }
                host.request_frame_after(std::time::Duration::ZERO);
            }
            if check.is_none()
                && let Some(r) = result.as_ref()
            {
                socket_reach_rows(app, host, r);
            }
        }
        Asm::Trace(f) => enter |= trace::rows(app, host, f, inputs),
    }
    enter
}

/// Socket Reach's check for the picked edge, off the window thread as Interference's.
fn socket_reach(app: &SolveApp, inputs: &[SelInput], diameter: &str, length: &str, flip: bool) -> Check {
    let picked: Vec<Sel> = inputs.iter().flat_map(|i| i.items.clone()).collect();
    let check = Check { reply: Default::default(), design: design_now(app), of: picked, started: crate::now_ms(), clearance: 0.0 };
    let edge = inputs.first().and_then(|i| i.items.first()).and_then(|sel| match sel {
        Sel::Edge { point, .. } => Some(*point),
        _ => None,
    });
    let ignore: Vec<String> = inputs.get(1).map(|i| i.items.body_names()).unwrap_or_default();
    let runs_on = app.session.doc.runs_on.clone();
    let (scale, _) = crate::prefs::unit_scale(&app.session.doc.units);
    let size = |text: &str| crate::prefs::parse_length_mm(text, scale).filter(|v| *v > 0.0);
    let reply = match (edge, size(diameter), size(length)) {
        (None, ..) => (json!({ "error": solidcraft_ui_text::tr("dialog.socket_reach_pick") }), Vec::new()),
        (Some(_), None, _) | (Some(_), _, None) => (json!({ "error": solidcraft_ui_text::tr("dialog.socket_reach_sizes") }), Vec::new()),
        (Some(at), Some(d), Some(l)) => {
            let p = json!({ "edge": pt(at), "diameter": d, "length": l, "flip": flip, "ignore": ignore });
            #[cfg(not(target_arch = "wasm32"))]
            if app.apply_off_thread.is_some() {
                let (ahead, world, out, params) =
                    (app.session.ahead(), crate::open_meshing::session_world(&app.session), check.reply.clone(), p.clone());
                let its_kernel = runs_on.clone();
                let spawned = solidcraft_engine::kernel::kernel_thread("socket reach").spawn(move || {
                    let r = its_kernel.run(|| socket_reach_now(ahead, &world, params));
                    if let Ok(mut slot) = out.lock() {
                        *slot = Some(r);
                    }
                });
                if spawned.is_ok() {
                    return check;
                }
            }
            runs_on.run(|| socket_reach_now(app.session.ahead(), &crate::open_meshing::session_world(&app.session), p))
        }
    };
    if let Ok(mut slot) = check.reply.lock() {
        *slot = Some(reply);
    }
    check
}

/// `inspect.socket_reach` with `p` on a copy of the session; the socket's space and the part of
/// each blocking body in it, meshed in world placement for the view only. Run on the design's
/// kernel (`Document::runs_on`), as [`check_now`] is.
fn socket_reach_now(ahead: solidcraft_engine::Ahead, world: &solidcraft_engine::doc::ModelState, p: Value) -> (Value, Vec<Mesh>) {
    use solidcraft_engine::kernel;
    let r = match ahead.replies(&[("inspect.socket_reach".to_string(), p)]).pop() {
        Some(Ok(r)) => r,
        Some(Err(e)) => return (json!({ "error": e.to_string() }), Vec::new()),
        None => return (json!({}), Vec::new()),
    };
    let v = |key: &str| -> Option<Vec3> {
        let a = r.get(key)?.as_array()?;
        Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))
    };
    let (Some(origin), Some(direction), Some(d), Some(l)) = (v("origin"), v("direction"), r["diameter_mm"].as_f64(), r["length_mm"].as_f64()) else {
        return (r, Vec::new());
    };
    let Ok(space) = kernel::cylinder(origin, direction, d / 2.0, l) else { return (r, Vec::new()) };
    let blockers: Vec<_> = r["blocked"].as_array().into_iter().flatten().filter_map(|b| world.body(b["body"].as_str()?)).collect();
    let tolerance = |b: &kernel::Body| kernel::MeshTolerance::chord((b.size() * 2e-3).max(1e-3));
    let mut meshes: Vec<Mesh> = space.mesh(&tolerance(&space)).into_iter().collect();
    meshes.extend(
        kernel::map_with_local_pools(&blockers, usize::MAX, |b| {
            let Some(o) = kernel::boolean(&b.body, &space, kernel::BoolOp::Intersect)? else { return Ok(None) };
            o.mesh(&tolerance(&o)).map(Some)
        })
        .into_iter()
        .filter_map(|m| m.ok().flatten()),
    );
    (r, meshes)
}

/// Socket Reach's result: clear, or the bodies in the socket's way and how much of it each takes.
fn socket_reach_rows(app: &SolveApp, host: &mut impl ToolBody, r: &Value) {
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        host.show([Field::error_status("socket_reach_error", e)]);
        return;
    }
    let list = |key: &str| r[key].as_array().map_or(Vec::new(), |a| a.iter().collect::<Vec<&Value>>());
    let (blocked, unchecked) = (list("blocked"), list("unchecked"));
    if blocked.is_empty() {
        // Clear only as the check says so; with bodies left unchecked it says so instead.
        if r["clear"].as_bool() == Some(true) {
            host.show([Field::hint("socket_reach_clear", tr!("dialog.socket_reach_clear"))]);
        } else if !unchecked.is_empty() {
            host.show([Field::warning("socket_reach_incomplete", tr!("dialog.socket_reach_incomplete"))]);
        }
    }
    for (i, b) in blocked.iter().enumerate() {
        let from = crate::prefs::show_mm(app, b["from_mm"].as_f64().unwrap_or(0.0), 1);
        let text = tr!("dialog.socket_reach_blocks", from = &from);
        host.show([Field::value(&format!("socket_reach_block_{i}"), b["body"].as_str().unwrap_or(""), &text)]);
    }
    for (i, u) in unchecked.iter().enumerate() {
        host.show([Field::value(&format!("socket_reach_unchecked_{i}"), u["body"].as_str().unwrap_or(""), u["reason"].as_str().unwrap_or(""))]);
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The Limits section's Find Limits row: the button, or the search under way with Cancel; and
/// what the last search said about all the values.
fn poll_limit_search(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut JointForm, inputs: &[SelInput]) {
    if let Some(search) = &f.search {
        // A poisoned lock: the search's thread panicked.
        let reply = search.reply.lock().map(|mut r| r.take()).unwrap_or_else(|_| Some(Err(tr!("joint.find_limits_failed").to_string())));
        match reply {
            Some(reply) => {
                // Found for a design changed since (by a script, the control channel, undo), or
                // a joint the dialog has changed since (its sides, flip, angle or offset): dropped.
                let searched = search.searched.clone();
                f.search = None;
                if searched.current(app, f, inputs) {
                    f.searched = Some(searched);
                    fill_limits(&app.session.doc, f, reply);
                } else {
                    f.found_note = Some(tr!("joint.find_limits_stale").to_string());
                }
                // The rows above were drawn before this: once more, with what was found.
                host.request_frame_after(std::time::Duration::ZERO);
            }
            None => host.request_frame_after(std::time::Duration::from_millis(100)),
        }
    }
    // What it found stops applying once the joint or the design changes: its notes go, and the
    // dialog says so (the values filled in stay, to keep or edit).
    if f.search.is_none()
        && let Some(searched) = &f.searched
        && !searched.current(app, f, inputs)
    {
        f.searched = None;
        f.found.clear();
        f.found_note = Some(tr!("joint.find_limits_stale").to_string());
    }
}

/// The commands OK would run for the joint as the dialog has it (its sides as picked in
/// `inputs`), but its limits (what Find Limits fills in) and dynamics (Find Limits doesn't use them).
fn edit_commands(app: &SolveApp, f: &JointForm, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    // Without the Dynamics fields: Find Limits doesn't use them, so a half-typed value there
    // must not stop it.
    let mut f = f.clone();
    f.dynamics.clear();
    // The limits it finds are for the joint to keep: on a linked design's joint they are refused.
    f.linked_as_opened = f.linked_as_opened.map(|_| Vec::new());
    let edit = Dialog::new(Kind::Assembly(Asm::Joint(Box::new(f))), inputs.to_vec());
    Ok(crate::dialogs::apply_commands(app, &edit)?.into_iter().filter(|(id, _)| id != "joint.limits" && id != "joint.dynamics").collect())
}

/// Find Limits: on a copy of the design, the joint as the dialog has it now (its type and
/// alignment, as OK would leave them), then `joint.find_limits` on it. Off the window thread
/// when the app runs commands there, else at once.
fn find_limits(app: &SolveApp, f: &mut JointForm, id: u64, inputs: &[SelInput]) {
    (f.found_note, f.search, f.searched) = (None, None, None);
    f.found.clear();
    let searched = match Searched::now(app, f, inputs) {
        Ok(s) => s,
        Err(e) => {
            f.found_note = Some(e);
            return;
        }
    };
    // A joint OK would refuse (an expression that doesn't read) says so at once, before any search.
    let mut probe = app.session.scratch();
    if let Some(e) = searched.joint.iter().find_map(|(id, p)| probe.execute(id, p).err()) {
        f.found_note = Some(e.to_string());
        return;
    }
    let mut commands = searched.joint.clone();
    commands.push(("joint.find_limits".into(), json!({ "joint": id })));
    // The search's reply, or the first command that failed.
    fn reply<E: std::fmt::Display>(replies: Vec<Result<Value, E>>) -> Result<Value, String> {
        let mut last = Err(String::new());
        for r in replies {
            last = Ok(r.map_err(|e| e.to_string())?);
        }
        last
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let search = Search { reply: Default::default(), searched: searched.clone() };
        let (ahead, out, list) = (app.session.ahead(), search.reply.clone(), commands.clone());
        let spawned = solidcraft_engine::kernel::kernel_thread("find limits").spawn(move || {
            let r = reply(ahead.replies(&list));
            if let Ok(mut slot) = out.lock() {
                *slot = Some(r);
            }
        });
        if spawned.is_ok() {
            f.search = Some(search);
            return;
        }
    }
    f.searched = Some(searched);
    fill_limits(&app.session.doc, f, reply(app.session.ahead().replies(&commands)));
}

/// Fill the limits rows from `joint.find_limits`'s reply: each side found, rounded inward (a
/// tenth of a degree, a hundredth of the design's length unit), and its row ticked once both
/// are; a side with nothing to meet keeps what it had. A line under each row says what stopped
/// each side.
fn fill_limits(doc: &solidcraft_engine::doc::Document, f: &mut JointForm, reply: Result<Value, String>) {
    let r = match reply {
        Ok(r) => r,
        Err(e) => {
            (f.found_note, f.searched) = (Some(e), None);
            return;
        }
    };
    let kind = f.joint_kind();
    let unit = crate::length_input::unit(doc).to_string();
    let scale = solidcraft_engine::doc::expr::unit_info(&unit).map(|(_, scale)| scale).filter(|s| *s > 0.0).unwrap_or(1.0);
    f.found = vec![String::new(); f.limits.len()];
    for v in r["values"].as_array().into_iter().flatten() {
        let Some(i) = v["index"].as_u64().and_then(|i| usize::try_from(i).ok()) else { continue };
        let (Some(row), Some(note)) = (f.limits.get_mut(i), f.found.get_mut(i)) else { continue };
        let angle = kind.is_angle(i);
        // A side as the dialog shows it: rounded toward the joint's value, so it stays clear; as
        // found where rounding would pass the joint's value (a stop nearer than the rounding).
        let (min, max) = (v["min"].as_f64().filter(|x| x.is_finite()), v["max"].as_f64().filter(|x| x.is_finite()));
        let now = v["value"].as_f64().filter(|x| x.is_finite());
        let step = if angle { 0.1 } else { 0.01 * scale };
        let lo = min.map(|x| Some((x / step - 1e-6).ceil() * step).filter(|r| now.is_none_or(|c| *r <= c)).unwrap_or(x));
        let hi = max.map(|x| Some((x / step + 1e-6).floor() * step).filter(|r| now.is_none_or(|c| *r >= c)).unwrap_or(x));
        let (lo, hi) = if lo.zip(hi).is_some_and(|(lo, hi)| lo > hi) { (min, max) } else { (lo, hi) };
        let shown = |x: f64| {
            if angle { (num(x, "deg"), format!("{}°", crate::dialogs_coupling::trim(x))) } else { (num(x / scale, &unit), num(x / scale, &unit)) }
        };
        let (min, max) = (lo.map(shown), hi.map(shown));
        let mut lines = Vec::new();
        for (label, found, by) in [("Minimum", &min, &v["min_by"]), ("Maximum", &max, &v["max_by"])] {
            let which = solidcraft_ui_text::tr_label(label);
            let value = found.as_ref().map(|(_, shown)| shown.as_str()).unwrap_or_default();
            lines.push(match by.as_str() {
                Some("loop") => tr!("joint.limit_loop", side = which, value = value),
                Some("limit") => tr!("joint.limit_limit", side = which, value = value),
                Some("turn") => tr!("joint.limit_turn", side = which, value = value),
                Some("budget") => tr!("joint.limit_budget", side = which, value = value),
                Some(_) => {
                    // Down to a tenth, so it never claims more than was searched.
                    let range = (v["range"].as_f64().filter(|x| x.is_finite()).unwrap_or(0.0) / scale * 10.0).floor() / 10.0;
                    tr!("joint.limit_range", side = which, range = &num(range, &unit))
                }
                None => {
                    let (a, b) = (by["a"].as_str().unwrap_or_default(), by["b"].as_str().unwrap_or_default());
                    tr!("joint.limit_contact", side = which, value = value, a = a, b = b)
                }
            });
        }
        *note = lines.join("\n");
        // A side with no confirmed limit keeps the value already in the form.
        let min = min.filter(|_| v["min_by"] != "budget");
        let max = max.filter(|_| v["max_by"] != "budget");
        row.0 |= min.is_some() && max.is_some();
        if let Some((lo, _)) = min {
            row.1 = lo;
        }
        if let Some((hi, _)) = max {
            row.2 = hi;
        }
    }
    let overlapping: Vec<String> = r["overlapping_at_start"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| format!("{} / {}", o["a"].as_str().unwrap_or_default(), o["b"].as_str().unwrap_or_default()))
        .collect();
    if !overlapping.is_empty() {
        f.found_note = Some(tr!("joint.limits_overlapping", pairs = &overlapping.join(", ")));
    }
}

/// Start Compute's check (overlaps, pairs closer than the clearance, each body's nearest
/// neighbour) and find the overlapping volumes (world placement) to show in red. Off the window
/// thread, on a kernel thread, when the app runs commands there: a slow pair froze the window
/// until the app was closed (#11483). Else at once.
fn interference(app: &SolveApp, picked: &[Sel], clearance: &str) -> Check {
    let (scale, _) = crate::prefs::unit_scale(&app.session.doc.units);
    let clearance = crate::prefs::parse_length_mm(clearance, scale).filter(|v| *v >= 0.0);
    let check = Check {
        reply: Default::default(),
        design: design_now(app),
        of: picked.to_vec(),
        started: crate::now_ms(),
        clearance: clearance.unwrap_or(0.0),
    };
    let names: Vec<String> = crate::dialogs::resolve_sel_body_names(&app.session.doc, &crate::open_meshing::session_world(&app.session), picked);
    if !picked.is_empty() && names.is_empty() {
        if let Ok(mut slot) = check.reply.lock() {
            *slot = Some((json!({ "error": tr!("ui.components_from_bodies_required") }), Vec::new()));
        }
        return check;
    }
    let reply = match clearance {
        Some(v) => {
            let mut p = json!({ "clearance": v, "nearest": 1, "review": true });
            if !names.is_empty() {
                p["bodies"] = json!(names);
            }
            #[cfg(not(target_arch = "wasm32"))]
            if app.apply_off_thread.is_some() {
                let (ahead, world, out, params) =
                    (app.session.ahead(), crate::open_meshing::session_world(&app.session), check.reply.clone(), p.clone());
                let runs_on = app.session.doc.runs_on.clone();
                let spawned = solidcraft_engine::kernel::kernel_thread("interference").spawn(move || {
                    let r = runs_on.run(|| check_now(ahead, &world, params));
                    if let Ok(mut slot) = out.lock() {
                        *slot = Some(r);
                    }
                });
                if spawned.is_ok() {
                    return check;
                }
            }
            app.session.doc.runs_on.run(|| check_now(app.session.ahead(), &crate::open_meshing::session_world(&app.session), p))
        }
        _ => (json!({ "error": tr!("dialog.clearance_invalid") }), Vec::new()),
    };
    if let Ok(mut slot) = check.reply.lock() {
        *slot = Some(reply);
    }
    check
}

/// `inspect.clearance` with `p` on a copy of the session, and the volume each pair it finds
/// overlapping shares ([`overlap_meshes`]).
fn check_now(ahead: solidcraft_engine::Ahead, world: &solidcraft_engine::doc::ModelState, p: Value) -> (Value, Vec<Mesh>) {
    // One reply for the one command.
    match ahead.replies(&[("inspect.clearance".to_string(), p)]).pop() {
        Some(Ok(r)) => {
            let meshes = overlap_meshes(world, &r);
            (r, meshes)
        }
        Some(Err(e)) => (json!({ "error": e.to_string() }), Vec::new()),
        None => (json!({}), Vec::new()),
    }
}

/// The volume each pair in an `inspect.clearance` reply's `overlaps` shares, and each accepted pair
/// that is another clash now (#39281), meshed in world placement. Each pair runs on a kernel worker
/// with the kernel's stack, whatever thread asks (the window thread's is 1 MiB on Windows).
fn overlap_meshes(st: &solidcraft_engine::doc::ModelState, r: &Value) -> Vec<Mesh> {
    use solidcraft_engine::kernel;
    let rows = |key: &str| r[key].as_array().into_iter().flatten();
    let is_changed = |hit: &&Value| hit["review"]["state"] == "changed" && !crate::dialogs_clash::for_session_only(hit);
    let changed = rows("intended").filter(is_changed).filter(|hit| hit["volume_mm3"].is_number());
    let pairs: Vec<_> =
        rows("overlaps").chain(changed).filter_map(|hit| Some((st.body(hit["a"].as_str()?)?, st.body(hit["b"].as_str()?)?))).collect();
    kernel::map_with_local_pools(&pairs, usize::MAX, |&(a, b)| {
        // SMLib's check of the shared part runs here, as the interference check that found it ran it.
        let Some(o) = kernel::validating(kernel::Validation::EachStep, || kernel::boolean(&a.body, &b.body, kernel::BoolOp::Intersect)).0? else {
            return Ok(None);
        };
        o.mesh(&kernel::MeshTolerance::chord((o.size() * 2e-3).max(1e-3))).map(Some)
    })
    .into_iter()
    .filter_map(|m| m.ok().flatten())
    .collect()
}

/// The pairs an `inspect.clearance` reply lists, as CSV for a spreadsheet (#26225): the
/// overlaps, then those closer than the clearance, then those not checked, in millimetres whatever
/// the design shows. `None` when there are none.
fn interference_csv(r: &Value) -> Option<String> {
    use solidcraft_engine::doc::csv::quoted;
    let number = |v: &Value| v.as_f64().map(|n| n.to_string()).unwrap_or_default();
    let mut out = String::from("result,body_a,body_b,volume_mm3,distance_mm,x_mm,y_mm,z_mm,reason\n");
    let mut rows = 0;
    for (key, result, at) in
        [("overlaps", "interferes", "center"), ("near", "too close", "from"), ("intended", "intended", ""), ("unchecked", "not checked", "")]
    {
        for hit in r[key].as_array().into_iter().flatten() {
            let text = |k: &str| hit[k].as_str().unwrap_or_default().to_string();
            let fields = [
                result.to_string(),
                text("a"),
                text("b"),
                number(&hit["volume_mm3"]),
                number(&hit["distance_mm"]),
                number(&hit[at][0]),
                number(&hit[at][1]),
                number(&hit[at][2]),
                text("reason"),
            ];
            out.push_str(&fields.map(|f| quoted(&f)).join(","));
            out.push('\n');
            rows += 1;
        }
    }
    (rows > 0).then_some(out)
}

/// What Compute found. A row picks its pair's place in `pairs` ([`crate::dialogs_clash::pairs`]).
fn interference_rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    r: &Value,
    pairs: &[crate::dialogs_clash::Pair<'_>],
    decide: &mut crate::dialogs_clash::Decide,
) {
    use crate::dialogs_clash;
    use solidcraft_ui_intent::form::{ResultGroup, ResultRow, ResultSeverity};
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        host.show([Field::error_status("interference_error", e)]);
        return;
    }
    let list = |key: &str| r[key].as_array().map_or(&[][..], Vec::as_slice);
    let (hits, unchecked, near, intended) = (list("overlaps"), list("unchecked"), list("near"), list("intended"));
    // `inspect.clearance` says so when it had no pair to check: its empty lists then clear no body
    // (#39277). Its own words name the command's parameters, so the window has others. The bodies it
    // can't check are listed below all the same.
    let nothing_checked = r["note"].is_string();
    if nothing_checked {
        host.show([Field::warning("nothing_checked", tr!("dialog.interference_nothing_checked"))]);
    } else {
        host.show([Field::value("checked", "Checked", &tr!("dialog.bodies_count", count = &r["bodies"].as_u64().unwrap_or(0).to_string()))]);
    }
    decide.forget_gone(pairs);
    // A design that keeps decisions has its pairs grouped by what became of them (#39281).
    let kept = dialogs_clash::kept(app);
    if kept {
        dialogs_clash::compared_with(app, host, r);
    }
    if !nothing_checked && hits.is_empty() && unchecked.is_empty() && !pairs.iter().any(|p| p.changed()) {
        host.show([Field::hint("no_interference", solidcraft_ui_text::tr_label("no interference"))]);
    }
    if unchecked.is_empty() && pairs.is_empty() && r["nearest"].as_object().is_none_or(|map| map.is_empty()) {
        return;
    }
    let mut groups = if kept { dialogs_clash::groups(app, pairs) } else { Vec::new() };
    for (key, heading, metric, field, power, severity) in [
        ("near", "Too close", "Distance", "distance_mm", 1, ResultSeverity::Warning),
        ("nearest", "Nearest", "Distance", "distance_mm", 1, ResultSeverity::Normal),
        ("overlaps", "Interferes", "Volume", "volume_mm3", 3, ResultSeverity::Error),
        ("unchecked", "dialog.could_not_be_checked", "", "", 0, ResultSeverity::Warning),
    ] {
        if kept && key != "nearest" {
            continue;
        }
        // Where the list's first pair is in `pairs`; the others only say something.
        let first = match key {
            "overlaps" => Some(0),
            "near" => Some(hits.len()),
            _ => None,
        };
        let listed: Vec<_> = if key == "nearest" {
            r[key]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(body, list)| {
                    let n = list.get(0)?;
                    Some((format!("{body} → {}", n["body"].as_str().unwrap_or("")), n))
                })
                .collect()
        } else {
            // A body that can't be checked at all has no other beside it.
            let label = |h: &Value| match (h["a"].as_str().unwrap_or(""), h["b"].as_str()) {
                (a, Some(b)) => format!("{a} · {b}"),
                (a, None) => a.to_owned(),
            };
            list(key).iter().map(|h| (label(h), h)).collect()
        };
        if listed.is_empty() {
            continue;
        }
        let heading = if metric.is_empty() {
            solidcraft_ui_text::tr_by_id(heading).to_owned()
        } else {
            format!("{} · {}", solidcraft_ui_text::tr_label(heading), solidcraft_ui_text::tr_label(metric))
        };
        let rows = listed
            .into_iter()
            .enumerate()
            .map(|(i, (label, hit))| {
                let value = if power == 0 {
                    tr!("dialog.could_not_be_checked").to_owned()
                } else {
                    crate::prefs::show_mm(app, hit[field].as_f64().unwrap_or(0.0), power)
                };
                let help = hit["reason"].as_str().unwrap_or(&value).to_owned();
                ResultRow { label, value, help, pick: first.map(|first| first + i), ..Default::default() }
            })
            .collect();
        groups.push(ResultGroup { key: key.to_owned(), label: heading, severity, rows, ..Default::default() });
    }
    // Declared intended, for the session: listed with why, apart from the clashes (#32248).
    if !kept && !intended.is_empty() {
        let rows = intended
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let reason = h["reason"].as_str().unwrap_or_default().to_owned();
                ResultRow {
                    label: format!("{} · {}", h["a"].as_str().unwrap_or(""), h["b"].as_str().unwrap_or("")),
                    value: reason.clone(),
                    help: reason,
                    pick: Some(hits.len() + near.len() + i),
                    ..Default::default()
                }
            })
            .collect();
        groups.push(ResultGroup { key: "intended".to_owned(), label: tr!("dialog.intended_heading").to_owned(), rows, ..Default::default() });
    }
    let mut picked = decide.picked(pairs);
    let before = picked;
    let columns = [tr!("ui.bodies"), solidcraft_ui_text::tr_label("Value")];
    host.show([Field::control(
        "interference_results",
        Control::Results { id: "interference_results", columns, groups, picked: Some(&mut picked), reveal: Some(&mut decide.reveal) },
    )]);
    if picked != before
        && let Some(at) = picked
    {
        decide.pick(pairs, at);
    }
}

// ---- commands ----

pub(crate) fn alignment_side(k: &Kind, input: usize) -> Option<usize> {
    let Kind::Assembly(Asm::Joint(f)) = k else { return None };
    if f.as_built {
        return None;
    }
    let side = input.checked_sub(f.alignment_base())?;
    f.alignment_order.get(side).copied()
}

/// An unfinished offset is only a draft while its own editor holds the keyboard.
pub(crate) fn pending_offset(app: &SolveApp, ctx: &egui::Context) -> bool {
    let Some(d) = app.dialog.as_ref() else { return false };
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return false };
    pending_offset_form(app, ctx, f)
}

const JOINT_OFFSETS: [(&str, &str); 3] = [("joint_offset_x", "Offset X"), ("joint_offset_y", "Offset Y"), ("joint_offset_z", "Offset Z")];

fn pending_offset_form(app: &SolveApp, ctx: &egui::Context, f: &JointForm) -> bool {
    unfinished_offset(app, f, |id| crate::tool_form::editing_value(ctx, id))
}

fn unfinished_offset(app: &SolveApp, f: &JointForm, editing: impl Fn(&str) -> bool) -> bool {
    !f.as_built
        && !f.keep_in_place
        && JOINT_OFFSETS.iter().zip(&f.offset).any(|((id, _), text)| {
            !text.trim().is_empty() && editing(id) && crate::length_input::eval(&app.session.doc, text, ValueKind::Length).is_err()
        })
}

pub(crate) fn alignment_dialog(d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Assembly(Asm::Joint(f)) if !f.as_built)
}

fn alignment_primary_key(s: &Session, f: &JointForm, inputs: &[SelInput]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (s.revision, f.editing, f.primary_order, f.between_faces).hash(&mut key);
    for input in inputs.iter().take(f.alignment_base()) {
        format!("{:?}{:?}", input.items, input.from_face).hash(&mut key);
    }
    key.finish()
}

fn alignment_primary_origin(s: &Session, f: &JointForm, inputs: &[SelInput], side: usize) -> Option<JointOrigin> {
    if f.alignment_primary_key == Some(alignment_primary_key(s, f, inputs)) {
        return f.alignment_primary_cache[side].clone();
    }
    resolve_primary_alignment_origin(s, f, inputs, side)
}

fn resolve_primary_alignment_origin(s: &Session, f: &JointForm, inputs: &[SelInput], side: usize) -> Option<JointOrigin> {
    let row = f.primary_order[side];
    let start = f.side_start(row);
    if f.between_faces[row] {
        if let Some(id) = f.editing
            && let Some(saved) = f.between_sides[side].as_ref()
            && (0..3).all(|k| inputs.get(start + k).and_then(|i| i.items.first()) == saved[k].as_ref())
        {
            let j = s.doc.assembly.joints.iter().find(|j| j.id == id)?;
            return Some(if side == 0 { j.a.clone() } else { j.b.clone() });
        }
        let a = snap_of(s, inputs.get(start)?.items.first()?)?;
        let b = snap_of(s, inputs.get(start + 1)?.items.first()?)?;
        if a.param.get("face").is_none() || b.param.get("face").is_none() {
            return None;
        }
        let mut param = json!({"faces": [a.param["face"], b.param["face"]]});
        for key in ["occurrence", "path"] {
            if let Some(value) = a.param.get(key) {
                param[key] = value.clone();
            }
        }
        if let Some(snap_input) = inputs.get(start + 2)
            && let Some(pick) = snap_input.items.first()
            && let Some(snap) = snap_input
                .from_face
                .iter()
                .find(|(x, ..)| x == pick)
                .and_then(|(_, kind, from)| face_tied(s, pick, *kind, from))
                .or_else(|| snap_of(s, pick))
        {
            param["snap"] = snap.param;
        }
        return s.joint_origin_for_alignment(&param).ok();
    }
    let input = inputs.get(start)?;
    let pick = input.items.first();
    if let Some(id) = f.editing
        && pick == f.sides[side].as_ref()
    {
        let j = s.doc.assembly.joints.iter().find(|j| j.id == id)?;
        return Some(if side == 0 { j.a.clone() } else { j.b.clone() });
    }
    let pick = pick?;
    let snap =
        input.from_face.iter().find(|(x, ..)| x == pick).and_then(|(_, kind, from)| face_tied(s, pick, *kind, from)).or_else(|| snap_of(s, pick))?;
    s.joint_origin_for_alignment(&snap.param).ok()
}

/// A joint origin's alignment, for the origins that can have one.
fn origin_alignment(o: &mut JointOrigin) -> Option<&mut Option<XRef>> {
    match &mut o.snap {
        Snap::FaceCenter { x, .. } | Snap::CircleCenter { x, .. } | Snap::Plane { x, .. } | Snap::Axis { x, .. } | Snap::SketchPoint { x, .. } => {
            Some(x)
        }
        _ => None,
    }
}

/// Which sides of the joint being edited can't be found, as the joint has them and as OK would
/// leave them. A side that was lost stays so until what is picked in its place is found: the
/// side's own reference first, then the alignment it keeps.
fn lost_sides(s: &Session, f: &JointForm, inputs: &[SelInput]) -> [LostSide; 2] {
    let Some(j) = f.editing.and_then(|id| s.doc.assembly.joints.iter().find(|j| j.id == id)) else { return Default::default() };
    let st = s.model.state();
    let why = |o: &JointOrigin| solidcraft_engine::doc::joints::resolve_origin(&s.doc, &st, o).err().map(|e| e.to_string());
    std::array::from_fn(|side| {
        let mut saved = if side == 0 { j.a.clone() } else { j.b.clone() };
        let Some(lost) = why(&saved) else { return LostSide::default() };
        let Some(mut origin) = alignment_primary_origin(s, f, inputs, side) else {
            return LostSide { saved: Some(lost.clone()), now: Some((LostPick::Component, lost)) };
        };
        // The alignment the joint follows, and whether OK keeps it: it was neither cleared nor
        // picked again.
        let alignment = origin_alignment(&mut saved).and_then(Option::take).filter(|x| matches!(x, XRef::Planar { .. } | XRef::Reference { .. }));
        let row = f.alignment_order.iter().position(|at| *at == side).unwrap_or(side);
        let kept = f.alignment[side].is_some() && sel_items(inputs, f.alignment_base() + row).is_empty();
        if alignment.is_some()
            && let Some(x) = origin_alignment(&mut origin)
        {
            *x = None;
        }
        let mut now = why(&origin).map(|reason| (LostPick::Component, reason));
        if now.is_none()
            && kept
            && alignment.is_some()
            && let Some(x) = origin_alignment(&mut origin)
        {
            *x = alignment;
            now = why(&origin).map(|reason| (LostPick::Alignment(row), reason));
        }
        LostSide { saved: Some(lost), now }
    })
}

/// Bring `f.lost_sides` up to date for a joint in error. Apart from the preview, which waits while
/// an offset is half typed.
fn refresh_lost_sides(s: &Session, f: &mut JointForm, inputs: &[SelInput]) {
    use std::hash::{Hash, Hasher};
    if !f.editing.is_some_and(|id| s.joint_issues().errors.contains_key(&id)) {
        return;
    }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (alignment_primary_key(s, f, inputs), f.alignment_order, f.alignment.each_ref().map(Option::is_some)).hash(&mut key);
    for input in inputs.iter().skip(f.alignment_base()) {
        input.items.is_empty().hash(&mut key);
    }
    let key = Some(key.finish());
    if f.lost_sides_key != key {
        f.lost_sides = lost_sides(s, f, inputs);
        f.lost_sides_key = key;
    }
}

/// What Edit Joint says of a joint the last solve left out (#32614): each side still to be picked
/// again, with why it is lost, or the solver's reason when that is not a lost side.
fn joint_error_lines(app: &SolveApp, f: &JointForm) -> Vec<String> {
    let s = &app.session;
    let Some(id) = f.editing else { return Vec::new() };
    let Some(error) = s.joint_issues().errors.get(&id) else { return Vec::new() };
    let Some(j) = s.doc.assembly.joints.iter().find(|j| j.id == id && !j.suppressed) else { return Vec::new() };
    if !f.lost_sides.iter().any(|side| side.saved.as_ref() == Some(error)) {
        return vec![tr!("joint.does_not_hold", joint = &crate::i18n::tr_name(&j.name), reason = &crate::i18n::tr_diagnostic(error))];
    }
    ["Component 1", "Component 2"]
        .into_iter()
        .zip(&f.lost_sides)
        .filter_map(|(side, lost)| {
            let (pick, reason) = lost.now.as_ref()?;
            let pick = match pick {
                LostPick::Component => solidcraft_ui_text::tr_label(side),
                LostPick::Alignment(0) => solidcraft_ui_text::tr_by_id("dialog.alignment_1_optional"),
                LostPick::Alignment(_) => solidcraft_ui_text::tr_by_id("dialog.alignment_2_optional"),
            };
            let reason = crate::i18n::tr_diagnostic(reason);
            Some(tr!("joint.pick_side_again", joint = &crate::i18n::tr_name(&j.name), side = pick, reason = &reason))
        })
        .collect()
}

/// Whether Edit Joint already says, beside its picks, what to pick again for the refusal `error`.
pub(crate) fn names_lost_pick(d: &Dialog, error: &str) -> bool {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return false };
    f.editing.is_some() && f.lost_sides.iter().filter_map(|side| side.now.as_ref()).any(|(_, reason)| error.contains(reason.as_str()))
}

fn alignment_occurrences(s: &Session, f: &JointForm, inputs: &[SelInput]) -> Option<[u64; 2]> {
    Some([alignment_primary_origin(s, f, inputs, 0)?.occurrence, alignment_primary_origin(s, f, inputs, 1)?.occurrence])
}

/// Prefer measured motion of the base solution. Explicit grounding (including rigidly
/// grounded chains) also identifies the stationary side when an edited joint already sits
/// in its solved pose. Never assume that the first picked origin is the moving component.
pub(crate) fn resolve_alignment_order(s: &Session, d: &mut Dialog, interaction: Option<&crate::preview::JointInteraction>) {
    let Kind::Assembly(Asm::Joint(f)) = &mut d.kind else { return };
    if f.as_built {
        return;
    }
    let key = alignment_primary_key(s, f, &d.inputs);
    if f.alignment_primary_key != Some(key) {
        f.alignment_primary_cache = std::array::from_fn(|side| resolve_primary_alignment_origin(s, f, &d.inputs, side));
        f.alignment_primary_key = Some(key);
    }
    let supported = (0..2).all(|side| {
        alignment_primary_origin(s, f, &d.inputs, side).is_none_or(|o| {
            matches!(o.snap, Snap::FaceCenter { .. } | Snap::CircleCenter { .. } | Snap::Plane { .. } | Snap::Axis { .. } | Snap::SketchPoint { .. })
        })
    });
    f.alignment_origin_problem = (!supported).then_some("dialog.secondary_alignment_origins_required");
    if !supported {
        f.alignment_order_ready = false;
        return;
    }
    let Some(origins) = alignment_occurrences(s, f, &d.inputs) else {
        f.alignment_order_ready = false;
        return;
    };
    let same = f.alignment_origins == Some(origins) && f.alignment_revision == s.revision;
    if same && f.alignment_order_ready {
        return;
    }
    let interaction = interaction.filter(|view| view.source_revision == s.revision).filter(|view| {
        let joint =
            if let Some(id) = f.editing { view.document.assembly.joints.iter().find(|j| j.id == id) } else { view.document.assembly.joints.last() };
        joint.is_some_and(|j| [j.a.occurrence, j.b.occurrence] == origins)
    });
    let mut fixed = std::collections::BTreeSet::from([0]);
    fixed.extend(s.doc.occurrences.iter().filter(|o| o.grounded).map(|o| o.id));
    if let Some(view) = interaction {
        fixed.extend(view.fixed_occurrences.iter().copied());
    }
    loop {
        let size = fixed.len();
        for o in &s.doc.occurrences {
            if o.parent != 0 && fixed.contains(&o.parent) {
                fixed.insert(o.id);
            }
        }
        for j in s.doc.assembly.joints.iter().filter(|j| !j.suppressed && Some(j.id) != f.editing && j.kind == JointKind::Rigid) {
            if fixed.contains(&j.a.occurrence) {
                fixed.insert(j.b.occurrence);
            }
            if fixed.contains(&j.b.occurrence) {
                fixed.insert(j.a.occurrence);
            }
        }
        if size == fixed.len() {
            break;
        }
    }
    let anchored = origins.map(|o| fixed.contains(&o));
    let order = match anchored {
        [true, false] => Some([1, 0]),
        [false, true] => Some([0, 1]),
        _ => interaction.and_then(|view| {
            let j = if let Some(id) = f.editing {
                view.document.assembly.joints.iter().find(|j| j.id == id)
            } else {
                view.document.assembly.joints.last()
            }?;
            if [j.a.occurrence, j.b.occurrence] != origins {
                return None;
            }
            let raw = s.model.state();
            let frames = s.doc.body_frames_with_source(&raw);
            let moved = origins.map(|o| {
                frames.iter().any(|(body, _, _, path, _)| {
                    path.first().copied().unwrap_or(0) == o && view.to_document.get(body).is_some_and(|m| !solidcraft_engine::doc::is_identity(m))
                })
            });
            match moved {
                [true, false] => Some([0, 1]),
                [false, true] => Some([1, 0]),
                _ => None,
            }
        }),
    };
    let Some(order) = order else {
        f.alignment_order_ready = false;
        return;
    };
    let base = f.alignment_base();
    if order != f.alignment_order && d.inputs.len() > base + 1 {
        let old_first = std::mem::take(&mut d.inputs[base].items);
        d.inputs[base].items = std::mem::replace(&mut d.inputs[base + 1].items, old_first);
    }
    f.alignment_order = order;
    f.alignment_order_ready = true;
    f.alignment_origins = Some(origins);
    f.alignment_revision = s.revision;
}

pub(crate) fn update_alignment_order(app: &mut SolveApp) {
    let Some(mut d) = app.dialog.take() else { return };
    resolve_alignment_order(&app.session, &mut d, app.preview.interaction.as_ref());
    app.dialog = Some(d);
}

pub(crate) fn alignment_input_available(d: &Dialog, index: usize) -> bool {
    let Some(side) = alignment_side(&d.kind, index) else { return true };
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return false };
    // One the joint already has can be picked again whatever the other row holds: when it is
    // lost, Edit Joint asks for that (#32614).
    if f.alignment[side].is_some() && f.alignment_origin_problem.is_none() {
        return true;
    }
    if !f.alignment_order_ready {
        return false;
    }
    let base = f.alignment_base();
    index == base || f.alignment[f.alignment_order[0]].is_some() || !sel_items(&d.inputs, base).is_empty()
}

pub(crate) fn alignment_hover_commands(app: &SolveApp, d: &Dialog) -> Option<Vec<(String, Value)>> {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return None };
    if !f.preview_alignment_on_hover || d.list_hover.is_some() {
        return None;
    }
    let side = alignment_side(&d.kind, d.active)?;
    // Highlight and snap markers are always available, but the first reference must be
    // clicked before a counterpart can transiently change the assembled pose.
    let other = 1 - side;
    let row = f.alignment_order.iter().position(|s| *s == other)? + f.alignment_base();
    if f.alignment[other].is_none() && sel_items(&d.inputs, row).is_empty() {
        return None;
    }
    let hit = app.viewport.hover.as_ref()?;
    let sel = d.candidate(&app.session, hit)?;
    let mut candidate = d.clone();
    candidate.inputs.get_mut(d.active)?.items = vec![sel];
    crate::dialogs::apply_commands(app, &candidate).ok()
}

pub(crate) fn stored_alignment(k: &Kind, input: usize) -> Option<Value> {
    let side = alignment_side(k, input)?;
    let Kind::Assembly(Asm::Joint(f)) = k else { return None };
    f.alignment.get(side)?.clone()
}

pub(crate) fn clear_alignment(k: &mut Kind, input: usize) {
    let Some(side) = alignment_side(k, input) else { return };
    if let Kind::Assembly(Asm::Joint(f)) = k {
        f.alignment[side] = None;
        f.reverse_alignment[side] = false;
    }
}

/// Exact authored path, independent of the solved preview's body placement.
fn alignment_occurrence(s: &Session, sel: &Sel) -> Option<u64> {
    match sel {
        Sel::Face { body, .. } | Sel::Edge { body, .. } => {
            let model = s.model.state();
            let frames = s.doc.body_frames_with_source(&model);
            let (_, _, _, path, _) = frames.iter().find(|(name, ..)| name == body)?;
            (path.len() <= 1).then(|| path.first().copied().unwrap_or(0))
        }
        Sel::ExternalSketchCurve { sketch, .. } => feature_occurrence(s, *sketch),
        Sel::Axis { .. } | Sel::Plane { .. } => alignment_pick(s, sel, false).ok()?.get("occurrence")?.as_u64(),
        _ => None,
    }
}

fn feature_occurrence(s: &Session, feature: u64) -> Option<u64> {
    let component = s.doc.feature(feature)?.component;
    if component == 0 {
        return Some(0);
    }
    let mut occurrences = s.doc.occurrences.iter().filter(|o| o.component == component);
    let first = occurrences.next()?;
    (first.parent == 0 && occurrences.next().is_none()).then_some(first.id)
}

/// Reject a wrong component before hover, Select Other or a click can replace an input.
/// The engine independently validates persisted references and programmatic commands.
pub(crate) fn alignment_accepts(s: &Session, d: &Dialog, sel: &Sel) -> bool {
    let Some(side) = alignment_side(&d.kind, d.active) else { return true };
    if !alignment_input_available(d, d.active) {
        return false;
    }
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return false };
    let expected = alignment_primary_origin(s, f, &d.inputs, side).map(|o| o.occurrence);
    expected.is_some() && alignment_occurrence(s, sel) == expected && alignment_projection_valid(s, d, sel, side)
}

fn primary_alignment_frame(s: &Session, d: &Dialog, side: usize) -> Option<(Vec3, Vec3)> {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return None };
    let mut origin = alignment_primary_origin(s, f, &d.inputs, side)?;
    if let Snap::FaceCenter { x, .. } | Snap::CircleCenter { x, .. } | Snap::Plane { x, .. } | Snap::Axis { x, .. } | Snap::SketchPoint { x, .. } =
        &mut origin.snap
    {
        *x = None;
    }
    let frame = solidcraft_engine::doc::joints::resolve_origin(&s.doc, &s.model.state(), &origin).ok()?;
    let placement = if origin.occurrence == 0 { solidcraft_engine::doc::IDENTITY } else { s.occurrence_placement(&[origin.occurrence]).ok()?.world };
    Some((
        solidcraft_engine::doc::apply_point(&placement, Vec3::new(frame[3][0], frame[3][1], frame[3][2])),
        solidcraft_engine::doc::apply_vector(&placement, Vec3::new(frame[2][0], frame[2][1], frame[2][2])),
    ))
}

/// Acceptance uses the command's exact reference resolution, including ownership and projection.
fn alignment_projection_valid(s: &Session, d: &Dialog, sel: &Sel, side: usize) -> bool {
    let Kind::Assembly(Asm::Joint(f)) = &d.kind else { return false };
    let Some(origin) = alignment_primary_origin(s, f, &d.inputs, side) else { return false };
    alignment_pick(s, sel, matches!(sel, Sel::Edge { .. })).is_ok_and(|alignment| s.joint_alignment_frame(origin, &alignment).is_ok())
}

/// Persist exact topology or feature identity, never a direction fitted from a display mesh.
pub(crate) fn alignment_pick(s: &Session, sel: &Sel, center: bool) -> Result<Value, String> {
    let model = s.model.state();
    let feature_ref = |feature: u64, reference: Value| -> Result<Value, String> {
        Ok(json!({"reference":reference,"occurrence":feature_occurrence(s, feature).ok_or("alignment feature occurrence is ambiguous or nested")?}))
    };
    match sel {
        Sel::Face { body, index, .. } | Sel::Edge { body, index, .. } => {
            let frames = s.doc.body_frames_with_source(&model);
            let (_, source, _, path, _) = frames.iter().find(|(name, ..)| name == body).ok_or("alignment occurrence no longer exists")?;
            if path.len() > 1 {
                return Err("secondary alignment on nested occurrence paths is not supported yet".into());
            }
            let b = model.body(source).ok_or("alignment body no longer exists")?;
            let names = solidcraft_engine::doc::naming::face_names(b);
            let face_name = |i: usize| -> Result<String, String> {
                names
                    .get(i)
                    .filter(|n| !n.is_empty() && solidcraft_engine::doc::naming::face_name_exact(b, i))
                    .cloned()
                    .ok_or_else(|| "alignment face has no exact persistent name".into())
            };
            let mut value = if matches!(sel, Sel::Edge { .. }) {
                use solidcraft_kernel::api::body_values::EdgeCurveKind;
                let uses = b.body.topology().edge_uses(*index).ok_or("alignment edge no longer exists")?;
                let faces: std::collections::BTreeSet<usize> = uses.map(|u| u.face as usize).collect();
                let edge_name = || -> Result<String, String> {
                    let mut names = faces.iter().map(|i| face_name(*i)).collect::<Result<Vec<_>, _>>()?;
                    names.sort();
                    if names.len() < 2 {
                        return Err("alignment edge needs unique incident faces".into());
                    }
                    Ok(names.join("|"))
                };
                match b.body.edge_curve_kind(*index) {
                    EdgeCurveKind::Circle { .. } => {
                        let cylinders: Vec<_> = faces
                            .iter()
                            .copied()
                            .filter(|i| {
                                matches!(
                                    solidcraft_engine::kernel::face_surface(&b.body, *i),
                                    Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. })
                                )
                            })
                            .collect();
                        match cylinders.as_slice() {
                            [cylinder] if center => {
                                let ends: Vec<_> = faces.iter().copied().filter(|i| i != cylinder).collect();
                                let [end] = ends.as_slice() else { return Err("circle center needs a unique end face".into()) };
                                json!({"reference":{"type":"circle_center","name":face_name(*cylinder)?,"end":face_name(*end)?}})
                            }
                            [cylinder] => json!({"reference":{"type":"cylinder","name":face_name(*cylinder)?}}),
                            [] => json!({"reference":{"type":"edge","name":edge_name()?}}),
                            _ => return Err("select a circular rim with one cylindrical wall and one end face".into()),
                        }
                    }
                    EdgeCurveKind::Line => json!({"reference":{"type":"edge","name":edge_name()?}}),
                    _ => return Err("alignment edge must be an exact line or circle".into()),
                }
            } else {
                match solidcraft_engine::kernel::face_surface(&b.body, *index) {
                    Some(solidcraft_engine::kernel::FaceSurface::Plane { .. }) => json!({"face":face_name(*index)?}),
                    Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. }) if !center => {
                        json!({"reference":{"type":"cylinder","name":face_name(*index)?}})
                    }
                    _ => return Err("select a planar face or cylindrical axis, or a circular rim for Center".into()),
                }
            };
            value["occurrence"] = json!(path.first().copied().unwrap_or(0));
            Ok(value)
        }
        Sel::ExternalSketchCurve { sketch, id } => feature_ref(*sketch, json!({"type":"sketch_line","sketch":sketch,"curve":id})),
        Sel::Axis { name, feature } | Sel::Plane { name, feature } => {
            let axis = matches!(sel, Sel::Axis { .. });
            let construction_ref = |id: u64| feature_ref(id, json!({"type":if axis { "construction" } else { "construction_plane" },"feature":id}));
            // A pick with an id is the construction it names (#28984), whatever its name: an older
            // design may hold a construction plane called `XY`.
            if let Some(id) = feature {
                let construction = model.construct.iter().find(|c| c.feature == *id).ok_or("alignment construction no longer exists")?;
                return construction_ref(construction.feature);
            }
            if let Some(datum) = solidcraft_engine::doc::construct::DatumRef::parse_key(name) {
                let [occurrence] = datum.path.as_slice() else {
                    return Err("secondary alignment on nested occurrence paths is not supported yet".into());
                };
                let placed = s.doc.occurrences.iter().find(|o| o.id == *occurrence).ok_or("alignment occurrence no longer exists")?;
                if placed.parent != 0 {
                    return Err("secondary alignment on nested occurrence paths is not supported yet".into());
                }
                let item = datum.item.name();
                let matching = if axis { matches!(item, "X" | "Y" | "Z") } else { matches!(item, "XY" | "XZ" | "YZ") };
                if !matching {
                    return Err("select a planar face, cylindrical axis, exact edge, sketch line, axis or plane".into());
                }
                let reference = if axis { json!({"type":"origin_axis","axis":item}) } else { json!({"type":"origin_plane","plane":item}) };
                return Ok(json!({"reference":reference,"occurrence":occurrence}));
            }
            let origin = if axis { matches!(name.as_str(), "X" | "Y" | "Z") } else { matches!(name.as_str(), "XY" | "XZ" | "YZ") };
            if origin {
                let reference = if axis { json!({"type":"origin_axis","axis":name}) } else { json!({"type":"origin_plane","plane":name}) };
                return Ok(json!({"reference":reference,"occurrence":0}));
            }
            // A pick without an id: the construction of that name, when it is the only one.
            let mut found = model.construct.iter().filter(|c| c.name == *name);
            let construction = found.next().ok_or("alignment construction no longer exists")?;
            if found.next().is_some() {
                return Err("alignment construction name is ambiguous".into());
            }
            construction_ref(construction.feature)
        }
        _ => Err("select a planar face, cylindrical axis, exact edge, sketch line, axis or plane".into()),
    }
}

fn alignment_params(s: &Session, f: &JointForm, inputs: &[SelInput]) -> Result<[Option<Value>; 2], String> {
    let mut out = [None, None];
    if f.as_built {
        return Ok(out);
    }
    let base = f.alignment_base();
    for (side, slot) in out.iter_mut().enumerate() {
        let row = f.alignment_order.iter().position(|s| *s == side).ok_or("invalid alignment order")?;
        let picked = sel_items(inputs, row + base).first();
        *slot = match picked {
            Some(sel) => Some(alignment_pick(s, sel, matches!(sel, Sel::Edge { .. }))?),
            None => f.alignment[side].clone(),
        };
        if let Some(value) = slot {
            value["reverse"] = json!(f.reverse_alignment[side]);
        }
    }
    Ok(out)
}

/// The body a pick is on.
pub(crate) fn body_of(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => Some(body),
        Sel::Body { name } => Some(name),
        _ => None,
    }
}

/// Why the Joint dialog's picks, all in, make no joint: without it the preview and OK just go
/// quiet, and no option seems to do anything (#1239). With it, the bodies Create Components from
/// Bodies would part (none when that would not help). The usual case is every pick on one
/// component: a STEP file with several parts often brings them as bodies of one component.
fn joint_problem(app: &SolveApp, k: &Asm, inputs: &[SelInput], offset_draft: bool) -> Option<(String, Vec<String>)> {
    let Asm::Joint(f) = k else { return None };
    let picks: Vec<&Sel> = if f.as_built {
        sel_items(inputs, 0).iter().collect()
    } else {
        (0..2)
            .filter_map(|row| {
                let start = f.side_start(row);
                if f.between_faces[row] {
                    // Require both faces before checking cross-component problems on this side.
                    sel_items(inputs, start + 1).first()?;
                    sel_items(inputs, start).first()
                } else {
                    sel_items(inputs, start).first()
                }
            })
            .collect()
    };
    if f.editing.is_some() || picks.len() < 2 {
        return None;
    }
    let mut bodies: Vec<String> = Vec::new();
    for b in picks.iter().filter_map(|p| body_of(p)) {
        if !bodies.iter().any(|x| x == b) {
            bodies.push(b.to_string());
        }
    }
    // The occurrence a joint at each body would hold: a part in a later copy of a sub-assembly is
    // held through that copy, so picks on the same part in two copies are two sides (#11426).
    let doc = &app.session.doc;
    let occs: Vec<Option<u64>> =
        bodies.iter().map(|b| placement_of_body(&app.session, b).map(|path| solidcraft_engine::doc::joints::origin_anchor(doc, &path).0)).collect();
    // As-built: one component picked whole is one side, and the second is still to come (#21842).
    let whole =
        f.as_built && f.whole_components.iter().any(|w| w.bodies.iter().all(|b| bodies.contains(b)) && bodies.iter().all(|b| w.bodies.contains(b)));
    if whole {
        return None;
    }
    // Only every pick naming a body makes the one-component case a problem: a datum plane or axis
    // side names its placement's origin, not a body, so a datum of one part against a face of
    // another is still a two-part joint.
    if picks.iter().all(|p| body_of(p).is_some()) && occs.first().is_some_and(|first| first.is_some() && occs.iter().all(|o| o == first)) {
        return Some(match bodies.as_slice() {
            [body] => (tr!("joint.one_body", body = body.as_str()), Vec::new()),
            _ => (tr!("joint.one_component", bodies = &bodies.join(", ")), bodies),
        });
    }
    // Keep the structural pick warnings above. Do not evaluate draft offsets
    // solely to draw a warning; OK still uses the ordinary command validation.
    if offset_draft {
        return None;
    }
    commands(app, k, inputs).err().map(|e| (e, Vec::new()))
}

/// Both picked parts of a new joint or constraint are grounded: what the dialog says, and the part its
/// Unground button frees (the second pick).
#[derive(Debug, PartialEq)]
pub(crate) struct GroundedSides {
    pub why: String,
    pub occurrence: u64,
    pub name: String,
}

/// The Joint dialog's note when both picks are on parts that can't move (#12867): grounded
/// parts, or the root's own bodies, which never move. A joint between them moves neither. `None`
/// while editing, before both sides are picked, or when either side is on a part that can move.
pub(crate) fn grounded_sides(app: &SolveApp, f: &JointForm, inputs: &[SelInput]) -> Option<GroundedSides> {
    if f.editing.is_some() {
        return None;
    }
    let doc = &app.session.doc;
    let mut occs: Vec<u64> = Vec::new();
    if f.as_built {
        // The components as OK counts them: a component picked whole is one.
        occs = occurrences(&app.session, sel_items(inputs, 0), &f.whole_components);
    } else {
        for pick in (0..2).filter_map(|row| sel_items(inputs, f.side_start(row)).first()) {
            let occ = side_occurrence(&app.session, pick)?;
            if !occs.contains(&occ) {
                occs.push(occ);
            }
        }
    }
    let [a, b] = occs.as_slice() else { return None };
    let joint = if f.name.trim().is_empty() { f.unnamed(doc) } else { f.name.trim().to_string() };
    neither_moves(doc, &joint, (*a, *b))
}

/// What a dialog says when `joint`, between two parts that can't move (grounded, or 0, the root),
/// would move neither, and the part its Unground button frees: the second, or the one that isn't
/// the root. `None` when one of them can move, or both are the same part.
pub(crate) fn neither_moves(doc: &solidcraft_engine::doc::Document, joint: &str, parts: (u64, u64)) -> Option<GroundedSides> {
    let grounded = |o: u64| doc.occurrences.iter().find(|x| x.id == o && x.grounded);
    let (why, free) = match parts {
        (a, b) if a == b => return None,
        (0, o) | (o, 0) => {
            let free = grounded(o)?;
            (tr!("joint.moves_neither_root", joint = joint, occurrence = &free.name), free)
        }
        (a, b) => {
            let (oa, ob) = (grounded(a)?, grounded(b)?);
            (tr!("joint.moves_neither", joint = joint, a = &oa.name, b = &ob.name), ob)
        }
    };
    Some(GroundedSides { why, occurrence: free.id, name: free.name.clone() })
}

/// The occurrence a joint side picked on `pick` holds (0: the root). A face, edge, vertex or body
/// is held through the placement it was picked on; a component's plane or axis names its
/// occurrence as the joint command does ([`snap_of`]). `None` for a pick no part owns here.
fn side_occurrence(s: &Session, pick: &Sel) -> Option<u64> {
    match pick {
        Sel::Plane { .. } | Sel::Axis { .. } => snap_of(s, pick)?.param.get("occurrence")?.as_u64(),
        _ => placement_of_body(s, body_of(pick)?).map(|path| solidcraft_engine::doc::joints::origin_anchor(&s.doc, &path).0),
    }
}

/// The components picked whole in As-built and Rigid Group, the windows that count them so.
fn whole_picks(k: &Asm) -> Option<&Vec<WholeComponent>> {
    match k {
        Asm::Joint(f) if f.as_built => Some(&f.whole_components),
        Asm::RigidGroup { whole_components } => Some(whole_components),
        _ => None,
    }
}

/// As-built and Rigid Group's components picked whole, to change.
fn whole_picks_mut(k: &mut Kind) -> Option<&mut Vec<WholeComponent>> {
    match k {
        Kind::Assembly(Asm::Joint(f)) if f.as_built => Some(&mut f.whole_components),
        Kind::Assembly(Asm::RigidGroup { whole_components }) => Some(whole_components),
        _ => None,
    }
}

/// Whether two states of a window hold the same components picked whole: a row click that changes
/// only them goes back with Undo as a pick does.
pub(crate) fn same_whole_picks(a: &Kind, b: &Kind) -> bool {
    let of = |k: &Kind| match k {
        Kind::Assembly(k) => whole_picks(k).cloned(),
        _ => None,
    };
    of(a) == of(b)
}

/// Drops the components picked whole that Components no longer holds all of. A body one of them
/// added and Components still holds passes to another that holds it, so that one's second row
/// click takes it out (#30313), as after a row's own second click ([`row_picks_bodies`]).
fn keep_held_whole_picks(whole: &mut Vec<WholeComponent>, picked: &[Sel]) {
    let held = |b: &String| picked.contains(&Sel::Body { name: b.clone() });
    let (kept, dropped): (Vec<WholeComponent>, Vec<WholeComponent>) = whole.drain(..).partition(|w| w.bodies.iter().all(held));
    *whole = kept;
    for b in dropped.iter().flat_map(|w| &w.added).filter(|b| held(b)) {
        for w in whole.iter_mut().filter(|w| w.bodies.contains(b) && !w.added.contains(b)) {
            w.added.push(b.clone());
        }
    }
}

/// As-built, Rigid Group: the component placed at `path` was picked whole, as these bodies, of
/// which it put `added` into Components. Kept while Components holds them all.
pub(crate) fn picked_whole_component(d: &mut Dialog, path: &[u64], bodies: &[String], added: &[String]) {
    let held = d.inputs.first().is_some_and(|i| bodies.iter().all(|b| i.items.contains(&Sel::Body { name: b.clone() })));
    let Some(whole_components) = whole_picks_mut(&mut d.kind) else { return };
    if held && !bodies.is_empty() && !whole_components.iter().any(|w| w.path == path) {
        whole_components.push(WholeComponent { path: path.to_vec(), bodies: bodies.to_vec(), added: added.to_vec() });
    }
}

/// A component's Browser row clicked while a window takes bodies: `offer` puts `bodies` in (`true`:
/// only adds) or toggles them (`false`), and says whether the window took them. As-Built and Rigid
/// Group count a component picked by its row whole (#30313): a second click on that row takes out
/// only the bodies it added and no other whole pick holds, and hands those another one holds to
/// it, so its own second click takes them out; a row with bodies not yet picked adds them; a row
/// whose bodies are all picked adds it as a component of its own when it is nested with one picked
/// whole, and otherwise takes them out. Other windows toggle the bodies.
pub(crate) fn row_picks_bodies(
    app: &mut SolveApp,
    path: &[u64],
    bodies: &[String],
    offer: impl FnOnce(&mut SolveApp, &[String], bool) -> bool,
) -> bool {
    let state = app.dialog.as_ref().and_then(|d| match &d.kind {
        Kind::Assembly(k) => whole_picks(k).map(|whole| (whole.clone(), d.inputs.first().map(|i| i.items.clone()).unwrap_or_default())),
        _ => None,
    });
    let Some((whole, items)) = state else { return offer(app, bodies, false) };
    let picked = |b: &String| items.contains(&Sel::Body { name: b.clone() });
    let before = whole.len();
    if let Some(own) = whole.iter().find(|w| w.path == path) {
        let held_elsewhere = |b: &String| whole.iter().any(|w| w.path != path && w.bodies.contains(b));
        let (kept, out): (Vec<String>, Vec<String>) = own.added.iter().filter(|b| picked(b)).cloned().partition(|b| held_elsewhere(b));
        // Nothing of its own to take out: adding what is all there already changes nothing, and
        // still asks the window whether it takes bodies now.
        let took = if out.is_empty() { offer(app, bodies, true) } else { offer(app, &out, false) };
        if took && let Some(d) = app.dialog.as_mut() {
            if let Some(list) = whole_picks_mut(&mut d.kind) {
                list.retain(|w| w.path != path);
                for w in list.iter_mut() {
                    for b in kept.iter().filter(|b| w.bodies.contains(b)) {
                        if !w.added.contains(b) {
                            w.added.push(b.clone());
                        }
                    }
                }
            }
            d.drag_undo.picked();
        }
        return took;
    }
    let added: Vec<String> = bodies.iter().filter(|b| !picked(b)).cloned().collect();
    let nested = whole.iter().any(|w| path.starts_with(&w.path) || w.path.starts_with(path));
    if added.is_empty() && !nested {
        return offer(app, bodies, false);
    }
    let took = offer(app, bodies, true);
    if took && let Some(d) = app.dialog.as_mut() {
        picked_whole_component(d, path, bodies, &added);
        // A row that only counts its component whole picks nothing into Components: it still goes
        // back with Undo.
        if whole_picks_mut(&mut d.kind).is_some_and(|list| list.len() != before) {
            d.drag_undo.picked();
        }
    }
    took
}

/// As-built without exactly two components in Components: they are still being picked, or one
/// is to be taken out (OK takes exactly two).
pub(crate) fn as_built_wants_components(s: &Session, d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Assembly(Asm::Joint(f)) if f.as_built && occurrences(s, sel_items(&d.inputs, 0), &f.whole_components).len() != 2)
}

/// The occurrences of picked bodies (deduplicated, in pick order). A body of a component picked
/// whole counts as that component, also when a sub-component places it; where several whole picks
/// hold it (a component and its sub-component), as each of them, in the order they were picked.
fn occurrences(s: &Session, items: &[Sel], whole: &[WholeComponent]) -> Vec<u64> {
    let mut out = Vec::new();
    for x in items {
        let Sel::Body { name } = x else { continue };
        let mut held: Vec<u64> = whole.iter().filter(|w| w.bodies.contains(name)).filter_map(|w| w.path.last().copied()).collect();
        if held.is_empty() {
            held.extend(occurrence_of_body(s, name));
        }
        for o in held {
            if !out.contains(&o) {
                out.push(o);
            }
        }
    }
    out
}

/// Pack successive picks from the same placement into one transfer. A world label for
/// another placement needs both its definition name and the placement that was picked.
fn new_component_moves(s: &Session, bodies: Vec<String>) -> Result<Vec<(String, Value)>, String> {
    if bodies.is_empty() {
        return Ok(Vec::new());
    }
    let model = s.model.state();
    let placements: HashMap<_, _> = if bodies.iter().any(|name| model.body(name).is_none()) {
        s.doc
            .body_frames_with_source(&model)
            .into_iter()
            .filter_map(|(world, source, _, path, _)| (world != source && !path.is_empty()).then_some((world, (source, path))))
            .collect()
    } else {
        HashMap::new()
    };
    let mut seen = HashSet::new();
    let mut groups: Vec<(Option<Vec<u64>>, Vec<String>)> = Vec::new();
    for picked in bodies {
        let (body, path) = match placements.get(&picked) {
            Some((name, path)) => (name.clone(), Some(path.clone())),
            None => (picked, None),
        };
        if !seen.insert(body.clone()) {
            return Err(tr!("ui.new_component_one_placement_per_body").into());
        }
        if let Some((from, names)) = groups.last_mut()
            && *from == path
        {
            names.push(body);
        } else {
            groups.push((path, vec![body]));
        }
    }
    Ok(groups
        .into_iter()
        .map(|(path, names)| {
            let mut params = json!({ "bodies": names, "component": s.doc.next_id.max(1) });
            if let Some(path) = path {
                params["from_path"] = json!(path);
            }
            ("component.move_bodies".into(), params)
        })
        .collect())
}

/// The commands the dialog's OK runs.
pub fn commands(app: &SolveApp, k: &Asm, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let s = &app.session;
    let snap = |i: usize, what: &str| -> Result<SnapPt, String> {
        inputs.get(i).and_then(|inp| inp.items.first().and_then(|x| snap_in(app, inp, x))).ok_or_else(|| format!("select {what} first"))
    };
    let eval = |e: &str, kind: ValueKind| -> Result<f64, String> {
        if e.trim().is_empty() { Ok(0.0) } else { crate::length_input::eval(&s.doc, e, kind).map_err(|e| e.to_string()) }
    };
    let cmd = |id: &str, p: Value| vec![(id.to_string(), p)];
    Ok(match k {
        Asm::FromBodies { history } => {
            let bodies = crate::dialogs::resolve_sel_body_names(&s.doc, &s.model.state(), sel_items(inputs, 0));
            if bodies.is_empty() {
                return Err(tr!("ui.components_from_bodies_required").into());
            }
            let mut p = json!({ "bodies": bodies });
            if *history {
                p["history"] = json!(true);
            }
            cmd("component.from_bodies", p)
        }
        Asm::NewComponent { name, activate } => {
            let picked = sel_items(inputs, 0);
            let bodies = crate::dialogs::resolve_sel_body_names(&s.doc, &s.model.state(), picked);
            if !picked.is_empty() && bodies.is_empty() {
                return Err(tr!("ui.components_from_bodies_required").into());
            }
            let mut p = json!({ "activate": activate });
            if !name.trim().is_empty() {
                p["name"] = json!(name.trim());
            }
            let mut out = cmd("component.create", p);
            // `run_new_component` sends the moves with the id the create returned (#21840).
            out.extend(new_component_moves(s, bodies)?);
            out
        }
        Asm::Joint(f) => {
            if let Some(kind) = f.matched_face_kind(app, inputs) {
                let a = snap(1, "component 2's joint origin")?;
                let b = snap(0, "component 1's joint origin")?;
                let mut p = json!({ "type": kind, "a": a.param, "b": b.param, "flip": f.flip, "capture": f.capture_position });
                match kind {
                    JointKind::Planar => {
                        p["match_planar_faces"] = json!(true);
                        p["offset"] = json!(f.offset[2]);
                    }
                    JointKind::LineOnPlane => {
                        p["match_tangent_faces"] = json!(true);
                        p["offset"] = json!(f.offset[2]);
                    }
                    _ => p["match_round_faces"] = json!(true),
                }
                if !f.name.trim().is_empty() {
                    p["name"] = json!(f.name.trim());
                }
                if f.joint_kind() == kind {
                    p["limits"] = json!(f.limits.iter().map(|(on, lo, hi)| if *on { json!([lo, hi]) } else { Value::Null }).collect::<Vec<_>>());
                }
                return Ok(cmd("joint.create", p));
            }
            let alignment = alignment_params(s, f, inputs)?;
            let kind = TYPES.get(f.kind).copied().unwrap_or("rigid");
            let jk = f.joint_kind();
            let custom_name = f.name.trim();
            let limits: Vec<Value> =
                f.limits.iter().take(jk.dofs().len()).map(|(on, lo, hi)| if *on { json!([lo, hi]) } else { Value::Null }).collect();
            if let Some(id) = f.editing {
                let mut p = json!({"joint": id, "type": kind});
                let xy = if f.keep_in_place {
                    p["keep_in_place"] = json!(true);
                    None
                } else {
                    p["flip"] = json!(f.flip);
                    p["offset"] = json!(f.offset[2]);
                    let lateral = f.lateral_offsets(&app.session.doc);
                    let xy = if lateral { Some([eval(&f.offset[0], ValueKind::Length)?, eval(&f.offset[1], ValueKind::Length)?]) } else { None };
                    if lateral && f.offset_shown.is_none() {
                        // Side A's frame wasn't found when the dialog opened: the offsets show as kept.
                        p["offset_x"] = if f.offset[0].trim().is_empty() { json!(0.0) } else { json!(f.offset[0]) };
                        p["offset_y"] = if f.offset[1].trim().is_empty() { json!(0.0) } else { json!(f.offset[1]) };
                    }
                    // The angle only when the user changed it: a side moved without it turns B as joint.create would.
                    if f.angle != f.angle_shown {
                        p["angle"] = json!(f.angle);
                    }
                    xy
                };
                if !custom_name.is_empty() && !f.shows_kind_name() {
                    p["name"] = json!(custom_name);
                }
                // A side picked again moves the joint's attachment there; one left as it was keeps its origin.
                for (i, key) in ["a", "b"].into_iter().enumerate() {
                    let start = f.side_start(i);
                    if f.between_faces[i] {
                        let unchanged = f.between_sides[i]
                            .as_ref()
                            .is_some_and(|saved| (0..3).all(|k| inputs.get(start + k).and_then(|inp| inp.items.first()) == saved[k].as_ref()));
                        if !unchanged {
                            p[key] = between_faces_param(app, inputs, start)?;
                        }
                    } else {
                        let picked = sel_items(inputs, start).first();
                        if f.between_sides[i].is_some() || picked != f.sides[i].as_ref() {
                            let what = if i == 0 { "component 1's joint origin" } else { "component 2's joint origin" };
                            p[key] = snap(start, what)?.param;
                        }
                    }
                }
                let old = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or("joint no longer exists")?;
                if jk == JointKind::Revolute && f.reverse != old.reverse {
                    p["reverse"] = json!(f.reverse);
                }
                for (i, (key, origin)) in [("a_alignment", &old.a), ("b_alignment", &old.b)].into_iter().enumerate() {
                    if alignment[i].is_some()
                        || matches!(
                            &origin.snap,
                            Snap::FaceCenter { x: Some(XRef::Planar { .. } | XRef::Reference { .. }), .. }
                                | Snap::CircleCenter { x: Some(XRef::Planar { .. } | XRef::Reference { .. }), .. }
                                | Snap::Plane { x: Some(XRef::Planar { .. } | XRef::Reference { .. }), .. }
                                | Snap::Axis { x: Some(XRef::Planar { .. } | XRef::Reference { .. }), .. }
                                | Snap::SketchPoint { x: Some(XRef::Planar { .. } | XRef::Reference { .. }), .. }
                        )
                    {
                        p[key] = alignment[i].clone().unwrap_or(Value::Null);
                    }
                }
                if !f.keep_in_place
                    && let (Some([x, y]), Some(shown)) = (xy, &f.offset_shown)
                {
                    // Offset X and Y go along world axes; the joint keeps them along A's frame
                    // (#23822). Left as shown on a joint that turns no other way, they aren't sent,
                    // so the joint keeps its own offsets and their expressions exactly.
                    let turns = ["a", "b", "angle", "a_alignment", "b_alignment", "reverse"].iter().any(|k| p.get(k).is_some())
                        || f.flip != old.flip
                        || f.joint_kind() != old.kind;
                    if turns || [&f.offset[0], &f.offset[1]] != [&shown[0], &shown[1]] {
                        let [ox, oy] = if f.linked_as_opened.is_some() {
                            // `joint.edit` refuses this joint and says why: there is no frame to solve.
                            [json!(f.offset[0]), json!(f.offset[1])]
                        } else {
                            let m = offset_map(&solved_a_frame(s, "joint.edit", &p, Some(id))?, 1.0)?;
                            frame_offsets(&m, [&f.offset[0], &f.offset[1]], [x, y])
                        };
                        (p["offset_x"], p["offset_y"]) = (ox, oy);
                    }
                }
                let mut out = cmd("joint.edit", p);
                for (i, l) in limits.iter().enumerate() {
                    let p = match l.as_array() {
                        Some(a) => json!({"joint": id, "index": i, "min": a.first(), "max": a.get(1)}),
                        None => json!({"joint": id, "index": i}),
                    };
                    out.push(("joint.limits".into(), p));
                }
                let saved = app.session.doc.assembly.joints.iter().find(|j| j.id == id);
                let (was, saved) = saved.map_or((jk, &[][..]), |j| (j.kind, j.dynamics.as_slice()));
                for (i, row) in f.dynamics.iter().enumerate().take(jk.dofs().len()) {
                    // What the joint saves for this value under the type it had: the value of the
                    // same name, as `select_kind` finds it, never an angle's for a distance.
                    let before = jk.dofs().get(i).and_then(|name| was.dofs().iter().position(|n| n == name));
                    let kept = before.and_then(|k| saved.get(k).copied().flatten());
                    if row.iter().all(|x| x.trim().is_empty()) && kept.is_none() && !saved.get(i).is_some_and(Option::is_some) {
                        continue;
                    }
                    let mut p = json!({"joint": id, "index": i});
                    for (key, text) in ["effort", "velocity", "damping", "friction"].into_iter().zip(row) {
                        if !text.trim().is_empty() {
                            let x = crate::ui_kit::parse_number(text);
                            let x = x.ok_or_else(|| format!("{}: {text}", solidcraft_ui_text::tr_label("Not a number")))?;
                            p[key] = json!(x);
                        }
                    }
                    // The armature and the drive have no fields here: what the joint saves is kept.
                    if let Some(d) = kept {
                        if let Some(a) = d.armature {
                            p["armature"] = json!(a);
                        }
                        if let Some(drive) = d.drive {
                            (p["drive_stiffness"], p["drive_damping"], p["drive_target"]) =
                                (json!(drive.stiffness), json!(drive.damping), json!(drive.target));
                        }
                    }
                    out.push(("joint.dynamics".into(), p));
                }
                // Nothing changed on a linked design's joint: its motion plays, and OK closes.
                if f.linked_as_opened.as_ref() == Some(&out) {
                    return Ok(Vec::new());
                }
                return Ok(out);
            }
            if f.as_built {
                let occs = occurrences(s, sel_items(inputs, 0), &f.whole_components);
                if occs.len() != 2 {
                    return Err("select two components".into());
                }
                let mut p = json!({"type": kind, "a": occs.first(), "b": occs.get(1), "limits": limits});
                if !custom_name.is_empty() {
                    p["name"] = json!(custom_name);
                }
                if let Some(x) = inputs.get(1).and_then(|inp| inp.items.first().and_then(|x| snap_in(app, inp, x))) {
                    p["at"] = x.param;
                }
                return Ok(cmd("joint.as_built", p));
            }
            let side_snap = |row: usize, what: &str| -> Result<SnapPt, String> {
                let start = f.side_start(row);
                if f.between_faces[row] {
                    let param = between_faces_param(app, inputs, start)?;
                    Ok(between_faces_snap_pt(app, &param).unwrap_or(SnapPt { at: Vec3::ZERO, z: Vec3::Z, kind: SnapKind::FaceCenter, param }))
                } else {
                    snap(start, what)
                }
            };
            let (a, b) = (side_snap(f.primary_order[0], "component 1's joint origin")?, side_snap(f.primary_order[1], "component 2's joint origin")?);
            let placed = |x: &SnapPt| (x.param.get("occurrence").cloned(), x.param.get("path").cloned());
            if a.param.get("occurrence").is_some() && placed(&a) == placed(&b) {
                return Err("the two origins are on the same component".into());
            }
            let (x, y) = (eval(&f.offset[0], ValueKind::Length)?, eval(&f.offset[1], ValueKind::Length)?);
            if (x.abs() > 1e-12 || y.abs() > 1e-12) && alignment.iter().any(Option::is_some) {
                return Err("Secondary alignment needs Offset X and Offset Y to be zero".into());
            }
            // Picked origins mate by default (the engine's default: B's z opposite A's, faces
            // meet face to face, a pin goes into its hole); the dialog's Flip is the command's
            // `flip`, which turns B the other way. Component 1's origin stays on what was picked,
            // so it follows that face or edge.
            let mut p = json!({"type": kind, "a": a.param, "b": b.param, "flip": f.flip,
                "offset_x": 0.0, "offset_y": 0.0, "offset": f.offset[2], "angle": f.angle, "limits": limits});
            if jk == JointKind::Revolute && f.reverse {
                p["reverse"] = json!(true);
            }
            if !custom_name.is_empty() {
                p["name"] = json!(custom_name);
            }
            p["capture"] = json!(f.capture_position);
            for (i, key) in ["a_alignment", "b_alignment"].into_iter().enumerate() {
                if let Some(value) = &alignment[i] {
                    p[key] = value.clone();
                }
            }
            if !plain_zero(&f.offset[0]) || !plain_zero(&f.offset[1]) {
                // Offset X and Y go along world axes; the joint keeps them along A's frame (#23822).
                let sign = if f.primary_order[0] == 0 { 1.0 } else { -1.0 };
                let m = offset_map(&solved_a_frame(s, "joint.create", &p, None)?, sign)?;
                let [ox, oy] = frame_offsets(&m, [&f.offset[0], &f.offset[1]], [x, y]);
                (p["offset_x"], p["offset_y"]) = (ox, oy);
            }
            cmd("joint.create", p)
        }
        Asm::JointOrigin { name, frame, between_faces, .. } => {
            let mut p = if *between_faces { between_faces_param(app, inputs, 0)? } else { snap(0, "a snap")?.param };
            if !name.trim().is_empty() {
                p["name"] = json!(name.trim());
            }
            if *frame {
                p["export_frame"] = json!(true);
            }
            cmd("joint.origin", p)
        }
        Asm::RigidGroup { whole_components } => {
            let items = sel_items(inputs, 0);
            let occs = occurrences(s, items, whole_components);
            if occs.len() < 2 {
                // A component picked whole is one component, not bodies to separate.
                if occs.len() == 1 && whole_components.is_empty() && items.len() > 1 && items.iter().all(|x| matches!(x, Sel::Body { .. })) {
                    return Err(tr!(
                        "joint.rigid_group_one_component",
                        count = &items.len().to_string(),
                        command = solidcraft_ui_text::tr_by_id("cmd.component_from_bodies")
                    ));
                }
                return Err(tr!("joint.rigid_group_select_components").into());
            }
            cmd("joint.rigid_group", json!({ "occurrences": occs }))
        }
        Asm::Drive { joint, values, .. } => {
            let list = drivable(s);
            let j = s.doc.assembly.joints.get(*joint).ok_or_else(|| drive_empty_message(s).to_string())?;
            // A rigid, suppressed, or 0-DOF joint has nothing to drive: the dialog says why (#6981).
            if !list.contains(joint) {
                return Err(drive_blocked_message(j));
            }
            cmd("joint.drive", json!({"joint": j.id, "values": values}))
        }
        Asm::MotionLink { a, b, ia, ib, ratio, offset, editing, .. } => {
            let js = &s.doc.assembly.joints;
            let (Some(ja), Some(jb)) = (js.get(*a), js.get(*b)) else { return Err("needs two joints".into()) };
            if ja.id == jb.id {
                return Err("link two different joints".into());
            }
            // The offset as typed: the engine reads it in Joint 2's units (deg or mm), and the
            // ratio in Joint 2's units per Joint 1's.
            let ratio = eval(ratio, ValueKind::Unitless)?;
            let mut p = json!({"a": ja.id, "b": jb.id, "ia": ia, "ib": ib, "ratio": ratio, "offset": offset.trim()});
            if let Some(index) = editing {
                p["link"] = json!(index);
            }
            cmd("joint.motion_link", p)
        }
        Asm::Coupling(f) => return crate::dialogs_coupling::commands(app, f, inputs),
        Asm::Cam(f) => return crate::dialogs_coupling::cam::commands(app, f, inputs),
        Asm::Constrain(f) => return crate::dialogs_constrain::commands(app, f, inputs),
        // The check runs from its Compute button; OK only closes.
        Asm::Interference { .. } | Asm::SocketReach { .. } => Vec::new(),
        Asm::Trace(f) => cmd("motion.trace.keep", trace::params(s, f, inputs)?),
    })
}

/// Moves a playing joint on to the step of its motion that is due, one round of `steps` steps
/// taking `seconds`: each step is a preview. While the preview is refused (a minimum above the
/// maximum), the motion stands still, so the refusal stays on screen instead of coming and going
/// with every step. It goes on once another input is accepted.
pub(crate) fn play_on(app: &SolveApp, host: &impl ToolBody, phase: &mut f64, seconds: f64, steps: f64) {
    if app.preview.error.is_some() {
        return;
    }
    *phase = ((host.time_seconds() / seconds).fract() * steps).floor() / steps;
    host.request_frame_after(std::time::Duration::from_millis(30));
}

/// The preview's commands: OK's, with the joint's values playing its motion while animating.
pub fn animate(app: &SolveApp, k: &Asm, cmds: &mut Vec<(String, Value)>) {
    if let Asm::Coupling(f) = k {
        crate::dialogs_coupling::animate(&app.session, f, cmds);
    }
    if let Asm::Cam(f) = k {
        crate::dialogs_coupling::cam::animate(&app.session, f, cmds);
    }
    let Asm::Joint(f) = k else { return };
    if !f.animate {
        return;
    }
    let kind = f.joint_kind();
    let tau = std::f64::consts::TAU;
    let wave = (f.phase * tau).det_sin();
    let values: Vec<String> = (0..kind.dofs().len())
        .map(|i| {
            let limited = f.limits.get(i).filter(|l| l.0);
            let angle = kind.is_angle(i);
            let vk = if angle { ValueKind::Angle } else { ValueKind::Length };
            match limited.and_then(|(_, lo, hi)| {
                Some((crate::length_input::eval(&app.session.doc, lo, vk).ok()?, crate::length_input::eval(&app.session.doc, hi, vk).ok()?))
            }) {
                // Back and forth between the limits.
                Some((lo, hi)) => {
                    let v = lo + (hi - lo) * (0.5 - 0.5 * (f.phase * tau).det_cos());
                    if angle { format!("{} deg", v.to_degrees()) } else { format!("{v} mm") }
                }
                None if angle && i == 0 => format!("{} deg", f.phase * 360.0),
                None if angle => format!("{} deg", 30.0 * wave),
                None => format!("{} mm", 20.0 * wave),
            }
        })
        .collect();
    let drive = match f.editing {
        Some(id) => Some(id),
        None => match cmds.iter_mut().find(|(c, _)| c == "joint.create") {
            Some((_, p)) => {
                p["values"] = json!(values);
                None
            }
            // As-built joints start at zero: drive the new one after it is made.
            None => app.session.next_item_id().ok(),
        },
    };
    if let Some(id) = drive {
        cmds.push(("joint.drive".into(), json!({"joint": id, "values": values})));
    }
}

/// Joint and drive previews: the commands run on a scratch copy and the placed model before and
/// after is compared, so the components that move show where they go (`None`: not such
/// commands).
pub fn world_preview(s: &Session, cmds: &[(String, Value)], colors: Colors) -> Option<Result<Built, String>> {
    // Any feature, when components are placed away from their frames: the preview must show
    // the world the viewport shows.
    // An edited Capture Position too, renamed or not: it only places occurrences (#28548).
    let capture = |c: &str, p: &Value| c == "timeline.redefine" && p.get("command").and_then(Value::as_str) == Some("component.capture_position");
    let edits_capture = cmds.iter().any(|(c, p)| capture(c, p));
    let moves = cmds.iter().all(|(c, p)| MOVES.contains(&c.as_str()) || capture(c, p) || (edits_capture && c == "timeline.rename"));
    let was_placed = moves || solidcraft_engine::frames::placed(s);
    // A plugin's run can make a component and move it, in a design that has none placed yet:
    // only its result says so, and that is where the component has to show.
    let plugin = cmds.iter().any(|(c, _)| c == "plugin.run");
    if cmds.is_empty() || !(was_placed || plugin) {
        return None;
    }
    let mut preview = match s.preview_visible_world(cmds) {
        Ok(preview) => preview,
        Err(error) => return Some(Err(error.to_string())),
    };
    let stopped = cmds
        .iter()
        .zip(&preview.replies)
        .find(|((c, _), r)| {
            c == "joint.drive"
                && (r["stopped_by_loop"].is_object()
                    || r["stopped_by_contact"].is_object()
                    || r["unconnected"].is_string()
                    || nothing_moved_why(r).is_some())
        })
        .map(|(_, r)| r.clone());
    // Keep the placement report for Constrain's freedom line. Its round-part Center mode
    // creates a line-on-plane joint rather than a planar constraint.
    let placed =
        cmds.iter().zip(&preview.replies).find(|((c, _), _)| c.starts_with("assembly.constraint.") || c == "joint.create").map(|(_, r)| r.clone());
    let contact = crate::dialogs_move::contact::Previewed::of_preview(s, cmds, &preview.replies);
    let plugin_view = cmds.iter().zip(&preview.replies).rev().find(|((c, _), _)| c == "plugin.run").and_then(|(_, reply)| reply.get("view")).cloned();
    let before = preview.before.clone();
    let shown_after: Vec<_> = preview.after.sketches.iter().filter(|sketch| preview.shown_sketches.contains(&sketch.feature)).cloned().collect();
    // A Frame Member's tubes, for its dialog to pick (#15705).
    let centrelines = crate::dialogs_frame::centrelines(&preview);
    // A moved component looks like itself (no new surface), with its old place as the ghost; Ghost
    // Frame Members' new tubes keep their see-through tint (`preview::colors`). A plugin can both
    // move and make bodies: the builder distinguishes them per body.
    let colors = if was_placed && !plugin {
        let new_body = if colors.glass_new { colors.new_body } else { colors.body };
        Colors { added: colors.body, new_body, ..colors }
    } else {
        colors
    };
    let scene = if cmds.iter().all(|(id, _)| id.starts_with("joint.")) {
        WorldScene::JointMotion
    } else if cmds.iter().all(|(id, _)| id == "plugin.run") {
        // A plugin run's new bodies as Run leaves them: in their colours (#19707), and
        // see-through where they are, so a part shows through the stock around it (#33150).
        WorldScene::PluginRun
    } else if let Some(body) = contact.as_ref().and_then(|stop| stop.limiting_body()) {
        WorldScene::Lit(body)
    } else {
        WorldScene::Feature
    };
    Some(build_world_scene(&mut preview, colors, scene).map(|mut built| {
        // As a preview of the design unplaced says it (#35111): its Combine, Pattern and Mirror run
        // their cut here instead.
        built.sealed = preview.model.sealed_by_cut(&preview.doc, preview.replies.iter().filter_map(|r| r.get("feature").and_then(Value::as_u64)));
        if cmds.iter().any(|(id, _)| matches!(id.as_str(), "joint.create" | "joint.edit")) {
            let raw = s.model.state();
            let before_frames = s.placed_document().body_frames_with_source(&raw);
            let mut to_document = std::collections::HashMap::new();
            for (name, _, _, _, frame) in preview.shown_doc.body_frames_with_source(&raw) {
                if let Some((_, _, _, _, before)) = before_frames.iter().find(|(old, ..)| old == &name)
                    && let Ok(inverse) = solidcraft_kernel::affine::inverse(&frame)
                    && let Ok(mapping) = solidcraft_kernel::affine::then(&inverse, before)
                {
                    to_document.insert(name, mapping);
                }
            }
            // A new Joint may move an entire rigid group. Ease only when the same
            // rigid motion places every replaced body; the solved preview remains exact.
            if cmds.iter().any(|(id, _)| id == "joint.create") {
                let common_motion =
                    built.replaced.first().and_then(|name| to_document.get(name)).and_then(|m| solidcraft_kernel::affine::inverse(m).ok());
                built.align_motion = common_motion.filter(|motion| {
                    !crate::dialogs_align::near_pose(motion, &solidcraft_engine::doc::IDENTITY)
                        && built.replaced.iter().all(|name| {
                            to_document
                                .get(name)
                                .and_then(|m| solidcraft_kernel::affine::inverse(m).ok())
                                .is_some_and(|m| crate::dialogs_align::near_pose(&m, motion))
                        })
                });
            }
            let fixed_occurrences = cmds
                .iter()
                .zip(&preview.replies)
                .find(|((id, _), _)| matches!(id.as_str(), "joint.create" | "joint.edit"))
                .and_then(|(_, reply)| reply["fixed"].as_array())
                .map(|items| items.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default();
            built.interaction = Some(crate::preview::JointInteraction {
                source_revision: s.revision,
                fixed_occurrences,
                document: preview.doc.clone(),
                state: preview.after.clone(),
                to_document,
            });
        }
        built.align_moves = crate::dialogs_align::shown_moves(s, &preview, cmds, &built.replaced);
        built.stopped = stopped;
        built.placed = placed;
        built.report = contact.and_then(|stop| serde_json::to_value(stop).ok());
        built.plugin_view = plugin_view;
        if plugin {
            // Match committed Fit with every sketch shown after the run, even unchanged ones.
            // The preview diff separately retains changed geometry, including hidden sketches.
            built.bounds = shown_after.iter().fold(built.bounds, |b, sketch| b.union(&solidcraft_engine::view::sketch_bounds(sketch)));
        }
        // Deleting the last body still draws its removed-material ghost.
        if plugin && built.bounds.is_empty() && !built.replaced.is_empty() {
            built.bounds = crate::preview::state_bounds(&before);
        }
        built.centrelines = centrelines;
        crate::preview::finish_placed_mirror(s, cmds, preview, &mut built);
        built
    }))
}

/// Draw a placed model before and after an assembly edit using the common preview scene.
pub(crate) fn build_world_preview(mut preview: solidcraft_engine::Preview, colors: Colors) -> Result<Built, String> {
    build_world_scene(&mut preview, colors, WorldScene::Feature)
}

/// What [`build_world_scene`] draws the placed model's change as.
#[derive(Clone, Copy)]
enum WorldScene<'a> {
    /// A feature: its new and changed bodies, in the preview's colours.
    Feature,
    /// Joints posed: the parts where they go, with nothing tinted as new or cut.
    JointMotion,
    /// A plugin's run: as [`WorldScene::Feature`], with its new bodies as Run leaves them.
    PluginRun,
    /// As [`WorldScene::Feature`], with this body in the selected colour.
    Lit(&'a str),
}

fn build_world_scene(preview: &mut solidcraft_engine::Preview, colors: Colors, scene: WorldScene<'_>) -> Result<Built, String> {
    let (before, after) = (&preview.before, &preview.after);
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match scene {
        WorldScene::Feature => crate::preview::build(before, after, colors),
        WorldScene::JointMotion => crate::preview::build_motion(before, after, colors),
        WorldScene::PluginRun => crate::preview::build_plugin_run(preview, colors),
        WorldScene::Lit(body) => crate::preview::build_lit(before, after, colors, body),
    }));
    match built {
        Ok(mut b) => {
            if !colors.ghost {
                b.scene.ghost.clear();
            }
            b.bounds = crate::preview::state_bounds(after);
            // The joints the preview posed: what a reader of the pose sees the preview show.
            b.joints = preview.joints.clone();
            b.routes = preview.routes.take();
            Ok(b)
        }
        Err(_) => Err("the preview failed".into()),
    }
}

/// What a drive that stopped short of the asked values says: where the joint got to and why
/// (`None`: it went all the way). `reply` is `joint.drive`'s result. A drive whose joint is
/// joined to nothing grounded moves nothing, and says which part that is.
pub fn drive_stop(reply: &Value) -> Option<String> {
    if let Some(part) = reply.get("unconnected").and_then(Value::as_str) {
        return Some(tr!("drive.unconnected", part = part));
    }
    // The values come as joint.list gives them: degrees and millimetres.
    let at: Vec<String> = reply
        .get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| Some((v.get("value")?.as_f64()?, v.get("unit")?.as_str()?)))
        .map(|(v, unit)| if unit == "deg" { num((v * 10.0).round() / 10.0, "deg") } else { num((v * 100.0).round() / 100.0, "mm") })
        .collect();
    let at = at.join(", ");
    let name = |v: &Value| v.as_str().unwrap_or_default().to_string();
    if let Some(l) = reply.get("stopped_by_loop").filter(|v| v.is_object()) {
        return Some(tr!("drive.stopped_by_loop", value = &at, joint = &name(&l["joint"])));
    }
    let Some(c) = reply.get("stopped_by_contact").filter(|v| v.is_object()) else {
        return nothing_moved_why(reply).map(str::to_string);
    };
    Some(tr!("drive.stopped_by_contact", value = &at, a = &name(&c["a"]), b = &name(&c["b"])))
}

/// Why a drive moved nothing, as `joint.drive` words it: a joint in error says what is wrong
/// with it, which the Drive Joints dialog used to leave out (#32602).
fn nothing_moved_why(reply: &Value) -> Option<&str> {
    if reply.get("moved").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    reply.get("reason").and_then(Value::as_str)
}

// ---- overlay ----

/// Snap glyphs under the cursor and at the picked origins; the overlap of an interference.
pub fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    /// A mesh's front faces in `colour` at `alpha`, shaded by how they face the view.
    fn shaded_mesh(painter: &egui::Painter, proj: &Proj, m: &Mesh, colour: Color32, alpha: u8) {
        let back = proj.cam.back();
        let mut em = egui::Mesh::default();
        for tri in &m.triangles {
            let Some(ps) = m.tri(tri) else { continue };
            let Some(n) = (ps[1] - ps[0]).cross(ps[2] - ps[0]).normalized() else { continue };
            let facing = n.dot(back);
            if facing <= 0.0 {
                continue;
            }
            let k = 0.55 + 0.45 * facing;
            let shade = |c: u8| (f64::from(c) * k) as u8;
            let fill = Color32::from_rgba_unmultiplied(shade(colour.r()), shade(colour.g()), shade(colour.b()), alpha);
            let sp: Vec<Pos2> = ps.iter().filter_map(|p| proj.to_screen(*p)).collect();
            if sp.len() == 3 {
                let base = em.vertices.len() as u32;
                for p in sp {
                    em.colored_vertex(p, fill);
                }
                em.add_triangle(base, base + 1, base + 2);
            }
        }
        painter.add(egui::Shape::mesh(em));
    }

    // Offset X and Y go along side A's solved plane (Perpendicular and Angle joints turn it away
    // from Component 2's); the arrows show the same axes.
    let a_normal = matches!(&d.kind, Kind::Assembly(Asm::Joint(f)) if !f.as_built).then(|| solved_a_normal(app, d)).flatten();
    // Unchanged Edit Joint sides keep their saved origin (corner, face normal, alignment) instead
    // of recomputing from the lossy `side_pick` selection (#32129).
    let saved_sides: [Option<(usize, SnapPt)>; 2] = match &d.kind {
        Kind::Assembly(Asm::Joint(f)) if f.editing.is_some() => [0, 1].map(|row| {
            let idx = f.side_start(row);
            let input = d.inputs.get(idx)?;
            saved_joint_side_snap(app, f, row, input).map(|snap| (idx, snap))
        }),
        _ => [None, None],
    };
    let aligning = alignment_side(&d.kind, d.active).is_some();
    let center = matches!(&d.kind, Kind::Assembly(Asm::Constrain(f)) if f.center);
    let between_origin = matches!(&d.kind, Kind::Assembly(Asm::JointOrigin { between_faces: true, .. }));
    let joint_between = match &d.kind {
        Kind::Assembly(Asm::Joint(f)) => f.between_faces,
        _ => [false, false],
    };
    let planar_pair = center || between_origin || joint_between.iter().any(|b| *b);
    let accepting = d.inputs.get(d.active).is_some_and(|i| i.accept == SNAPS || planar_pair && i.accept == PLANAR_FACES) || aligning;
    let under = app.viewport.hover.as_ref().and_then(|h| d.candidate(&app.session, h)).filter(|_| accepting);
    let center_frame = under
        .as_ref()
        .filter(|sel| {
            matches!(sel, Sel::Edge { .. })
                && alignment_pick(&app.session, sel, true).is_ok_and(|reference| reference["reference"]["type"] == "circle_center")
        })
        .and_then(|_| alignment_side(&d.kind, d.active))
        .and_then(|side| primary_alignment_frame(&app.session, d, side));
    let t = Tokens::get();
    let Kind::Assembly(k) = &mut d.kind else { return };
    if let Asm::Interference { overlaps, .. } = k {
        for m in overlaps.iter() {
            shaded_mesh(painter, proj, m, t.interference, 210);
        }
        return;
    }
    // The socket's space, see-through, then the parts of the bodies in its way.
    if let Asm::SocketReach { shown, .. } = k {
        for (i, m) in shown.iter().enumerate() {
            if i == 0 {
                shaded_mesh(painter, proj, m, t.accent, 70);
            } else {
                shaded_mesh(painter, proj, m, t.interference, 210);
            }
        }
        return;
    }
    if let Asm::Trace(f) = k {
        trace::overlay(painter, proj, f);
    }
    // A joint and an ordinary constraint name their two picks. In Center or Between Two Faces,
    // a side's wall picks share a colour, and the resolved midplane origin is shown once both
    // faces are picked.
    let two = !planar_pair && matches!(k, Asm::Joint(_) | Asm::Constrain(_));
    let offsets_shown = matches!(k, Asm::Joint(f) if !f.as_built && f.between_faces == [false, false] && f.lateral_offsets(&app.session.doc));
    let side_0_end = match k {
        Asm::Joint(f) => f.side_len(0),
        _ if center => 2,
        _ => 1,
    };
    let midplane_glyphs: Vec<(SnapPt, Color32)> = match k {
        Asm::JointOrigin { between_faces: true, .. } => {
            between_faces_param(app, &d.inputs, 0).ok().and_then(|p| between_faces_snap_pt(app, &p)).map(|s| vec![(s, t.accent)]).unwrap_or_default()
        }
        Asm::Joint(f) => (0..2)
            .filter(|row| f.between_faces[*row])
            .filter_map(|row| {
                let p = between_faces_param(app, &d.inputs, f.side_start(row)).ok()?;
                let s = between_faces_snap_pt(app, &p)?;
                Some((s, if row == 0 { t.accent } else { t.warning }))
            })
            .collect(),
        _ => Vec::new(),
    };
    let hover = match k {
        Asm::Joint(f) => Some(&mut f.hover),
        Asm::JointOrigin { hover, .. } => Some(hover),
        Asm::Trace(f) => Some(&mut f.hover),
        Asm::Constrain(f) => Some(&mut f.hover),
        _ => None,
    };
    let Some(hover) = hover else { return };
    // The picked origins: Component 1 in the accent colour, Component 2 in orange.
    let picked: Vec<(SnapPt, Color32)> = d
        .inputs
        .iter()
        .enumerate()
        .filter(|(_, i)| i.accept == SNAPS || planar_pair && i.accept == PLANAR_FACES)
        .filter_map(|(n, i)| {
            let color = if between_origin || n < side_0_end { t.accent } else { t.warning };
            saved_sides
                .iter()
                .flatten()
                .find(|(idx, _)| *idx == n)
                .map(|(_, snap)| (snap.clone(), color))
                .or_else(|| i.items.first().and_then(|x| snap_in(app, i, x).map(|snap| (placed_snap(app, x, snap), color))))
        })
        .collect();
    for (n, (s, c)) in picked.iter().enumerate() {
        let tag = format!("Component {}", n + 1);
        glyph(painter, proj, s, *c, app.cam.half_height(), two.then_some(tag.as_str()));
    }
    if offsets_shown
        && let [_, (component_2, _)] = picked.as_slice()
        && let Some(axes) = offset_axes(a_normal.unwrap_or(component_2.z))
    {
        offset_arrows(painter, proj, component_2.at, axes, app.cam.half_height());
    }
    for (s, c) in &midplane_glyphs {
        glyph(painter, proj, s, *c, app.cam.half_height(), None);
    }
    // The snap under the cursor (found again only when the hovered item changes).

    match under {
        Some(sel) => {
            let fresh = aligning || app.preview.interaction.is_some() || !matches!(hover, Some((s, _)) if *s == sel);
            if fresh {
                let snap = if aligning { alignment_marker(app, &sel, center_frame) } else { snap_hovered(app, &sel) };
                *hover = Some((sel.clone(), snap));
            }
            if let Some((_, Some(s))) = hover.as_ref() {
                glyph(painter, proj, s, t.hover_profile_edge, app.cam.half_height(), Some(snap_tag(s)));
            }
        }
        None => *hover = None,
    }
}

/// Convert a raw viewport hover to the pose used by persisted primary picks.
fn authored_hover(app: &SolveApp, sel: &Sel) -> Sel {
    let mut authored = sel.clone();
    if app.preview.active
        && !app.preview.rolled_back
        && let Some(interaction) = &app.preview.interaction
    {
        match &mut authored {
            Sel::Face { body, point, .. } | Sel::Edge { body, point, .. } | Sel::Vertex { body, point } => {
                if let Some(frame) = interaction.to_document.get(body) {
                    *point = solidcraft_engine::doc::apply_point(frame, *point);
                }
            }
            _ => {}
        }
    }
    authored
}

fn alignment_marker(app: &SolveApp, sel: &Sel, center_frame: Option<(Vec3, Vec3)>) -> Option<SnapPt> {
    let authored = authored_hover(app, sel);
    let mut snap = snap_of(&app.session, &authored).or_else(|| {
        let Sel::ExternalSketchCurve { sketch, id } = &authored else { return None };
        let state = app.session.model.state();
        let ss = state.sketch(*sketch)?;
        let curve = ss.sketch.curves.get(ss.sketch.curve_index(id)?)?;
        let solidcraft_engine::sketch::CurveKind::Line { a, b } = curve.kind else { return None };
        let (a, b) = (ss.plane.to_world(ss.sketch.point(a)?), ss.plane.to_world(ss.sketch.point(b)?));
        let occurrence = feature_occurrence(&app.session, *sketch)?;
        let frame = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, occurrence);
        Some(SnapPt {
            at: solidcraft_engine::doc::apply_point(&frame, (a + b) * 0.5),
            z: solidcraft_engine::doc::apply_vector(&frame, b - a).normalized()?,
            kind: SnapKind::EdgeMid,
            param: json!({}),
        })
    })?;
    if let Some((origin, z)) = center_frame
        && let Some(frame) = solidcraft_engine::doc::joints::frame_of(origin, z, Some(snap.at - origin))
    {
        snap.z = Vec3::new(frame[0][0], frame[0][1], frame[0][2]);
    }
    Some(placed_snap(app, &authored, snap))
}

/// Resolve an unchanged Edit Joint side from the joint's saved origin on the displayed pose, so
/// corner and normal details omitted by `side_pick` remain accurate in the gizmo (#32129).
fn saved_joint_side_snap(app: &SolveApp, f: &JointForm, row: usize, input: &SelInput) -> Option<SnapPt> {
    let id = f.editing?;
    if f.between_faces[row] || f.between_sides[row].is_some() {
        return None;
    }
    let selected = input.items.first()?;
    if Some(selected) != f.sides[row].as_ref() {
        return None;
    }
    let joint = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
    let origin = if row == 0 { &joint.a } else { &joint.b };
    let placed;
    let doc = match app.preview.interaction.as_ref().filter(|_| app.preview.active && !app.preview.rolled_back) {
        Some(interaction) => &*interaction.document,
        None => {
            placed = app.session.placed_document();
            &*placed
        }
    };
    let state = app.session.model.state();
    let frame = doc.origin_world(&state, origin).ok()?;
    let at = Vec3::new(frame[3][0], frame[3][1], frame[3][2]);
    let z = Vec3::new(frame[2][0], frame[2][1], frame[2][2]);
    let kind = match &origin.snap {
        Snap::FaceCenter { .. } | Snap::Plane { .. } => SnapKind::FaceCenter,
        Snap::CircleCenter { .. } => SnapKind::CircleCenter,
        Snap::Edge { corner: Some(_), .. } | Snap::Point { .. } | Snap::SketchPoint { .. } | Snap::Frame { .. } => SnapKind::Vertex,
        Snap::Edge { corner: None, .. } | Snap::Axis { .. } => SnapKind::EdgeMid,
        Snap::BetweenFaces { .. } => SnapKind::FaceCenter,
    };
    Some(SnapPt { at, z, kind, param: json!({}) })
}

fn placed_snap(app: &SolveApp, sel: &Sel, mut snap: SnapPt) -> SnapPt {
    if app.preview.active
        && !app.preview.rolled_back
        && let Some(interaction) = &app.preview.interaction
    {
        let frame = body_of(sel)
            .and_then(|body| interaction.to_document.get(body))
            .and_then(|frame| solidcraft_kernel::affine::inverse(frame).ok())
            .or_else(|| {
                let occurrence = alignment_occurrence(&app.session, sel)?;
                let before = solidcraft_engine::doc::joints::occurrence_world(&app.session.doc, occurrence);
                let after = solidcraft_engine::doc::joints::occurrence_world(&interaction.document, occurrence);
                let inverse = solidcraft_kernel::affine::inverse(&before).ok()?;
                solidcraft_kernel::affine::then(&inverse, &after).ok()
            });
        if let Some(frame) = frame {
            snap.at = solidcraft_engine::doc::apply_point(&frame, snap.at);
            snap.z = solidcraft_engine::doc::apply_vector(&frame, snap.z);
        }
    }
    snap
}

/// A snap: its kind's marker at the point and the z axis as an arrow.
fn glyph(painter: &egui::Painter, proj: &Proj, s: &SnapPt, col: Color32, half_height: f64, tag: Option<&str>) {
    let Some(c) = proj.to_screen(s.at) else { return };
    let len = half_height * 2.0 * 0.06;
    plane_disc(painter, proj, s.at, s.z, len * 0.5, col);
    crate::icons::markers::snap(painter, c, proj.to_screen(s.at + s.z * len), s.kind, col, tag);
}

/// Side A's solved normal for the joint the dialog would make or edit (as OK sends it, without
/// lateral offsets); `None` while its picks make none.
fn solved_a_normal(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    let (cmd, p) = crate::dialogs::apply_commands(app, d).ok()?.into_iter().next()?;
    if cmd != "joint.create" && cmd != "joint.edit" {
        return None;
    }
    let a = solved_a_frame(&app.session, &cmd, &p, p.get("joint").and_then(Value::as_u64)).ok()?;
    Some(Vec3::new(a[2][0], a[2][1], a[2][2]))
}

/// Which way Offset X and Offset Y move Component 1: arrows in the X and Y axis colours along
/// `axes` from Component 2's origin `at` (#23822).
fn offset_arrows(painter: &egui::Painter, proj: &Proj, at: Vec3, axes: [Vec3; 2], half_height: f64) {
    let t = Tokens::get();
    let Some(from) = proj.to_screen(at) else { return };
    let len = half_height * 2.0 * 0.06 * 1.5;
    for (dir, col) in axes.into_iter().zip([t.axis_x, t.axis_y]) {
        let Some(to) = proj.to_screen(at + dir * len) else { continue };
        painter.arrow(from, to - from, Stroke::new(3.5, t.icons.marker_halo));
        painter.arrow(from, to - from, Stroke::new(1.5, col));
    }
}

/// The plane a joint origin's z stands square to, as a circle of radius `r` about its point, so
/// the face it lies on reads at a glance however the arrow is foreshortened (#11476).
fn plane_disc(painter: &egui::Painter, proj: &Proj, at: Vec3, z: Vec3, r: f64, col: Color32) {
    const SIDES: usize = 48;
    let Some(z) = z.normalized() else { return };
    let (ax, ay) = (z.any_perp(), z.cross(z.any_perp()));
    let rim: Vec<Pos2> = (0..SIDES)
        .filter_map(|i| {
            let a = std::f64::consts::TAU * i as f64 / SIDES as f64;
            proj.to_screen(at + (ax * a.det_cos() + ay * a.det_sin()) * r)
        })
        .collect();
    if rim.len() < SIDES {
        return;
    }
    let halo = Tokens::get().icons.marker_halo;
    painter.add(egui::Shape::convex_polygon(rim.clone(), col.gamma_multiply(56.0 / 255.0), Stroke::NONE));
    painter.add(egui::Shape::closed_line(rim.clone(), Stroke::new(3.5, halo)));
    painter.add(egui::Shape::closed_line(rim, Stroke::new(1.5, col)));
}

/// What a snap is called (the hover label).
pub(crate) fn snap_name(k: SnapKind) -> &'static str {
    match k {
        SnapKind::FaceCenter => "Face center",
        SnapKind::CircleCenter => "Circle center",
        SnapKind::EdgeMid => "Edge midpoint",
        SnapKind::Vertex => "Vertex",
    }
}

// ---- timeline and browser ----

/// Translate only an automatic name of this row's actual kind. Tree rows put their names in
/// display order themselves, so supply reading order even for right-to-left languages.
pub(crate) fn browser_joint_name(name: &str, kind: JointKind, rule: Option<Constraint>) -> Option<String> {
    let locale = solidcraft_ui_text::locale();
    if matches!(locale.catalog().id, "en" | "en-GB") {
        return None;
    }
    let number = solidcraft_engine::cmd::automatic_joint_suffix(name, kind, rule)?;
    let title = if let Some(c) = rule {
        let rule = locale.reading(&format!("constrain.rule_{}", c.name()))?;
        locale.reading("constrain.browser_name")?.replace("{rule}", rule)
    } else {
        let label = match kind {
            JointKind::Parallel => "ui.parallel",
            JointKind::Perpendicular => "ui.perpendicular",
            JointKind::Angle => "ui.angle",
            _ => kind_label(kind),
        };
        locale.reading("joint.browser_name")?.replace("{kind}", locale.reading(label)?)
    };
    Some(title.replace("{number}", number))
}

/// How a joint row shows a joint: its icon and tooltip. A constraint shows its rule's own icon and
/// "Mate constraint" (the rule, not the joint kind it is kept as); any other joint, its kind.
pub(crate) fn joint_look(kind: JointKind, constraint: Option<Constraint>) -> (&'static str, String) {
    match constraint {
        Some(c) => (crate::dialogs_constrain::rule_icon(c), tr!("constrain.row_tip", rule = crate::dialogs_constrain::label(c))),
        None => ("joint", tr!("joint.row_tip", kind = solidcraft_ui_text::locale().label(kind_label(kind)))),
    }
}

/// What a joint row and chip say on hover after the joint's name and kind.
const JOINT_HINT: &str = "Double-click to edit · right-click for more";

/// A joint's mark (#27039), as a failed feature has one: an error when the last solve after a
/// change left it out (an origin no longer found, an expression that failed), a warning when it
/// disagrees with where the other joints put its parts. None while it is suppressed: the solve
/// leaves it out on purpose.
pub(crate) fn joint_status(app: &SolveApp, id: u64, suppressed: bool) -> Option<crate::ui_kit::Status> {
    let issues = app.session.joint_issues();
    if suppressed || issues.is_empty() {
        None
    } else if issues.errors.contains_key(&id) {
        Some(crate::ui_kit::Status::Error)
    } else {
        issues.conflicts.contains_key(&id).then_some(crate::ui_kit::Status::Warning)
    }
}

/// What a marked joint's tooltip says: its name and `kind` (as [`joint_look`] words it), why the
/// solve left it out or what it conflicts with, then `tail`. None for a joint without a mark.
pub(crate) fn joint_status_tip(app: &SolveApp, id: u64, name: &str, kind: &str, tail: &str) -> Option<crate::ui_kit::StatusTip> {
    let issues = app.session.joint_issues();
    let error = issues.errors.get(&id).map(String::as_str);
    let warning = error.is_none().then(|| issues.conflicts.get(&id).map(String::as_str)).flatten();
    if error.is_none() && warning.is_none() {
        return None;
    }
    Some(crate::ui_kit::StatusTip { tail: tail.to_string(), ..crate::timeline::status_tip(name, kind, error, warning) })
}

/// The worst mark among the joints `ids`, with the tooltip of the first joint that has it: what a
/// folded folder, joint group or Joints folder holding them carries (#27039).
pub(crate) fn worst_joint_status(app: &SolveApp, ids: &[u64]) -> (Option<crate::ui_kit::Status>, Option<crate::ui_kit::StatusTip>) {
    // Nearly always nothing is in error: no table is built for every joint at every frame.
    if app.session.joint_issues().is_empty() || ids.is_empty() {
        return (None, None);
    }
    let wanted: HashSet<u64> = ids.iter().copied().collect();
    let worst = app
        .session
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| wanted.contains(&j.id))
        .filter_map(|j| joint_status(app, j.id, j.suppressed).map(|status| (status, j)))
        .reduce(|a, b| if b.0 > a.0 { b } else { a });
    match worst {
        Some((status, j)) => {
            let display = browser_joint_name(&j.name, j.kind, j.constraint);
            let name = display.as_deref().unwrap_or(&j.name);
            (Some(status), joint_status_tip(app, j.id, name, &joint_look(j.kind, j.constraint).1, ""))
        }
        None => (None, None),
    }
}

/// The worse of two marks and the tooltip that goes with it; the first on a tie.
pub(crate) fn worse_status(
    a: (Option<crate::ui_kit::Status>, Option<crate::ui_kit::StatusTip>),
    b: (Option<crate::ui_kit::Status>, Option<crate::ui_kit::StatusTip>),
) -> (Option<crate::ui_kit::Status>, Option<crate::ui_kit::StatusTip>) {
    if b.0 > a.0 { b } else { a }
}

/// Paints a joint chip's or row's `status` mark in `rect`'s top right corner (a chip) or at its
/// right end (a named row), as a feature's is painted, and publishes it for scenarios as
/// `status:<error|warning>:<handle>`.
fn paint_joint_status(p: &egui::Painter, rect: egui::Rect, status: crate::ui_kit::Status, row: bool, handle: &str) {
    let t = Tokens::get();
    let side = if row { t.space_12 } else { t.space_10 };
    let at = if row { egui::pos2(rect.right() - t.space_3 - side, rect.center().y - side / 2.0) } else { rect.right_top() - vec2(side, 0.0) };
    let mark = egui::Rect::from_min_size(at, vec2(side, side));
    crate::icons::paint_icon(p, mark, status.icon(), 1.0);
    crate::scenario::publish_handle(&format!("status:{}:{handle}", status.icon()), mark.center());
}

/// The dialog a joint row's double-click and its menu's Edit open: Constrain on a constraint (to
/// change its rule), Edit Joint on any other joint.
pub fn open_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    let tagged = app.session.doc.assembly.joints.iter().any(|j| j.id == id && j.constraint.is_some());
    if tagged { crate::dialogs_constrain::edit_constraint(app, id) } else { edit_joint(app, id) }
}

/// The joint menu's Rename. The menu's owner starts it, because only the owner knows where the
/// joint's name is drawn (`run_joint_menu_item` leaves it alone).
pub(crate) const JOINT_MENU_RENAME: &str = "joint_menu.rename";

/// A joint's menu (timeline and browser): Edit, Rename, Drive, Suppress, Delete.
pub(crate) fn joint_menu_items(app: &SolveApp, (id, kind, suppressed): (u64, JointKind, bool)) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let tagged = app.session.doc.assembly.joints.iter().any(|j| j.id == id && j.constraint.is_some());
    let edit = if tagged { tr!("cmd.assembly_constraint_edit") } else { solidcraft_ui_text::tr_label("Edit Joint") };
    let mut items = vec![
        Item::action("joint_menu.edit", edit, "edit"),
        // F2 renames the picked joint too, and a right-click picks it (#15331).
        Item::action(JOINT_MENU_RENAME, solidcraft_ui_text::tr_label("Rename"), "rename").key("F2"),
    ];
    if kind != JointKind::Rigid {
        items.push(Item::action("joint_menu.drive", solidcraft_ui_text::tr_label("Drive Joint"), "joint"));
    }
    items.extend([
        Item::action("joint_menu.suppress", solidcraft_ui_text::tr_label(if suppressed { "Unsuppress" } else { "Suppress" }), "suppress"),
        Item::sep(),
        Item::action("joint_menu.delete", solidcraft_ui_text::tr_label("Delete"), "delete"),
    ]);
    items
}

pub(crate) fn run_joint_menu_item(
    app: &SolveApp,
    picked: &crate::ui_kit::Item,
    (id, suppressed): (u64, bool),
    open: &mut Option<Dialog>,
    run: &mut Option<(&'static str, Value)>,
) {
    match picked.id.as_str() {
        "joint_menu.edit" => *open = open_joint(app, id),
        "joint_menu.drive" => *open = drive_joint(app, id),
        "joint_menu.suppress" => *run = Some(("joint.edit", json!({"joint": id, "suppressed": !suppressed}))),
        "joint_menu.delete" => *run = Some(("selection.delete", json!({"joints": [id]}))),
        _ => {}
    }
}

/// Membership is indexed once so a collapsed folder with hundreds of joints stays cheap.
fn timeline_joint_items(app: &SolveApp, ids: Option<&[u64]>) -> Vec<(u64, String, JointKind, bool)> {
    let members: std::collections::BTreeSet<u64> = match ids {
        Some(ids) => ids.iter().copied().collect(),
        None => app.session.doc.timeline_groups.iter().flat_map(|group| group.joints.iter().copied()).collect(),
    };
    app.session
        .doc
        .assembly
        .joints
        .iter()
        .filter(|joint| members.contains(&joint.id) == ids.is_some())
        .map(|joint| (joint.id, joint.name.clone(), joint.kind, joint.suppressed))
        .collect()
}

/// More joints than this (an imported assembly makes one per placed part) start grouped in the
/// timeline as one button with their count, from the second joint on; clicking it shows each joint.
const JOINT_GROUP_MIN: usize = 1;
/// The browser-state key that remembers the timeline's joints were shown one by one.
const JOINTS_KEY: &str = "timeline_joints";
/// The History key that remembers a folder's joints were shown one by one, before its id.
pub(crate) const FOLDER_JOINTS_KEY: &str = "timeline_joints:";

/// Which joints a row of joint chips in the History bar shows: those no feature folder holds
/// (after the features), or a folder's (an import's rigid group, see `timeline_folders`).
#[derive(Clone, Copy)]
pub(crate) enum JointRun<'a> {
    Loose,
    Folder { id: solidcraft_engine::doc::ids::ObjectId, name: &'a str },
}

impl JointRun<'_> {
    /// The key that remembers the joints were shown one by one: in the browser's state for the
    /// joints after the history, in the design's History choices for a folder's.
    fn key(self) -> String {
        match self {
            Self::Loose => JOINTS_KEY.to_string(),
            Self::Folder { id, .. } => format!("{FOLDER_JOINTS_KEY}{id}"),
        }
    }

    /// The scenario handle of their grouped chip.
    fn handle(self) -> String {
        match self {
            Self::Loose => "timeline:joints".to_string(),
            Self::Folder { name, .. } => format!("timeline-folder-joints:{name}"),
        }
    }
}

/// Whether `count` joints group as one button: from the second joint, once the preference is on
/// (Preferences > Layout, "Group joints in the History"; off by default, which shows each joint).
fn grouped(app: &SolveApp, count: usize) -> bool {
    count > JOINT_GROUP_MIN && app.preferences.history_group_joints
}

fn joints_open(app: &SolveApp, count: usize, run: JointRun) -> bool {
    !grouped(app, count)
        || match run {
            // The History's own fold: a Browser search filters the Browser's rows, not these.
            JointRun::Loose => crate::browser::fold_open(app, &run.key(), false),
            // Folder ids are numbered in each design: its choice stays with the design, as the
            // folder's own fold does.
            JointRun::Folder { .. } => crate::history_folds::is_open(app, &run.key(), false),
        }
}

fn toggle_joints(app: &mut SolveApp, run: JointRun) {
    match run {
        JointRun::Loose => crate::browser::toggle_fold(app, &run.key(), false),
        JointRun::Folder { .. } => {
            let open = crate::history_folds::is_open(app, &run.key(), false);
            crate::history_folds::set_open(app, &run.key(), !open);
        }
    }
}

/// The button that stands for `count` grouped joints, its top left at `at` (see
/// `HistoryGroupChip`). Returns its width and whether it was clicked.
fn joint_group_button(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    at: egui::Pos2,
    count: usize,
    open: bool,
    accent: solidcraft_theme::TabAccent,
    run: JointRun,
    status: (Option<crate::ui_kit::Status>, Option<crate::ui_kit::StatusTip>),
) -> (f32, bool) {
    let chip = crate::ui_kit::HistoryGroupChip {
        icon: "joint",
        name: "",
        count,
        open,
        selected: false,
        hovered: false,
        dim: false,
        error: status.0 == Some(crate::ui_kit::Status::Error),
        warning: status.0 == Some(crate::ui_kit::Status::Warning),
        accent,
    };
    let br = egui::Rect::from_min_size(at, chip.size(p));
    let resp = ui.interact(br, ui.scope_id().with(("joint_group", run.key())), egui::Sense::click());
    let handle = run.handle();
    crate::scenario::publish_handle(&handle, br.center());
    crate::scenario::publish_target(&format!("{handle}_arrow"), crate::ui_kit::HistoryGroupChip::well(br));
    let pointer = resp.hover_pos();
    let on_arrow = crate::ui_kit::HistoryGroupChip::on_arrow(br, pointer);
    crate::scenario::publish_count(&format!("{handle}_arrow_hot"), f64::from(u8::from(on_arrow)));
    chip.paint(p, br, pointer);
    let tip = if open { "click to group them" } else { "click to show each one" };
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let resp = match status {
        // Folded, it says which joint inside is in error first (#27039).
        (Some(mark), Some(mut why)) if !open => {
            crate::scenario::publish_handle(&format!("status:{}:{handle}", mark.icon()), br.right_top());
            why.tail = format!("{count} joints: {tip}");
            resp.backing_on_hover_status(&why)
        }
        _ => resp.backing_on_hover_text(format!("{count} joints: {tip}")),
    };
    (br.width(), resp.clicked())
}

/// Joints after the features in the timeline, except those a feature folder holds (`held`):
/// double-click edits, the menu drives, suppresses or deletes. Returns the x after them.
pub fn timeline_joints(app: &mut SolveApp, ui: &mut egui::Ui, p: &egui::Painter, x: f32, r: egui::Rect, held: &HashSet<u64>) -> f32 {
    let loose: Vec<u64> = app.session.doc.assembly.joints.iter().map(|j| j.id).filter(|id| !held.contains(id)).collect();
    if loose.is_empty() {
        return x;
    }
    joint_chips(app, ui, p, x + 8.0, r, &loose, JointRun::Loose)
}

/// The joints `ids` as chips from `x` on, grouped into one chip (open to show each) when there
/// are many. Returns the x after them.
pub(crate) fn joint_chips(app: &mut SolveApp, ui: &mut egui::Ui, p: &egui::Painter, mut x: f32, r: egui::Rect, ids: &[u64], set: JointRun) -> f32 {
    let t = Tokens::get();
    let wanted: HashSet<u64> = ids.iter().copied().collect();
    // The design held, not its joints copied: this runs at every frame, for every joint.
    let doc = app.session.doc.clone();
    let joints: Vec<&solidcraft_engine::doc::joints::Joint> = doc.assembly.joints.iter().filter(|j| wanted.contains(&j.id)).collect();
    if joints.is_empty() {
        return x;
    }
    if grouped(app, joints.len()) {
        let open = joints_open(app, joints.len(), set);
        let accent = crate::workspace::tab_accent(&t, &app.ui.tab);
        let status = if open { (None, None) } else { worst_joint_status(app, ids) };
        let (width, clicked) = joint_group_button(ui, p, egui::pos2(x, r.top() + 6.0), joints.len(), open, accent, set, status);
        if clicked {
            toggle_joints(app, set);
        }
        x += width + 4.0;
        if !open {
            return x;
        }
    }
    let mut open: Option<Dialog> = None;
    let mut run: Option<(&'static str, Value)> = None;
    // Only the chips in the strip's view are made: a large assembly's hundreds of joints were
    // each hit-tested, painted and given a tooltip and a menu at every frame, the History bar's
    // scroll area showing a few dozen. A chip out of view keeps its place and its handle.
    let shown = ui.clip_rect();
    for j in joints {
        let br = egui::Rect::from_min_size(egui::pos2(x, r.top() + 6.0), vec2(28.0, 28.0));
        crate::scenario::publish_handle(&format!("timeline-joint:{}", j.name), br.center());
        if !br.intersects(shown) {
            x += 32.0;
            continue;
        }
        let (id, name, kind, suppressed) = (j.id, j.name.as_str(), j.kind, j.suppressed);
        let resp = ui.interact(br, ui.scope_id().with(("joint", id)), egui::Sense::click());
        let status = joint_status(app, id, suppressed);
        // In error, it is filled and edged as a failed feature's chip is.
        let error = status == Some(crate::ui_kit::Status::Error);
        let bg = if error {
            t.form_error_fill
        } else if app.tree.picked_joints.contains(&id) {
            t.accent_soft
        } else if resp.hovered() {
            t.hover
        } else {
            t.timeline_item
        };
        let edge = if error { Stroke::new(1.0, t.form_error) } else { t.control_border_stroke(t.border) };
        p.rect(br, t.radius_sm.saturating_sub(1), bg, edge, egui::StrokeKind::Inside);
        crate::icons::paint_icon(p, br.shrink(4.0), "joint", f32::from((if suppressed { t.border } else { t.icon }).a()) / 255.0);
        if suppressed {
            p.line_segment([br.left_bottom() + vec2(4.0, -4.0), br.right_top() + vec2(-4.0, 4.0)], Stroke::new(1.5, t.text_dim));
        }
        if let Some(status) = status {
            paint_joint_status(p, br, status, false, &format!("timeline-joint:{name}"));
        }
        let kind_tip = format!("{kind:?} joint");
        let resp = match joint_status_tip(app, id, name, &kind_tip, JOINT_HINT) {
            Some(tip) => resp.backing_on_hover_status(&tip),
            None => resp.backing_on_hover_text(format!("{name}  ({kind_tip})\n{JOINT_HINT}")),
        };
        if resp.double_clicked() {
            open = open_joint(app, id);
        } else if resp.clicked() {
            pick_joint(app, id, ui.input(|i| i.modifiers.command || i.modifiers.ctrl));
        }
        if resp.secondary_clicked() && !app.tree.picked_joints.contains(&id) {
            pick_joint(app, id, false);
        }
        if crate::ui_kit::Menu::context_active(&resp) {
            let items = joint_menu_items(app, (id, kind, suppressed));
            if let Some(picked) = crate::ui_kit::Menu::context_items(&resp, &items) {
                if picked.id == JOINT_MENU_RENAME {
                    // A chip has no name to edit in place: the Rename box F2 opens.
                    crate::context_menu::start_rename(app, crate::context_menu::RenameWhat::Joint(id), br.left_bottom());
                } else {
                    run_joint_menu_item(app, &picked, (id, suppressed), &mut open, &mut run);
                }
            }
        }
        x += 32.0;
    }
    if let Some((c, prm)) = run {
        if c == "selection.delete" {
            crate::delete::request(app, prm);
        } else {
            let _ = app.run(c, prm);
        }
    }
    if let Some(d) = open {
        app.tool = None;
        app.dialog = Some(d);
    }
    x
}

/// Named joint rows for the vertical feature-history layout.
pub fn timeline_joints_vertical(app: &mut SolveApp, ui: &mut egui::Ui) {
    timeline_joint_rows(app, ui, None);
}

pub(crate) fn timeline_joint_rows(app: &mut SolveApp, ui: &mut egui::Ui, ids: Option<&[u64]>) {
    let t = Tokens::get();
    let joints = timeline_joint_items(app, ids);
    if joints.is_empty() {
        return;
    }
    if ids.is_none() {
        ui.add_space(4.0);
        if grouped(app, joints.len()) {
            let shown = joints_open(app, joints.len(), JointRun::Loose);
            let header = format!("JOINTS ({})", joints.len());
            // Folded, the header carries the worst mark of the joints under it (#27039).
            let (status, status_tip) = if shown { (None, None) } else { worst_joint_status(app, &joints.iter().map(|j| j.0).collect::<Vec<_>>()) };
            let clicked = ui
                .horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(t.form_section_icon_size, t.form_section_icon_size), egui::Sense::hover());
                    let fold = crate::ui_kit::disclosure_button_at(ui, rect, shown, &header);
                    let response = ui.add(
                        egui::Label::new(egui::RichText::new(&header).size(solidcraft_theme::Tokens::get().font_micro).semibold().color(t.text_dim))
                            .sense(egui::Sense::click()),
                    );
                    crate::scenario::publish_handle("timeline:joints", response.rect.center());
                    if let Some(status) = status {
                        // Painted just past the label, not laid out.
                        let mark = egui::Rect::from_min_size(response.rect.right_top() + vec2(t.space_4, 0.0), vec2(t.space_12, t.space_12));
                        paint_joint_status(ui.painter(), mark, status, false, "timeline:joints");
                    }
                    let response = match &status_tip {
                        Some(tip) => response.backing_on_hover_status(tip),
                        None => response,
                    };
                    fold.clicked() || response.clicked()
                })
                .inner;
            if clicked {
                toggle_joints(app, JointRun::Loose);
            }
            if !shown {
                return;
            }
        } else {
            ui.label(egui::RichText::new("JOINTS").size(solidcraft_theme::Tokens::get().font_micro).semibold().color(t.text_dim));
        }
    }
    let mut open = None;
    let mut run = None;
    for (id, name, kind, suppressed) in joints {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click());
        crate::scenario::publish_handle(&format!("timeline-joint:{name}"), rect.center());
        // Keep the scroll extent and row IDs, but only lay out icons, text and menus for
        // joints in the clipped viewport (an imported assembly can have thousands).
        if !ui.is_rect_visible(rect) {
            continue;
        }
        if app.tree.picked_joints.contains(&id) {
            ui.painter().rect_filled(rect, t.radius_sm.saturating_sub(1), t.accent_soft);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, t.radius_sm.saturating_sub(1), t.hover);
        }
        let icon = egui::Rect::from_min_size(egui::pos2(rect.left() + 4.0, rect.top() + 4.0), vec2(22.0, 22.0));
        crate::icons::paint_icon(ui.painter(), icon, "joint", f32::from((if suppressed { t.border } else { t.icon }).a()) / 255.0);
        if suppressed {
            ui.painter().line_segment([icon.left_bottom(), icon.right_top()], Stroke::new(1.5, t.text_dim));
        }
        if let Some(status) = joint_status(app, id, suppressed) {
            paint_joint_status(ui.painter(), rect, status, true, &format!("timeline-joint:{name}"));
        }
        ui.painter().text(
            egui::pos2(icon.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &name,
            egui::FontId::proportional(solidcraft_theme::Tokens::get().font_body),
            if suppressed { t.text_dim } else { t.text },
        );
        let kind_tip = format!("{kind:?} joint");
        let response = match joint_status_tip(app, id, &name, &kind_tip, JOINT_HINT) {
            Some(tip) => response.backing_on_hover_status(&tip),
            None => response.backing_on_hover_text(format!("{name}  ({kind_tip})\n{JOINT_HINT}")),
        };
        // A slower second click on the name renames the joint in its row, as in the browser
        // (`row_rename`).
        let row = egui::Id::unique(("history_joint_row", id));
        let click = crate::row_rename::slow_click(ui, row, response.clicked(), response.clicked(), response.double_clicked(), true);
        if response.double_clicked() {
            open = open_joint(app, id);
        } else if click.rename {
            app.tree.picked_joints = vec![id];
            crate::row_rename::start(app, crate::context_menu::RenameWhat::Joint(id), row, rect.left_bottom());
        } else if click.clicked {
            pick_joint(app, id, ui.input(|i| i.modifiers.command || i.modifiers.ctrl));
        }
        let label = egui::Rect::from_min_max(egui::pos2(icon.right() + 7.0, rect.top() + 1.0), egui::pos2(rect.right() - 3.0, rect.bottom() - 1.0));
        crate::row_rename::editor(app, ui, row, label, &format!("history-joint-rename:{name}"));
        if response.secondary_clicked() && !app.tree.picked_joints.contains(&id) {
            pick_joint(app, id, false);
        }
        if crate::ui_kit::Menu::context_active(&response) {
            let items = joint_menu_items(app, (id, kind, suppressed));
            if let Some(picked) = crate::ui_kit::Menu::context_items(&response, &items) {
                if picked.id == JOINT_MENU_RENAME {
                    // The menu's Rename edits the name in the row, as a slow second click does.
                    crate::row_rename::start(app, crate::context_menu::RenameWhat::Joint(id), row, rect.left_bottom());
                } else {
                    run_joint_menu_item(app, &picked, (id, suppressed), &mut open, &mut run);
                }
            }
        }
    }
    if let Some((command, params)) = run {
        if command == "selection.delete" {
            crate::delete::request(app, params);
        } else {
            let _ = app.run(command, params);
        }
    }
    if let Some(dialog) = open {
        app.tool = None;
        app.dialog = Some(dialog);
    }
}

/// The eye belongs to the joint even in a placement's folder. Only the root
/// folder can hide every glyph without switching the individual eyes off.
pub(crate) fn joint_eye_note(folder_shown: bool) -> Option<String> {
    (!folder_shown).then(|| tr!("browser.hidden_by_folder", folder = tr!("ui.joints")))
}

/// A Browser edit and the ribbon's New Cable Route enter the same temporary tool. In
/// particular, starting a draft must never create a route or rewind a sketch being edited.
pub(crate) fn can_start_cable_route(app: &SolveApp) -> bool {
    crate::workspace::current_workspace(app) == "design"
        && app.session.active_sketch.is_none()
        && app.session.active_sheet_sketch.is_none()
        && !crate::forms_prototype::open(app)
        && app.tree.redefine.is_none()
        && app.pending_feature_edit.is_none()
        && app.applying.is_none()
        && app.saving.is_none()
        && !crate::save_job::host_pending(app, app.session.uid)
        && !app.file_load_holds()
        && app.file_picker.is_none()
}

pub(crate) fn open_cable_route(app: &mut SolveApp, route: Option<u64>) {
    if !can_start_cable_route(app) {
        app.set_status(tr!(app, "ui.edit_in_place_busy").to_owned(), true);
        return;
    }
    if app.cable_route.as_ref().is_some_and(|d| d.route == route) {
        return;
    }
    if crate::documents::cable_applying(app, app.docs.active) {
        return crate::documents::finish_cable_first(app);
    }
    // Reject a missing or unsupported Browser target before giving up any draft.
    if let Some(id) = route {
        let Some(saved) = app.session.doc.cable_routes.iter().find(|r| r.id == id) else {
            app.set_status(tr!(app, "cable.changed").to_owned(), true);
            return;
        };
        if saved.section.is_some() {
            app.set_status(tr!(app, "cable.round_only").to_owned(), true);
            return;
        }
        if matches!(app.session.doc.route_start_anchor(saved), solidcraft_engine::doc::routes::BranchStart::Broken) {
            app.set_status(tr!(app, "ui.cable.branch_start").to_owned(), true);
            return;
        }
    }
    if !crate::cable_route::placed(&app.session) {
        app.set_status(tr!(app, "cable.placed").to_owned(), true);
        return;
    }
    if app.dialog.is_some() || app.editing_state.is_some() || app.cable_route.is_some() {
        crate::dialogs::cancel(app);
    }
    crate::joint_handles::close(app);
    app.tool = None;
    app.view_windows.start_tool_panel(app.docs.current_tab());
    crate::cable_route::open(app, route);
}

/// The same dockable, collapsible host and completion controls as a feature dialog. The
/// route's solver lives outside the host so that folding the card doesn't pause a preview.
pub(crate) fn cable_card(app: &mut SolveApp, ctx: &egui::Context, corner: Option<crate::ui_kit::Action>, escape: bool) {
    use crate::tool_form::host::{ToolActions, ToolHeader, ToolHost};
    use crate::ui_kit::{Action, ComputeStatus, Panel};

    const KEY: &str = "sc_cable_route";
    let Some(draft) = app.cable_route.as_ref() else { return };
    let title = if draft.route.is_some() { tr!("cmd.route_edit") } else { tr!("cmd.route_create") };
    let valid = draft.can_apply();
    let applying = draft.applying;
    let busy = draft.busy || applying;
    let mut collapsed = draft.collapsed;
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        return;
    }
    let side = crate::frame::Side::Right;
    let top = crate::shell::panel_top(app, viewport, viewport.bottom(), side);
    let docked = egui::pos2(side.anchor_x(viewport), top);
    let moved = crate::frame::dock_offset(ctx, KEY);
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let frame = Panel::feature_frame(ctx, app.ui.layout, side);
    let t = Tokens::get();
    let panel = Panel::new(title, egui::Id::unique(KEY), anchor, drag_bounds, side, frame)
        .width((t.form_card_width + 2.0 * t.space_24).min(drag_bounds.width()));
    let header = ToolHeader { icon: solidcraft_engine::find_command("route.create").map_or("", |s| s.icon), title };
    let actions = ToolActions { accept: Some(tr!("ui.apply")), applying, ..ToolActions::confirm(valid) };
    let host = ToolHost::new(panel, header, actions, KEY, moved, docked);
    let mut painted = false;
    let mut cancel = corner == Some(Action::Cancel);
    let mut apply = corner == Some(Action::Ok);
    let response = host.panel.window(ctx).show(ctx, |ui| {
        painted = ui.is_visible() && !ui.is_sizing_pass();
        let (closed, action) = host.show(ui, Some(&mut collapsed), |ui| {
            crate::cable_panel::show(app, ui);
            ComputeStatus { text: None, busy, applying }
        });
        // The shared Escape handler gives a drag or a popup first refusal. Don't turn
        // the same key into another Cancel from the footer.
        cancel |= closed || (action == Action::Cancel && !ctx.input(|i| i.key_pressed(egui::Key::Escape)));
        apply |= action == Action::Ok;
    });
    app.viewport.dialog_rect = response.filter(|_| painted).map(|r| r.response.rect);
    if let Some(rect) = app.viewport.dialog_rect {
        crate::scenario::publish_rect("dialog:outer", rect);
        crate::scenario::publish_rect("dialog:card", rect);
    }
    app.viewport.corner_ok = valid;
    if let Some(draft) = app.cable_route.as_mut() {
        draft.collapsed = collapsed;
    }
    if app.issue_report.draft.is_some() {
        return;
    }
    if escape {
        app.esc_handled = true;
        crate::cable_route::escape(app);
    } else if cancel {
        crate::cable_route::cancel(app);
    } else if apply
        && valid
        && let Some(draft) = app.cable_route.as_mut()
    {
        draft.apply();
        ctx.request_repaint();
    }
    // A reply may have arrived just as Cancel was pressed. Let the click (including
    // its release) win, and run the same stale-input checks as any other preview.
    if app.cable_route.as_ref().is_some_and(|d| d.applying) && !ctx.input(|i| i.pointer.primary_down()) {
        crate::cable_route::tick(app, ctx);
        ctx.request_repaint();
    }
}

fn route_menu_items(app: &SolveApp, id: u64) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let mut edit = Item::action("route.edit", tr!("cmd.route_edit"), "edit");
    let mut delete = Item::action("route.delete", tr!("cmd.route_delete"), "delete");
    delete.danger = true;
    let available = can_start_cable_route(app);
    if !available {
        edit.enabled = false;
        edit.tip = Some(tr!("ui.edit_in_place_busy").to_owned());
    } else if app.session.doc.cable_routes.iter().any(|r| r.id == id && r.section.is_some()) {
        edit.enabled = false;
        edit.tip = Some(tr!("cable.round_only").to_owned());
    }
    // A suppressed or rolled-back Cable feature still needs its route when rebuilt.
    if app.session.doc.features.iter().any(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::CableBody { route, .. } if route == id)) {
        delete.enabled = false;
        delete.tip = Some(tr!("ui.cable_route_in_use").to_owned());
    } else if !app.session.doc.route_branch_children(id).is_empty() {
        delete.enabled = false;
        delete.tip = Some(tr!("ui.cable.branches").to_owned());
    } else if !available || app.dialog.is_some() || app.editing_state.is_some() {
        delete.enabled = false;
        delete.tip = Some(tr!("ui.edit_in_place_busy").to_owned());
    }
    vec![edit, delete]
}

/// The Cable routes folder under the Joints folder: a row per saved cable route, each with an eye
/// that hides its centreline in the view (`browser.visibility` `routes`, an undo step saved with
/// the design). The folder's own eye hides every centreline without changing each route's eye.
/// A route's Cable body is a body: its eye is in the Bodies folder.
pub fn browser_routes(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, depth: usize) {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    let routes: Vec<(u64, String)> = app.session.doc.cable_routes.iter().map(|r| (r.id, r.name.clone())).collect();
    if routes.is_empty() {
        return;
    }
    let key = "c0/routes";
    let label = tr!("ui.cable_routes");
    let start_open = crate::browser::rows_start_open(app);
    let open = is_open(app, key, start_open);
    let folder_shown = !app.session.folder_hidden(key);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(folder_shown), icon: "trace", label, dim: !folder_shown, ..Default::default() },
    );
    if r.eye {
        crate::browser::toggle_folder(app, key);
    } else if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if !open {
        return;
    }
    let hidden = (!folder_shown).then(|| tr!("browser.hidden_by_folder", folder = label));
    for (id, name) in routes {
        let visible = !app.session.visibility.hidden_routes.contains(&id);
        let route_key = format!("route:{id}");
        let r = node_row(
            rows,
            Spec { key: &route_key, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: Some(visible),
                icon: "trace",
                label: &name,
                name: true,
                dim: !visible || !folder_shown,
                eye_note: hidden.as_deref().filter(|_| visible),
                ..Default::default()
            },
        );
        if r.eye {
            let _ = app.run("browser.visibility", json!({ "routes": [id], "visible": !visible }));
        } else if r.double {
            open_cable_route(app, Some(id));
        }
        if let Some(resp) = &r.resp
            && crate::ui_kit::Menu::context_active(resp)
            && let Some(item) = crate::ui_kit::Menu::context_items(resp, &route_menu_items(app, id))
            && item.enabled
        {
            match item.id.as_str() {
                "route.edit" => open_cable_route(app, Some(id)),
                "route.delete" => {
                    if app.cable_route.is_some() {
                        crate::cable_route::cancel(app);
                    }
                    let _ = app.run("route.delete", json!({ "route": id }));
                }
                _ => {}
            }
        }
    }
}

/// When another subassembly starts to be edited in place, open the rows down to it if it has joints
/// of its own: its Joints row starts open while it is edited ([`assembly_joints`]), so they are in
/// view without a search for them. Only once, so a row closed by hand stays closed.
fn show_edited_joints(app: &mut SolveApp) {
    let edited = edited_assembly(&app.session);
    if app.tree.edited_assembly.as_ref() == edited.as_ref().map(|(path, _)| path) {
        return;
    }
    if let Some((path, component)) = &edited
        && !owned_joints(&app.session.doc, path, *component).is_empty()
    {
        crate::browser::open_placements(app, path);
    }
    app.tree.edited_assembly = edited.map(|(path, _)| path);
}

/// The Joints folder at the top of the Browser: a row per joint of the design itself (double-click edits, the menu
/// edits, drives, suppresses or deletes). Returns the joint whose row is under the pointer.
pub fn browser_joints(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, depth: usize) -> Option<u64> {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    let mut joints: Vec<(u64, String, JointKind, bool, Option<Constraint>)> =
        app.session.doc.assembly.joints.iter().map(|j| (j.id, j.name.clone(), j.kind, j.suppressed, j.constraint)).collect();
    let mut origins: Vec<String> = app.session.doc.assembly.origins.iter().map(|o| o.name.clone()).collect();
    app.tree.picked_joints.retain(|p| joints.iter().any(|j| j.0 == *p));
    // A search keeps the joints that match (the folder's eye stays the folder's own), from every
    // level: the subassemblies' Joints rows aren't drawn while searching.
    let searching = app.tree.search.on();
    if let Some(hits) = app.tree.search.hits() {
        joints.retain(|j| hits.joint(j.0));
        origins.retain(|name| hits.joint_origin(name));
    }
    if joints.is_empty() && origins.is_empty() {
        return None;
    }
    // Otherwise it lists the design's own joints, whichever component is active (#42091). Each
    // subassembly lists its own in its own row, which is brought into view when it is edited. The
    // row stays while any joint has a glyph, for its eye, which hides them all.
    if !searching {
        let doc = app.session.doc.clone();
        joints.retain(|j| design_owns_joint(&doc, j.0));
        show_edited_joints(app);
    }
    // Drawn like every other browser node (its fold, eye and rows publish `fold:Joints`,
    // `eye:Joints`, `row:<name>`). The folder's eye is its own: hiding it hides every joint's
    // glyph without changing each joint's eye.
    let key = "c0/joints";
    let start_open = crate::browser::rows_start_open(app);
    let open = is_open(app, key, start_open);
    let folder_shown = !app.session.folder_hidden(key);
    // Folded, it carries the worst mark of the joints in it (#27039).
    let (status, status_tip) = if open { (None, None) } else { worst_joint_status(app, &joints.iter().map(|j| j.0).collect::<Vec<_>>()) };
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: Some(folder_shown),
            // The design's own joints show the joint icon alone; a placement's folders of the
            // joints that attach it keep the folder (`component_joints`).
            icon: "joint",
            label: "Joints",
            dim: !folder_shown || searching,
            status,
            status_tip: status_tip.as_ref(),
            ..Default::default()
        },
    );
    if r.eye {
        crate::browser::toggle_folder(app, key);
    } else if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if !open {
        return None;
    }
    let mut dialog: Option<Dialog> = None;
    let mut hovered = None;
    // A match on an origin alone does not bring unrelated motion links into the search.
    let links = if searching && joints.is_empty() { Vec::new() } else { link_rows(&app.session) };
    for (id, name, kind, suppressed, constraint) in joints {
        let visible = app.session.joint_visible(id);
        let selected = app.tree.picked_joints.contains(&id);
        let joint_key = format!("joint:{id}");
        app.tree.name_row(&joint_key);
        let display = browser_joint_name(&name, kind, constraint);
        let hits = app.tree.search.hits();
        let mut label = display.as_deref().unwrap_or(&name);
        let mut emphasis = hits.and_then(|h| h.span(label));
        // Search matches the stored name. Keep the translation when it can show the match too.
        if display.is_some()
            && emphasis.is_none()
            && let Some(span) = hits.and_then(|h| h.span(&name))
        {
            label = &name;
            emphasis = Some(span);
        }
        let (icon, tip) = joint_look(kind, constraint);
        let status_tip = joint_status_tip(app, id, label, &tip, "");
        // The two placements it joins, as the placements' own folders name them.
        let joined = joined_names(&app.session.doc, id);
        // A search lists a subassembly's joints here too: that subassembly's own Joints folder
        // can hide them as well.
        let folder_shown = joint_folders_shown(&app.session, id);
        let hidden = joint_eye_note(folder_shown);
        let r = node_row(
            rows,
            Spec { key: &joint_key, item: true, class: crate::browser::class::JOINT, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: Some(visible),
                icon,
                label,
                handle: Some(&name),
                secondary: &joined,
                name: true,
                rename: true,
                selected,
                dim: suppressed || !visible || !folder_shown,
                eye_note: hidden.as_deref().filter(|_| visible),
                count: if suppressed { solidcraft_ui_text::tr_label("Suppressed") } else { "" },
                emphasis,
                status: joint_status(app, id, suppressed),
                status_tip: status_tip.as_ref(),
                ..Default::default()
            },
        );
        // A marked row's tooltip is its status (name, kind and why), drawn by the row.
        if let Some(resp) = r.resp.as_ref().filter(|_| status_tip.is_none()) {
            resp.clone().backing_on_hover_text(tip);
        }
        if r.hovered {
            hovered = Some(id);
        }
        if r.eye {
            let _ = app.run("browser.visibility", json!({ "joints": [id], "visible": !visible }));
        // The slower second click on the only selected joint renames it and keeps it selected.
        } else if r.clicked && !(r.slow_rename && app.tree.picked_joints == [id]) {
            pick_joint_row(app, id, r.how.as_ref(), r.keyed);
        }
        if r.slow_rename {
            crate::browser::start_inline_rename(app, crate::context_menu::RenameWhat::Joint(id), r.name_at());
        } else if r.double {
            dialog = open_joint(app, id);
        }
        crate::browser::inline_rename(app, rows.ui(), r.name_at(), &name);
        // The same menus as the rest of the browser.
        if let Some(at) = r.secondary {
            if !app.tree.picked_joints.contains(&id) {
                pick_joint(app, id, false);
            }
            crate::context_menu::open_for(app, at, crate::context_menu::Target::Joint { id });
        }
    }
    crate::browser::joint_origin_rows(app, rows, depth + 1, origins);
    // Then a row per motion link (Motion Link, Gear, Rack and Pinion, Screw and Cam): the links
    // were only ever in `joint.list`, so they could not be seen, changed or deleted here (#6825).
    let n = app.session.doc.assembly.links.len();
    app.tree.picked_links.retain(|i| *i < n);
    for (index, label, icon, tip) in links {
        let selected = app.tree.picked_links.contains(&index);
        let link_key = format!("link:{index}");
        let r = node_row(
            rows,
            Spec { key: &link_key, item: true, class: crate::browser::class::LINK, ..Default::default() },
            Row { depth: depth + 1, icon, label: &label, name: true, selected, dim: !folder_shown, ..Default::default() },
        );
        if let (Some(resp), Some(tip)) = (&r.resp, &tip) {
            resp.clone().backing_on_hover_text(tip.as_str());
        }
        if r.clicked {
            // A key picks the link alone, Cmd/Ctrl held or not.
            pick_link(app, index, !r.keyed && rows.ui().input(|i| i.modifiers.command || i.modifiers.ctrl));
        }
        if r.double {
            dialog = edit_link(app, index);
        }
        if let Some(at) = r.secondary {
            if !app.tree.picked_links.contains(&index) {
                pick_link(app, index, false);
            }
            crate::context_menu::open_for(app, at, crate::context_menu::Target::Link { index });
        }
    }
    if let Some(d) = dialog {
        app.tool = None;
        app.dialog = Some(d);
    }
    hovered
}

/// A motion link's kind: the word its Browser row starts with and the icon it shows.
fn coupling_kind(c: Option<&solidcraft_engine::doc::joints::Coupling>) -> (&'static str, &'static str) {
    use solidcraft_engine::doc::joints::Coupling as C;
    match c {
        Some(C::Gear { .. }) => ("Gear", "gear"),
        Some(C::RackPinion { .. }) => ("Rack and Pinion", "rack_pinion"),
        Some(C::Screw { .. }) => ("Screw", "screw"),
        Some(C::Cam(_)) => ("Cam", "cam"),
        None => ("Motion Link", "motion_link"),
    }
}

/// The Browser's motion-link rows: the link's index, its label, its icon and what hovering its
/// row says.
fn link_rows(s: &Session) -> Vec<(usize, String, &'static str, Option<String>)> {
    let name = |id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.name.clone()).unwrap_or_default();
    s.doc
        .assembly
        .links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (word, icon) = coupling_kind(l.coupling.as_ref());
            let label = format!("{}: {} → {}", solidcraft_ui_text::tr_label(word), name(l.a), name(l.b));
            (i, label, icon, link_tip(s, l))
        })
        .collect()
}

/// A link row's tooltip: a cam's travel over a turn of the cam, which its row else has no room
/// for (`joint.list` says the same). The other links say all they have to in their label.
fn link_tip(s: &Session, l: &solidcraft_engine::doc::joints::MotionLink) -> Option<String> {
    let joint = |id: u64| s.doc.assembly.joints.iter().find(|j| j.id == id);
    if !matches!(l.coupling, Some(solidcraft_engine::doc::joints::Coupling::Cam(_))) {
        return None;
    }
    let angle = joint(l.b).is_some_and(|j| j.kind.is_angle(l.ib));
    let unit = if angle { "deg" } else { "mm" };
    let show = |v: f64| if angle { v.to_degrees() } else { v };
    let (mut min, mut max) = (f64::NAN, f64::NAN);
    for v in &l.lift {
        if v.is_finite() {
            if !min.is_finite() || *v < min {
                min = *v;
            }
            if !max.is_finite() || *v > max {
                max = *v;
            }
        }
    }
    if !min.is_finite() || !max.is_finite() {
        return Some(tr!("browser.link.no_profile").to_string());
    }
    let (min, max) = (show(min), show(max));
    Some(format!(
        "{} {}…{} {unit} ({} {})",
        tr!("browser.link.lift"),
        crate::dialogs_coupling::trim(min),
        crate::dialogs_coupling::trim(max),
        tr!("browser.link.rise"),
        crate::dialogs_coupling::trim(max - min)
    ))
}

/// A click on a motion link's row: it becomes the pick (or, with Ctrl, toggles in or out of it),
/// and the two joints it ties draw highlighted with it (#6825).
pub fn pick_link(app: &mut SolveApp, index: usize, add: bool) {
    app.tree.picked_timeline_groups.clear();
    app.tree.timeline_anchor = None;
    if !add {
        app.tree.picked_joints.clear();
        app.tree.picked_canvases.clear();
        app.tree.picked_components.clear();
        app.tree.picked_links.clear();
        let _ = app.run("select.clear", json!({}));
    }
    if app.tree.picked_links.contains(&index) {
        app.tree.picked_links.retain(|l| *l != index);
        app.tree.picked_joints.clear();
    } else {
        app.tree.picked_links.push(index);
        app.tree.picked_links.sort_unstable();
        if let Some(l) = app.session.doc.assembly.links.get(index) {
            let (a, b) = (l.a, l.b);
            for id in [a, b] {
                if !app.tree.picked_joints.contains(&id) {
                    app.tree.picked_joints.push(id);
                }
            }
        }
    }
}

/// A click on a joint's browser row: it becomes the pick (or, with Ctrl, toggles in or out of
/// it). Picked joints draw highlighted in the viewport, even hidden ones.
pub fn pick_joint(app: &mut SolveApp, id: u64, add: bool) {
    app.tree.picked_timeline_groups.clear();
    app.tree.timeline_anchor = None;
    if !add {
        let was = app.tree.picked_joints == [id];
        app.tree.picked_joints.clear();
        app.tree.picked_canvases.clear();
        app.tree.picked_components.clear();
        let _ = app.run("select.clear", json!({}));
        if !was {
            app.tree.picked_joints.push(id);
        }
    } else if app.tree.picked_joints.contains(&id) {
        app.tree.picked_joints.retain(|j| *j != id);
    } else {
        app.tree.picked_joints.push(id);
    }
}

/// A click or arrow key on joint `id`'s Browser row, as the Browser tells it (`how`): it alone,
/// Ctrl adds or takes it out, Shift the joints from the anchor's row to it, as for every item row
/// (#38098). A joint listed twice, in the design's folder and a placement's, is picked once.
fn pick_joint_row(app: &mut SolveApp, id: u64, how: Option<&crate::ui_kit::browser::How>, keyed: bool) {
    use crate::ui_kit::browser::How;
    match how {
        Some(How::Range(rows) | How::RangeAdd(rows)) => {
            let mut ids = crate::browser::joints_of_rows(app, rows);
            ids.retain(|id| app.session.doc.assembly.joints.iter().any(|j| j.id == *id));
            if matches!(how, Some(How::Range(_))) {
                // Whatever else was picked lets go, as for a plain click.
                pick_joint_by_key(app, id);
                app.tree.picked_joints.clear();
            }
            app.tree.picked_timeline_groups.clear();
            app.tree.timeline_anchor = None;
            for joint in ids {
                if !app.tree.picked_joints.contains(&joint) {
                    app.tree.picked_joints.push(joint);
                }
            }
        }
        Some(How::Toggle) => pick_joint(app, id, true),
        Some(How::Only) | None if keyed => pick_joint_by_key(app, id),
        Some(How::Only) | None => pick_joint(app, id, false),
    }
}

/// An arrow key without Shift moving onto a joint's Browser row: the joint becomes the pick, alone (a motion link
/// picked before is let go too). Unlike a plain click, it never unpicks the joint already picked
/// alone.
pub fn pick_joint_by_key(app: &mut SolveApp, id: u64) {
    app.tree.picked_joints.clear();
    app.tree.picked_links.clear();
    pick_joint(app, id, false);
}

/// A placement's Joints folders (#9130), above its Origin: the joints that attach this placement
/// (it is one of the two they join), each beside the placement it joins this one to, in a folder
/// per assembly they belong to, named after it: "Joints in <the open design>" for the design's
/// own, "Joints in <subassembly>" for a subassembly's. The rows are the same joints as the root
/// Joints row's and act the same: a click picks the joint, a double-click edits it, the eye
/// shows or hides its glyph and the menu is the joint's menu. A folder starts closed and has no
/// eye of its own (the root row's eye hides every joint glyph); none is drawn for a placement no
/// joint attaches. `key` is the placement's row key. Returns the joint whose row is under the
/// pointer.
pub fn component_joints(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, path: &[u64], key: &str, depth: usize) -> Option<u64> {
    // A search lists the joints it finds in the root folder.
    if app.tree.search.on() {
        return None;
    }
    let joints = placement_joints(&app.session.doc, path);
    let mut owners: Vec<u64> = Vec::new();
    for j in joints.iter() {
        if !owners.contains(&j.owner) {
            owners.push(j.owner);
        }
    }
    let mut hovered = None;
    for owner in owners {
        let list: Vec<PlacementJoint> = joints.iter().filter(|j| j.owner == owner).cloned().collect();
        // A subassembly's name comes from the index, made once per design version.
        let assembly = if owner == 0 { crate::documents::tab_name(app, &app.session) } else { owner_name(&app.session.doc, owner) };
        let label = tr!("browser.joints_in", assembly = &assembly).to_string();
        // The design's folder keeps the key it always had, so whether it is open carries over.
        let group_key = if owner == 0 { format!("{key}/joints") } else { format!("{key}/joints-in:{owner}") };
        if let Some(joint) = joint_group(app, rows, &list, &group_key, None, "joint_folder", &label, depth, false) {
            hovered = Some(joint);
        }
    }
    hovered
}

/// A subassembly's own Joints row, below the folders of the joints that attach it and above its
/// Origin: the joints between the parts inside it, which no part outside it takes part in. A
/// flexible occurrence of a linked subassembly lists the linked design's joints it has for
/// itself; a subassembly made in this design lists its joints at each of its placements. It
/// shows the joint icon alone and has an eye, as the design's own Joints row does, and starts
/// closed, or open while the subassembly is the one edited in place. The eye hides the
/// subassembly's own joints and leaves each joint's eye as it was (#38107).
/// `component` is what the placement places. Returns the joint whose row is under the pointer.
pub fn assembly_joints(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    path: &[u64],
    component: u64,
    key: &str,
    depth: usize,
) -> Option<u64> {
    if app.tree.search.on() {
        return None;
    }
    let joints = owned_joints(&app.session.doc, path, component);
    // A flexible copy of a linked subassembly has joints of its own, beside any made here between
    // the parts of another copy, which are listed at every copy: its eye is its own folder's.
    let own = Session::joints_folder(path);
    let folders: Vec<String> = joints.iter().filter_map(|j| owner_folder(&app.session.doc, j.id)).collect();
    let eye = if folders.contains(&own) { Some(own) } else { folders.into_iter().next() };
    let edited = app.tree.edited_assembly.as_deref() == Some(path);
    joint_group(app, rows, &joints, &format!("{key}/own-joints"), eye.as_deref(), "joint", "Joints", depth, edited)
}

/// A group row of `joints` under `key` with `icon` and `label`, open at first only when
/// `start_open`, and a row per joint when it is open. `eye` is the key of the folder its eye hides
/// (none: no eye). Nothing is drawn for no joints. Returns the joint whose row is under the pointer.
#[allow(clippy::too_many_arguments)]
fn joint_group(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    joints: &[PlacementJoint],
    key: &str,
    eye: Option<&str>,
    icon: &str,
    label: &str,
    depth: usize,
    start_open: bool,
) -> Option<u64> {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    if joints.is_empty() {
        return None;
    }
    let open = is_open(app, key, start_open);
    // The design's Joints folder hides every joint, whatever this row's own eye says.
    let design_shown = !app.session.folder_hidden("c0/joints");
    let eye_shown = eye.map(|key| !app.session.folder_hidden(key));
    // One assembly owns every joint of the group: its own folder can hide them as well.
    let shown = joints.iter().all(|j| joint_folders_shown(&app.session, j.id));
    let hidden = joint_eye_note(if eye.is_some() { design_shown } else { shown });
    // A closed group shows the worst state of the joints in it (#27039).
    let (status, status_tip) = if open { (None, None) } else { worst_joint_status(app, &joints.iter().map(|j| j.id).collect::<Vec<_>>()) };
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: eye_shown,
            icon,
            label,
            dim: !shown,
            tip: hidden.as_deref().filter(|_| eye.is_none()),
            eye_note: hidden.as_deref().filter(|_| eye_shown == Some(true)),
            status,
            status_tip: status_tip.as_ref(),
            ..Default::default()
        },
    );
    if r.eye {
        if let Some(eye) = eye {
            crate::browser::toggle_folder(app, eye);
        }
    } else if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if !open {
        return None;
    }
    let mut dialog: Option<Dialog> = None;
    let mut hovered = None;
    for j in joints.iter().cloned() {
        let id = j.id;
        let visible = app.session.joint_visible(id);
        let selected = app.tree.picked_joints.contains(&id);
        let joint_key = format!("{key}/joint:{id}");
        app.tree.name_row(&joint_key);
        let (icon, tip) = joint_look(j.kind, j.constraint);
        let display = browser_joint_name(&j.name, j.kind, j.constraint);
        let label = display.as_deref().unwrap_or(&j.name);
        let status_tip = joint_status_tip(app, id, label, &tip, "");
        let folder_shown = joint_folders_shown(&app.session, id);
        let hidden = joint_eye_note(folder_shown);
        let r = node_row(
            rows,
            Spec { key: &joint_key, item: true, class: crate::browser::class::JOINT, ..Default::default() },
            Row {
                depth: depth + 1,
                eye: Some(visible),
                icon,
                label,
                handle: Some(&j.name),
                secondary: &j.other,
                name: true,
                rename: true,
                selected,
                dim: j.suppressed || !visible || !folder_shown,
                eye_note: hidden.as_deref().filter(|_| visible),
                count: if j.suppressed { solidcraft_ui_text::tr_label("Suppressed") } else { "" },
                status: joint_status(app, id, j.suppressed),
                status_tip: status_tip.as_ref(),
                ..Default::default()
            },
        );
        if r.hovered {
            hovered = Some(id);
        }
        if let Some(resp) = r.resp.as_ref().filter(|_| status_tip.is_none()) {
            resp.clone().backing_on_hover_text(tip);
        }
        if r.eye {
            let _ = app.run("browser.visibility", json!({ "joints": [id], "visible": !visible }));
        // The slower second click on the only selected joint renames it and keeps it selected.
        } else if r.clicked && !(r.slow_rename && app.tree.picked_joints == [id]) {
            pick_joint_row(app, id, r.how.as_ref(), r.keyed);
        }
        if r.slow_rename {
            crate::browser::start_inline_rename(app, crate::context_menu::RenameWhat::Joint(id), r.name_at());
        } else if r.double {
            dialog = open_joint(app, id);
        }
        crate::browser::inline_rename(app, rows.ui(), r.name_at(), &j.name);
        if let Some(at) = r.secondary {
            if !app.tree.picked_joints.contains(&id) {
                pick_joint(app, id, false);
            }
            crate::context_menu::open_for(app, at, crate::context_menu::Target::Joint { id });
        }
    }
    if let Some(d) = dialog {
        app.tool = None;
        app.dialog = Some(d);
    }
    hovered
}

/// A joint as a placement's Joints folder lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlacementJoint {
    pub id: u64,
    pub name: String,
    pub kind: JointKind,
    /// The rule it was made as, for a constraint.
    pub constraint: Option<Constraint>,
    pub suppressed: bool,
    /// The name of the placement the joint joins this one to (empty when there is none).
    pub other: String,
    /// The placement of the subassembly the joint belongs to, 0 for the design's own.
    pub owner: u64,
}

/// The joints that attach the placement at `path` (its last occurrence is one of the two a
/// joint joins) and that it doesn't own itself, in the design's joint order.
/// Made once per design version for every placement (see [`with_joint_index`]): the Browser asks
/// for each expanded placement's joints at every frame, and each ask went through every joint of
/// the design, naming the other placement by a search of every occurrence.
pub(crate) fn placement_joints(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, path: &[u64]) -> std::sync::Arc<[PlacementJoint]> {
    let Some(&occ) = path.last() else { return std::sync::Arc::from([]) };
    with_joint_index(doc, |index| index.attach.get(&occ).cloned()).unwrap_or_else(|| std::sync::Arc::from([]))
}

/// The joints a subassembly placed at `path` (placing `component`) owns: those whose two sides
/// are both inside it and not both inside one placement within it, in the design's joint order.
pub(crate) fn owned_joints(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, path: &[u64], component: u64) -> Vec<PlacementJoint> {
    let Some(&occ) = path.last() else { return Vec::new() };
    with_joint_index(doc, |index| {
        let mut list: Vec<(usize, PlacementJoint)> = Vec::new();
        list.extend(index.owned_by_occurrence.get(&occ).into_iter().flatten().cloned());
        list.extend(index.owned_by_component.get(&component).into_iter().flatten().cloned());
        list.sort_by_key(|(order, _)| *order);
        list.dedup_by_key(|(_, j)| j.id);
        Some(list.into_iter().map(|(_, j)| j).collect())
    })
    .unwrap_or_default()
}

/// The subassembly being edited in place, as its placement path and component: the active
/// component when it places parts of its own, else the nearest assembly above it (a part edited
/// in place inside a subassembly is in that subassembly). `None` when that is the design itself.
pub(crate) fn edited_assembly(s: &Session) -> Option<(Vec<u64>, u64)> {
    let doc = &s.doc;
    if s.active_component == 0 {
        return None;
    }
    let path = s.active_occurrence_path.clone().unwrap_or_else(|| doc.first_path(s.active_component));
    (1..=path.len()).rev().find_map(|depth| {
        let component = doc.occurrences.iter().find(|o| o.id == path[depth - 1])?.component;
        doc.occurrences.iter().any(|o| o.parent == component).then(|| (path[..depth].to_vec(), component))
    })
}

/// Whether joint `id` belongs to the design itself rather than to a subassembly inside it
/// (one of its sides is a placement of the design's own, or a part reached through one).
pub(crate) fn design_owns_joint(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, id: u64) -> bool {
    with_joint_index(doc, |index| Some(index.design.contains(&id))).unwrap_or(true)
}

/// `f` with the joint index of `doc`, made once per design version.
fn with_joint_index<T>(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, f: impl FnOnce(&JointIndex) -> Option<T>) -> Option<T> {
    PLACEMENT_JOINTS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if !cache.as_ref().is_some_and(|(held, _)| std::ptr::eq(held.as_ptr(), std::sync::Arc::as_ptr(doc))) {
            *cache = Some((std::sync::Arc::downgrade(doc), placement_joint_index(doc)));
        }
        cache.as_ref().and_then(|(_, index)| f(index))
    })
}

thread_local! {
    /// [`placement_joint_index`] of the document it holds, weakly: a closed design's is freed.
    static PLACEMENT_JOINTS: std::cell::RefCell<Option<(std::sync::Weak<solidcraft_engine::doc::Document>, JointIndex)>> =
        const { std::cell::RefCell::new(None) };
}

/// Where the Browser lists each joint.
#[derive(Default)]
struct JointIndex {
    /// Per occurrence: the joints that attach it and that it doesn't own itself.
    attach: std::collections::HashMap<u64, std::sync::Arc<[PlacementJoint]>>,
    /// Per flexible occurrence of a linked subassembly: the linked design's joints it has for
    /// itself, with their place in the design's joint order.
    owned_by_occurrence: std::collections::HashMap<u64, Vec<(usize, PlacementJoint)>>,
    /// Per subassembly made in this design: the joints between the parts inside it, listed at
    /// every placement of it.
    owned_by_component: std::collections::HashMap<u64, Vec<(usize, PlacementJoint)>>,
    /// The joints the design owns itself.
    design: std::collections::HashSet<u64>,
    /// The name of each subassembly placement that owns a joint, for its "Joints in …" folders.
    owner_names: std::collections::HashMap<u64, String>,
    /// Per joint a subassembly owns: the key of that subassembly's Joints folder, whose eye hides
    /// it. A subassembly placed more than once lists the same joints at each placement, so its
    /// Joints rows share the one key, its first placement's.
    folders: std::collections::HashMap<u64, String>,
    /// Per joint: the two placements it joins, one level below its owner ("Base:1 – Arm:1"),
    /// shown beside it in its owner's Joints row.
    joined: std::collections::HashMap<u64, String>,
}

/// The two placements joint `id` joins in the assembly that owns it ("Base:1 – Arm:1").
pub(crate) fn joined_names(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, id: u64) -> String {
    with_joint_index(doc, |index| index.joined.get(&id).cloned()).unwrap_or_default()
}

/// The key of the Joints folder of the subassembly that owns joint `id`; `None` for a joint of the
/// design itself, whose folder is `c0/joints`.
fn owner_folder(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, id: u64) -> Option<String> {
    with_joint_index(doc, |index| index.folders.get(&id).cloned())
}

/// Do the folders joint `id` belongs to show: the design's Joints folder, and the one of the
/// subassembly that owns it? The same as [`Session::joint_drawn`] asks, from the joint index.
fn joint_folders_shown(s: &Session, id: u64) -> bool {
    !s.folder_hidden("c0/joints") && !(s.placed_joints_hidden() && owner_folder_hidden(s, id))
}

/// Is the Joints folder of the subassembly that owns joint `id` hidden (never for the design's own)?
fn owner_folder_hidden(s: &Session, id: u64) -> bool {
    with_joint_index(&s.doc, |index| index.folders.get(&id).map(|key| s.folder_hidden(key))).unwrap_or(false)
}

/// The name of the subassembly placed at `owner`, which owns some of the design's joints.
pub(crate) fn owner_name(doc: &std::sync::Arc<solidcraft_engine::doc::Document>, owner: u64) -> String {
    with_joint_index(doc, |index| index.owner_names.get(&owner).cloned()).unwrap_or_default()
}

/// The flexible occurrences' own joints (`LinkTree::flexible`), which they have from their linked
/// designs.
fn linked_joints(doc: &solidcraft_engine::doc::Document) -> impl Iterator<Item = u64> + '_ {
    doc.links.values().filter_map(|l| l.tree.as_ref()).flat_map(|t| t.flexible.values().flat_map(|joints| joints.values().copied()))
}

/// Where each joint is listed, in the design's joint order, in one pass over the joints. Which
/// placement owns a joint is the design's to say ([`solidcraft_engine::doc::joints::Joint::owner`]);
/// this only groups the joints for the Browser.
fn placement_joint_index(doc: &solidcraft_engine::doc::Document) -> JointIndex {
    use std::collections::{HashMap, HashSet};
    let names: HashMap<u64, &str> = doc.occurrences.iter().rev().map(|o| (o.id, o.name.as_str())).collect();
    let name_of = |o: u64| names.get(&o).map(|n| (*n).to_string()).unwrap_or_default();
    let component_of: HashMap<u64, u64> = doc.occurrences.iter().map(|o| (o.id, o.component)).collect();
    let component_names: HashMap<u64, &str> = doc.components.iter().map(|c| (c.id, c.name.as_str())).collect();
    // Owned by that occurrence, not by every placement of the linked component.
    let linked: HashSet<u64> = linked_joints(doc).collect();
    let mut index = JointIndex::default();
    let mut attach: HashMap<u64, Vec<PlacementJoint>> = HashMap::new();
    for (order, j) in doc.assembly.joints.iter().enumerate() {
        // A joint attaches, on each side, the placement one level below the assembly that owns
        // it: a part or subassembly placed in that assembly. A part deeper down lists only the
        // joints of the assembly it is placed in, never those of an assembly further up. A side
        // on the owner's own bodies attaches nothing, and is named after the owner's placement.
        let (owned_at, at_a, at_b) = j.attaches(doc);
        let owner = owned_at.last().copied().unwrap_or(0);
        if owner != 0 && !index.owner_names.contains_key(&owner) {
            let name = component_of.get(&owner).and_then(|c| component_names.get(c)).map(|n| (*n).to_string()).unwrap_or_default();
            index.owner_names.insert(owner, name);
        }
        let joint = |other: &str| PlacementJoint {
            id: j.id,
            name: j.name.clone(),
            kind: j.kind,
            constraint: j.constraint,
            suppressed: j.suppressed,
            other: other.to_string(),
            owner,
        };
        let (name_a, name_b) = (name_of(at_a.unwrap_or(j.a.occurrence)), name_of(at_b.unwrap_or(j.b.occurrence)));
        // The assembly's own rows name both placements the joint joins, as a placement's folder
        // names the one it joins that placement to.
        let joined = [name_a.as_str(), name_b.as_str()].into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" – ");
        if owner != 0 {
            index.folders.insert(j.id, Session::joints_folder(&owned_at));
        }
        if owner == 0 {
            index.design.insert(j.id);
        } else if linked.contains(&j.id) {
            index.owned_by_occurrence.entry(owner).or_default().push((order, joint(&joined)));
        } else if let Some(component) = component_of.get(&owner) {
            index.owned_by_component.entry(*component).or_default().push((order, joint(&joined)));
        }
        index.joined.insert(j.id, joined);
        if let Some(at) = at_a {
            attach.entry(at).or_default().push(joint(&name_b));
        }
        if let Some(at) = at_b.filter(|b| Some(*b) != at_a) {
            attach.entry(at).or_default().push(joint(&name_a));
        }
    }
    index.attach = attach.into_iter().map(|(o, list)| (o, list.into())).collect();
    index
}

/// The joint's angle a quarter turn further on. A plain angle stays one, under a full turn, with
/// its digits; an expression keeps its text and gains the turn at its end (#44003).
fn quarter_turn(angle: &str) -> String {
    let angle = angle.trim();
    if angle.is_empty() {
        return "90 deg".into();
    }
    let plain = angle.trim_end_matches("deg").trim_end_matches('°').trim();
    // `inf` and `nan` can name parameters, so they are expressions here.
    if let Some(a) = plain.parse::<f64>().ok().filter(|a| a.is_finite()) {
        return format!("{} deg", ((a + 90.0) % 360.0 * 1e9).round() / 1e9);
    }
    // Only a turn this button added is counted up: after an operator the `+` is a sign.
    let added = |suffix: &str| angle.strip_suffix(suffix).filter(|head| !head.trim_end().ends_with(['+', '-', '*', '/', '^', '(', ',']));
    if let Some(head) = added(" + 90 deg") {
        format!("{head} + 180 deg")
    } else if let Some(head) = added(" + 180 deg") {
        format!("{head} + 270 deg")
    } else if let Some(head) = added(" + 270 deg") {
        head.to_string()
    } else {
        format!("{angle} + 90 deg")
    }
}

#[cfg(test)]
#[path = "dialogs_assembly_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "dialogs_assembly_pick_tests.rs"]
mod pick_tests;

/// Is a named joint origin's triad drawn: its occurrence shown (with its parents), and the
/// Joints folder shown in the design and on that placement. Hidden hardware keeps no triad.
pub fn origin_drawn(s: &Session, name: &str) -> bool {
    s.joint_origin_drawn(name)
}

/// Named joint origins in the viewport: a small triad where each sits in `frames`
/// ([`world_frames`]).
pub fn origins(app: &SolveApp, painter: &egui::Painter, proj: &Proj, frames: &WorldFrames) {
    let t = Tokens::get();
    let len = app.cam.half_height() * 2.0 * 0.04;
    for (name, m) in &frames.origins {
        if !origin_drawn(&app.session, name) {
            continue;
        }
        let at = solidcraft_engine::doc::apply_point(m, Vec3::ZERO);
        let Some(c) = proj.to_screen(at) else { continue };
        for (axis, col) in [(Vec3::X, t.axis_x), (Vec3::Y, t.axis_y), (Vec3::Z, t.axis_z)] {
            if let Some(tip) = proj.to_screen(at + solidcraft_engine::doc::apply_vector(m, axis) * len) {
                painter.line_segment([c, tip], Stroke::new(2.0, col));
            }
        }
        let picked = app.session.selection.iter().any(|s| matches!(s, Sel::JointOrigin { name: n } if n == name));
        let rim = if picked { Stroke::new(2.5, t.sel_edge) } else { Stroke::new(1.5, t.text) };
        painter.circle(c, 4.5, t.panel, rim);
    }
}

/// The joints whose glyph the viewport draws, and whether each is highlighted. A hidden joint
/// isn't drawn (it still constrains and moves the parts), except while it is picked in the
/// browser: then it shows highlighted until the pick goes away.
pub fn drawn_joints(app: &SolveApp) -> Vec<(u64, bool)> {
    // `Session::joint_drawn` for each joint, with the Joints folder looked up once: it was looked
    // up again for every joint of the design at every frame.
    let folder_shown = !app.session.folder_hidden("c0/joints");
    let placed_hidden = app.session.placed_joints_hidden();
    let inactive = app.session.doc.inactive_pattern_occurrences();
    app.session
        .doc
        .assembly
        .joints
        .iter()
        .filter(|j| !j.uses_any_occurrence(&inactive))
        .filter_map(|j| {
            let picked = app.tree.picked_joints.contains(&j.id);
            let shown = folder_shown && app.session.joint_visible(j.id) && !(placed_hidden && owner_folder_hidden(&app.session, j.id));
            (picked || shown).then_some((j.id, picked))
        })
        .collect()
}

struct ProvisionalOccurrenceSizes {
    rev: u64,
    world: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    cold_indices: Vec<usize>,
    sizes: std::collections::HashMap<u64, f64>,
}

thread_local! {
    /// The size (box diagonal) of each occurrence's bodies, for the design revision it was found in.
    static OCCURRENCE_SIZES: std::cell::RefCell<Option<(u64, std::collections::HashMap<u64, f64>)>> = const { std::cell::RefCell::new(None) };
    /// Provisional outline-backed occurrence sizes for a revision that still has cold bodies,
    /// reused across frames at the same revision as long as none of those cold bodies became meshed.
    static PROVISIONAL_OCCURRENCE_SIZES: std::cell::RefCell<Option<ProvisionalOccurrenceSizes>> = const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static OCCURRENCE_SIZES_COMPUTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn body_is_meshed(b: &solidcraft_engine::doc::ModelBody) -> bool {
    b.mesh_bounds_made() || b.mesh_in_place_made() || b.cached_mesh().is_some()
}

/// The size (box diagonal, mm) of each occurrence's bodies, including those of the occurrences
/// inside it; occurrence 0 is the root's own bodies. Found once per design revision, in one
/// pass over the bodies, as [`occurrence_bounds`] would find it for each occurrence.
fn occurrence_sizes(s: &Session) -> std::collections::HashMap<u64, f64> {
    let rev = s.revision;
    if let Some(v) = OCCURRENCE_SIZES.with(|o| o.borrow().as_ref().filter(|(k, _)| *k == rev).map(|(_, v)| v.clone())) {
        return v;
    }
    let Ok(world) = s.world_state() else { return std::collections::HashMap::new() };
    if let Some(v) = PROVISIONAL_OCCURRENCE_SIZES.with(|p| {
        let borrow = p.borrow();
        let cached = borrow.as_ref()?;
        let same_world = cached.world.upgrade().is_some_and(|w| std::sync::Arc::ptr_eq(&w, &world));
        if cached.rev == rev && same_world && cached.cold_indices.iter().all(|&idx| world.bodies.get(idx).is_some_and(|b| !body_is_meshed(b))) {
            Some(cached.sizes.clone())
        } else {
            None
        }
    }) {
        return v;
    }
    #[cfg(test)]
    OCCURRENCE_SIZES_COMPUTES.with(|c| c.set(c.get() + 1));
    let model = s.model.state();
    let bodies: std::collections::HashMap<&str, (usize, &solidcraft_engine::doc::ModelBody)> =
        world.bodies.iter().enumerate().rev().map(|(i, b)| (b.name.as_str(), (i, b))).collect();
    let mut boxes: std::collections::HashMap<u64, Aabb3> = std::collections::HashMap::new();
    let mut cold_indices: Vec<usize> = Vec::new();
    for (name, _, path, _) in s.doc.body_frames(&model) {
        let Some(&(idx, b)) = bodies.get(name.as_str()) else { continue };
        // The box the body keeps: a placed copy's mesh is its part's every triangle moved, and
        // this runs while a frame is drawn, after each click. Never trigger cold tessellation on
        // the window thread: fall back to outline bounds until the body is meshed, and keep a
        // provisional cache keyed by revision + cold body indices until any of them meshes.
        let bb = if body_is_meshed(b) {
            b.mesh_bounds()
        } else {
            cold_indices.push(idx);
            b.outline_bounds()
        };
        let owners: Vec<u64> = if path.is_empty() { vec![0] } else { path.clone() };
        for o in owners {
            let e = boxes.entry(o).or_default();
            *e = e.union(&bb);
        }
    }
    cold_indices.sort_unstable();
    cold_indices.dedup();
    let v: std::collections::HashMap<u64, f64> = boxes.into_iter().filter(|(_, b)| !b.is_empty()).map(|(o, b)| (o, b.diagonal())).collect();
    if cold_indices.is_empty() {
        OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = Some((rev, v.clone())));
        PROVISIONAL_OCCURRENCE_SIZES.with(|p| *p.borrow_mut() = None);
    } else {
        PROVISIONAL_OCCURRENCE_SIZES.with(|p| {
            *p.borrow_mut() = Some(ProvisionalOccurrenceSizes { rev, world: std::sync::Arc::downgrade(&world), cold_indices, sizes: v.clone() });
        });
    }
    v
}

/// A joint glyph's axis half-length is at most this share of the view height ...
const GLYPH_VIEW_SHARE: f64 = 0.05;
/// ... and at most this share of the smaller joined part's size, so zoomed out the glyphs
/// shrink with the parts they join instead of covering them (#6404).
const GLYPH_PART_SHARE: f64 = 0.25;
/// The half size (screen points) of a rigid joint's square mark.
const RIGID_MARK: f32 = 3.5;

/// How one joint's glyph is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JointGlyph {
    pub id: u64,
    pub picked: bool,
    /// A rigid joint has no motion: a small square, no axis or ring.
    pub rigid: bool,
    /// Half the motion axis (world mm); the ring's radius is half of it.
    pub len: f64,
    /// Lies on a glyph drawn before it (zoomed out, joints piled up): drawn faint.
    pub faded: bool,
    pub centre: Pos2,
}

/// The glyphs to draw, in drawing order: picked joints first, then moving joints, then rigid
/// ones. Each is sized to the view and to the parts it joins; one whose centre falls inside a
/// glyph planned before it is faded, unless it is picked. A badge style
/// (`joint_symbols`) reaches as far as its badge, the same wherever the joint sits.
///
/// The pick, the paint and the quiet-motion check each ask for the plan in one frame, with the
/// same projection and joints (#31636): the last plan is kept with what it was made from, and
/// handed out again while all of that is unchanged.
pub(crate) fn joint_glyph_plan(app: &SolveApp, proj: &Proj) -> Vec<JointGlyph> {
    joint_glyph_plan_at(app, proj, &world_frames(&app.session))
}

/// [`joint_glyph_plan`] with the joints standing where `frames` has them.
fn joint_glyph_plan_at(app: &SolveApp, proj: &Proj, frames: &std::sync::Arc<WorldFrames>) -> Vec<JointGlyph> {
    // Sizing joint markers needs the bounds of every occurrence. Wait until
    // the editable design lands and background open meshing finishes so this
    // draw never tessellates pending parts on the window thread.
    if crate::file_load::browser_preview(app) || crate::open_meshing::framing(app) {
        return Vec::new();
    }
    let drawn = drawn_joints(app);
    if drawn.is_empty() {
        return Vec::new();
    }
    let s = &app.session;
    let key = GlyphPlanKey {
        revision: s.revision,
        design: std::sync::Arc::as_ptr(&s.doc),
        model: std::sync::Arc::as_ptr(&s.model.state()),
        frames: frames.clone(),
        vp: proj.vp,
        rect: proj.rect,
        half_height: app.cam.half_height(),
        badge: crate::joint_symbols::badge_reach(app.preferences.joint_symbols),
        drawn,
    };
    if let Some(plan) = GLYPH_PLAN.with_borrow(|kept| kept.as_ref().filter(|(k, _)| *k == key).map(|(_, plan)| plan.clone())) {
        return plan;
    }
    #[cfg(test)]
    GLYPH_PLANS_MADE.with(|n| n.set(n.get() + 1));
    let plan = plan_joint_glyphs(app, proj, frames, key.drawn.clone());
    GLYPH_PLAN.set(Some((key, plan.clone())));
    plan
}

/// What a joint glyph plan is made from ([`joint_glyph_plan`]): the design and its revision, where
/// the joints stand, the projection, the view's height, the mark style and the joints drawn.
#[derive(PartialEq)]
struct GlyphPlanKey {
    revision: u64,
    design: *const solidcraft_engine::doc::Document,
    model: *const solidcraft_engine::doc::ModelState,
    frames: std::sync::Arc<WorldFrames>,
    vp: solidcraft_viewport::Mat4,
    rect: egui::Rect,
    half_height: f64,
    badge: Option<f32>,
    drawn: Vec<(u64, bool)>,
}

thread_local! {
    /// The last joint glyph plan, with what it was made from.
    static GLYPH_PLAN: std::cell::RefCell<Option<(GlyphPlanKey, Vec<JointGlyph>)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How many joint glyph plans were made, not handed out again.
    pub(crate) static GLYPH_PLANS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`joint_glyph_plan`] made afresh, for the joints `drawn`.
fn plan_joint_glyphs(app: &SolveApp, proj: &Proj, frames: &WorldFrames, drawn: Vec<(u64, bool)>) -> Vec<JointGlyph> {
    let sizes = occurrence_sizes(&app.session);
    let view_len = app.cam.half_height() * 2.0 * GLYPH_VIEW_SHARE;
    let badge = crate::joint_symbols::badge_reach(app.preferences.joint_symbols);
    let at = |m: &solidcraft_engine::doc::Mat, x: f64, y: f64, z: f64| solidcraft_engine::doc::apply_point(m, Vec3::new(x, y, z));
    // Each joint and its frame by id, looked up once: a search of both lists for every drawn joint
    // made the plan quadratic in the joint count (#31636). The first of an id wins, as a search does.
    let mut joints = std::collections::HashMap::with_capacity(app.session.doc.assembly.joints.len());
    for j in &app.session.doc.assembly.joints {
        joints.entry(j.id).or_insert(j);
    }
    let mut frame_of = std::collections::HashMap::with_capacity(frames.joints.len());
    for (f, m) in &frames.joints {
        frame_of.entry(*f).or_insert(m);
    }
    let mut plan = Vec::new();
    for (id, picked) in drawn {
        let Some(j) = joints.get(&id).copied() else { continue };
        let Some(m) = frame_of.get(&id).copied() else { continue };
        let Some(centre) = proj.to_screen(at(m, 0.0, 0.0, 0.0)) else { continue };
        let part = [j.a.occurrence, j.b.occurrence]
            .iter()
            .filter_map(|o| sizes.get(o).copied())
            .filter(|d| d.is_finite() && *d > 0.0)
            .fold(f64::INFINITY, f64::min);
        let len = view_len.min(part * GLYPH_PART_SHARE);
        plan.push((JointGlyph { id, picked, rigid: j.kind == JointKind::Rigid, len, faded: false, centre }, *m));
    }
    plan.sort_by_key(|(g, _)| (!g.picked, g.rigid));
    // Screen reach of each glyph: its badge, or its ring (or a rigid mark), for the overlap test.
    let reach = |g: &JointGlyph, m: &solidcraft_engine::doc::Mat| -> f32 {
        if let Some(radius) = badge {
            return radius;
        }
        if g.rigid {
            return RIGID_MARK;
        }
        let r = g.len * 0.5;
        [(r, 0.0, 0.0), (0.0, r, 0.0)]
            .iter()
            .filter_map(|p| proj.to_screen(at(m, p.0, p.1, p.2)))
            .map(|q| q.distance(g.centre))
            .fold(RIGID_MARK, f32::max)
    };
    let marks: Vec<(Pos2, f32, bool)> = plan.iter().map(|(g, m)| (g.centre, reach(g, m), g.picked)).collect();
    // One mark fades another when its centre is nearer than the larger of their two reaches.
    let fades = |c: Pos2, rc: f32, centre: Pos2, r: f32| c.distance(centre) < rc.max(r);
    for ((g, _), faded) in plan.iter_mut().zip(faded_marks(&marks, fades)) {
        g.faded = faded;
    }
    plan.into_iter().map(|(g, _)| g).collect()
}

/// Which glyphs are faded, for each (centre, reach, picked) in drawing order: one that a glyph
/// placed before it `fades` (asked with the placed glyph's centre and reach, then its own), unless
/// it is picked. A faded glyph is not placed, so it fades none after it. `fades` must hold only for
/// centres nearer than the larger of the two reaches.
///
/// The placed glyphs are kept in a grid of cells as wide as the largest reach, so each glyph is
/// tested against those in its cell and the eight around it: any glyph near enough to fade it is
/// there. Testing each against every one placed before it was quadratic when few overlap (#31636).
/// With a reach or a centre that is not a finite number, or no reach above zero, every glyph is
/// tested against every one placed.
fn faded_marks(marks: &[(Pos2, f32, bool)], fades: impl Fn(Pos2, f32, Pos2, f32) -> bool) -> Vec<bool> {
    let cell = marks.iter().map(|(_, r, _)| *r).fold(0.0, f32::max);
    let finite = marks.iter().all(|(c, r, _)| c.x.is_finite() && c.y.is_finite() && r.is_finite());
    let gridded = cell > 0.0 && finite;
    // Saturating casts: a centre far off the screen shares the outermost cell, which is still tested whole.
    let key = |c: Pos2| if gridded { ((c.x / cell).floor() as i32, (c.y / cell).floor() as i32) } else { (0, 0) };
    let mut placed: std::collections::HashMap<(i32, i32), Vec<(Pos2, f32)>> = std::collections::HashMap::new();
    let mut faded = Vec::with_capacity(marks.len());
    for &(centre, r, picked) in marks {
        let (i, j) = key(centre);
        let near = || {
            (-1..=1).flat_map(|di| (-1..=1).map(move |dj| (di, dj))).any(|(di, dj)| {
                placed.get(&(i.saturating_add(di), j.saturating_add(dj))).is_some_and(|cell| cell.iter().any(|(c, rc)| fades(*c, *rc, centre, r)))
            })
        };
        let fade = !picked && near();
        if !fade {
            placed.entry((i, j)).or_default().push((centre, r));
        }
        faded.push(fade);
    }
    faded
}

/// How near (screen points) the pointer must come to a glyph's centre for its tooltip.
const GLYPH_TIP_REACH: f32 = 8.0;

/// The joint whose glyph the pointer at `pos` is on: the nearest centre within reach, and of
/// glyphs on the same spot the one drawn on top (#6404).
pub(crate) fn joint_glyph_at(plan: &[JointGlyph], pos: Pos2) -> Option<u64> {
    plan.iter().map(|g| (g.id, g.centre.distance(pos))).filter(|(_, d)| *d <= GLYPH_TIP_REACH).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(id, _)| id)
}

/// A glyph's tooltip: the joint's name and type, e.g. "Glue (Rigid)", or the name alone when it says the type ("Rigid 7"), so the square, ring and
/// axis explain themselves (#6404).
pub(crate) fn joint_glyph_tip(app: &SolveApp, id: u64) -> Option<String> {
    let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
    let kind = app.tr_by_id(kind_label(j.kind));
    // A name that already says the type ("Rigid 7") is enough on its own.
    Some(if j.name.to_lowercase().contains(&kind.to_lowercase()) { j.name.clone() } else { format!("{} ({kind})", j.name) })
}

/// Joint glyphs in the viewport, in the style Preferences picks (`joint_symbols`). The default,
/// [`RING_AND_AXIS`], draws a ring where a moving joint sits, its motion axis and its limits
/// (ticks on the ring for a turn, along the axis for a slide), and a small square for a rigid
/// joint ([`ring_shapes`]). The other styles draw a round badge with the pictogram of the joint's
/// type, the same size wherever it sits ([`crate::joint_symbols::badge_shapes`]): joints that
/// don't let their parts move draw quiet, a joint with a limit has a mark on its rim, and a picked
/// joint's badge is larger and filled.
/// Clicking a glyph picks its joint before the face, edge or vertex under it, and a right-click
/// opens the joint's menu; hovering one names the joint and its type. Each stands where `frames`
/// ([`world_frames`]) has its joint.
pub fn joint_glyphs(app: &SolveApp, painter: &egui::Painter, proj: &Proj, frames: &std::sync::Arc<WorldFrames>) {
    let plan = joint_glyph_plan_at(app, proj, frames);
    if plan.is_empty() {
        return;
    }
    let ctx = painter.ctx();
    let pointer = ctx
        .input(|i| if i.pointer.any_down() { None } else { i.pointer.hover_pos() })
        .filter(|p| painter.clip_rect().contains(*p) && !crate::shell::covered(app, *p));
    if let Some(p) = pointer
        && let Some(id) = joint_glyph_at(&plan, p)
        && let Some(tip) = joint_glyph_tip(app, id)
    {
        egui::containers::Tooltip::always_open(
            ctx.clone(),
            painter.layer_id(),
            egui::Id::unique(("joint_glyph_tip", id)),
            egui::PopupAnchor::Pointer,
        )
        .show(|ui| ui.label(tip));
    }
    let t = Tokens::get();
    let style = app.preferences.joint_symbols;
    let rings = style == RING_AND_AXIS;
    let bright = (app.preferences.highlight_moving_joints && !rings).then(|| crate::joint_symbols::bright(&app.session));
    // Back to front, so the glyphs drawn first in the plan end up on top.
    for g in plan.iter().rev() {
        let Some(j) = app.session.doc.assembly.joints.iter().find(|j| j.id == g.id) else { continue };
        let Some((_, m)) = frames.joints.iter().find(|(f, _)| *f == g.id) else { continue };
        crate::scenario::publish_handle(&format!("joint-glyph:{}", j.name), g.centre);
        let (stroke, rim) = glyph_strokes(app, g.id, g.picked, j.suppressed);
        let screen = |x: f64, y: f64, z: f64| proj.to_screen(solidcraft_engine::doc::apply_point(m, Vec3::new(x, y, z)));
        if rings {
            painter.extend(ring_shapes(&screen, j.kind, &j.limits, g, stroke, rim, &t));
            continue;
        }
        use crate::joint_symbols::Mood;
        // A joint lit by its pick or by its hovered browser row draws as a picked one does, in
        // the colour its core stroke has.
        let mood = if rim.is_some() {
            Mood::Picked
        } else if j.suppressed {
            Mood::Suppressed
        } else if bright.as_ref().is_some_and(|joints| !joints.contains(&g.id)) {
            Mood::Quiet
        } else {
            Mood::Bright
        };
        // x runs along the joint's travel as it looks from here.
        let travel = crate::joint_symbols::along(j.kind).and_then(|d| screen(d[0] * g.len, d[1] * g.len, d[2] * g.len)).map(|tip| tip - g.centre);
        let x = travel.filter(|d| d.length() > 4.0).map_or(vec2(1.0, 0.0), |d| if d.x < 0.0 { -d.normalized() } else { d.normalized() });
        let look = crate::joint_symbols::badge(style, j.kind, mood, stroke.color, &t);
        painter.extend(crate::joint_symbols::badge_shapes(g.centre, x, j.kind, &look, crate::joint_symbols::has_limit(j), g.faded, &t));
    }
}

/// A joint glyph's core stroke and, while it is picked or hovered (its browser row or the glyph
/// itself), the lighter rim under it: the colours and widths a selected or hovered body's edges
/// use.
pub(crate) fn glyph_strokes(app: &SolveApp, id: u64, picked: bool, suppressed: bool) -> (Stroke, Option<Stroke>) {
    let hovered = app.viewport.hover_joint == Some(id) || app.viewport.hover_glyph == Some(id);
    lit_strokes(&Tokens::get(), picked, hovered, suppressed)
}

/// [`glyph_strokes`] from a joint's state alone: picked, it takes the selection's core and rim,
/// hovered or not; hovered, the hovered edge's core and halo; unlit, a plain accent stroke, dim
/// while the joint is suppressed, and no rim.
pub(crate) fn lit_strokes(t: &Tokens, picked: bool, hovered: bool, suppressed: bool) -> (Stroke, Option<Stroke>) {
    let lit = if picked {
        Some((t.sel_edge, t.sel_edge_rim))
    } else if hovered {
        Some((t.hover_edge, t.hover_edge_halo))
    } else {
        None
    };
    match lit {
        Some((core, rim)) => (Stroke::new(2.5, core), Some(Stroke::new(2.5 + 3.0, rim))),
        None => (Stroke::new(1.5, if suppressed { t.text_dim } else { t.accent }), None),
    }
}

/// The `joint_symbols` style that draws a ring and axis in the model, as before badges; the
/// default.
pub const RING_AND_AXIS: u8 = crate::joint_symbols::RING_AND_AXIS;

/// The [`RING_AND_AXIS`] glyph of a joint of `kind` with these `limits`, `screen` placing a point
/// of the joint's frame: a ring where a moving joint sits, its motion axis and its limits (ticks
/// across the ring for a turn, across the axis or slot for a slide), or a small square for a rigid
/// joint, faint where the plan says it lies on another. `stroke` is its core ([`glyph_strokes`]);
/// `rim`, while the joint is lit, is drawn under the core.
pub(crate) fn ring_shapes(
    screen: &impl Fn(f64, f64, f64) -> Option<Pos2>,
    kind: JointKind,
    limits: &[Option<(f64, f64)>],
    g: &JointGlyph,
    stroke: Stroke,
    rim: Option<Stroke>,
    t: &Tokens,
) -> Vec<egui::Shape> {
    let mut out = Vec::new();
    // A glyph piled on another is drawn faint.
    let fade = |s: Stroke| if g.faded { Stroke::new(s.width, s.color.gamma_multiply(0.3)) } else { s };
    let (stroke, rim) = (fade(stroke), rim.map(fade));
    let width = stroke.width;
    let c = g.centre;
    let fill = if g.faded { t.panel.gamma_multiply(0.3) } else { t.panel };
    if g.rigid {
        let half = if g.picked { RIGID_MARK + 1.0 } else { RIGID_MARK };
        let square = egui::Rect::from_center_size(c, vec2(half * 2.0, half * 2.0));
        if let Some(rim) = rim {
            out.push(egui::Shape::rect_stroke(square, 0.0, rim, egui::StrokeKind::Middle));
        }
        out.push(egui::Shape::Rect(egui::epaint::RectShape::new(square, 0.0, fill, stroke, egui::StrokeKind::Middle)));
        return out;
    }
    let len = g.len;
    let r = len * 0.5;
    // The motion axis (z), both ways, and a ring about it: the rim first, then the core.
    let axis = match (screen(0.0, 0.0, -len), screen(0.0, 0.0, len)) {
        (Some(a), Some(b)) => Some([a, b]),
        _ => None,
    };
    for s in rim.into_iter().chain([stroke]) {
        if let Some(axis) = axis {
            out.push(egui::Shape::line_segment(axis, s));
        }
        out.extend(motion_ring(screen, r, s));
    }
    // Limits: ticks across the ring for a turn, across the axis (or slot) for a slide.
    let warning = if g.faded { t.warning.gamma_multiply(0.3) } else { t.warning };
    for (i, lim) in limits.iter().enumerate() {
        let Some((lo, hi)) = lim else { continue };
        let name = kind.dofs().get(i).copied().unwrap_or("");
        for v in [*lo, *hi] {
            if !v.is_finite() {
                continue;
            }
            let (p, q) = match name {
                "angle" => ((v.det_cos() * r * 0.7, v.det_sin() * r * 0.7, 0.0), (v.det_cos() * r * 1.3, v.det_sin() * r * 1.3, 0.0)),
                "distance" if v.abs() < 1e6 => ((-r * 0.3, 0.0, v), (r * 0.3, 0.0, v)),
                "slide" if v.abs() < 1e6 => ((v, -r * 0.3, 0.0), (v, r * 0.3, 0.0)),
                _ => continue,
            };
            if let (Some(p), Some(q)) = (screen(p.0, p.1, p.2), screen(q.0, q.1, q.2)) {
                out.push(egui::Shape::line_segment([p, q], Stroke::new(width, warning)));
            }
        }
    }
    if let Some(rim) = rim {
        out.push(egui::Shape::circle_stroke(c, 4.5, rim));
    }
    out.push(egui::Shape::Circle(egui::epaint::CircleShape { center: c, radius: if rim.is_some() { 4.5 } else { 3.5 }, fill, stroke }));
    out
}

/// A ring of radius `r` about a joint's axis.
fn motion_ring(screen: &impl Fn(f64, f64, f64) -> Option<Pos2>, r: f64, stroke: Stroke) -> Option<egui::Shape> {
    let ring: Vec<Pos2> = (0..=32)
        .filter_map(|k| {
            let a = k as f64 / 32.0 * std::f64::consts::TAU;
            screen(r * a.det_cos(), r * a.det_sin(), 0.0)
        })
        .collect();
    (ring.len() > 1).then(|| egui::Shape::line(ring, stroke))
}

#[cfg(test)]
#[path = "joint_glyph_tests.rs"]
mod joint_glyph_tests;

#[cfg(test)]
#[path = "joint_browser_tests.rs"]
mod joint_browser_tests;

#[cfg(test)]
mod provisional_occurrence_tests {
    use super::*;

    #[test]
    fn provisional_occurrence_sizes_cached_without_recompute_until_cold_body_meshes() {
        OCCURRENCE_SIZES.with(|o| *o.borrow_mut() = None);
        PROVISIONAL_OCCURRENCE_SIZES.with(|p| *p.borrow_mut() = None);
        let mut s = solidcraft_engine_app::session();
        s.execute("component.create", &serde_json::json!({"name": "Masked", "grounded": true})).unwrap();
        s.execute("solid.box", &serde_json::json!({"length": 12.0, "width": 8.0, "height": 6.0})).unwrap();
        s.execute("component.activate", &serde_json::json!({"component": "root"})).unwrap();
        s.execute("component.create", &serde_json::json!({"name": "Visible"})).unwrap();
        s.execute("solid.cylinder", &serde_json::json!({"base": [40.0, 0.0, 0.0], "radius": 5.0, "height": 10.0})).unwrap();
        s.execute("component.activate", &serde_json::json!({"component": "root"})).unwrap();
        let doc = (*s.doc).clone();
        let saved = s.model.saved(&s.doc).unwrap();
        let cold = Session::opened(doc, Some(&saved));
        let world = cold.world_state().unwrap();
        assert_eq!(world.bodies.len(), 2);
        let _ = world.bodies[1].mesh_bounds();
        assert!(!body_is_meshed(&world.bodies[0]), "masked body must remain cold");

        OCCURRENCE_SIZES_COMPUTES.with(|c| c.set(0));
        let first = occurrence_sizes(&cold);
        for _ in 0..9 {
            let next = occurrence_sizes(&cold);
            assert_eq!(next, first);
        }
        assert_eq!(OCCURRENCE_SIZES_COMPUTES.with(|c| c.get()), 1, "provisional cache must avoid recomputes while cold body stays unmeshed");
        assert!(!body_is_meshed(&world.bodies[0]), "occurrence_sizes must never mesh cold bodies");

        // Warming the lone cold body invalidates the provisional entry and promotes to exact OCCURRENCE_SIZES.
        let _ = world.bodies[0].mesh_bounds();
        let exact = occurrence_sizes(&cold);
        assert_eq!(OCCURRENCE_SIZES_COMPUTES.with(|c| c.get()), 2);
        assert!(OCCURRENCE_SIZES.with(|o| o.borrow().as_ref().is_some_and(|(r, _)| *r == cold.revision)));
        let exact_cached = occurrence_sizes(&cold);
        assert_eq!(exact, exact_cached);
        assert_eq!(OCCURRENCE_SIZES_COMPUTES.with(|c| c.get()), 2);
    }
}
