//! Selection inputs and the geometry behind picking: what a command input accepts, the origin
//! widget (a fixed size on screen), ray tests against planar quads, and window/crossing box
//! selection. The pure parts are unit tested; the viewport uses them.

use cad_values::Vec3;
use egui::{Pos2, Rect};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::viewport::Hit;

pub(crate) use solidcraft_engine::pick_pieces::polyline_mid;
pub(crate) use solidcraft_engine::selection_context::same_item;
pub(crate) use solidcraft_viewport_egui::nearest_glyph;

/// A set of picks by [`same_item`] identity: model edges and faces by body and index in a hash
/// set, anything else in a list.
#[derive(Default)]
pub(crate) struct ItemSet {
    keyed: std::collections::HashSet<(bool, String, usize)>,
    other: Vec<Sel>,
}

impl ItemSet {
    pub(crate) fn of<'a>(items: impl IntoIterator<Item = &'a Sel>) -> ItemSet {
        let mut set = ItemSet::default();
        for x in items {
            set.insert(x);
        }
        set
    }

    fn key(x: &Sel) -> Option<(bool, &str, usize)> {
        match x {
            Sel::Edge { body, index, .. } => Some((true, body.as_str(), *index)),
            Sel::Face { body, index, .. } => Some((false, body.as_str(), *index)),
            _ => None,
        }
    }

    /// Add `x`; whether it was not in the set yet.
    pub(crate) fn insert(&mut self, x: &Sel) -> bool {
        match ItemSet::key(x) {
            Some((edge, body, index)) => self.keyed.insert((edge, body.to_owned(), index)),
            None if self.other.iter().any(|y| same_item(x, y)) => false,
            None => {
                self.other.push(x.clone());
                true
            }
        }
    }

    pub(crate) fn contains(&self, x: &Sel) -> bool {
        match ItemSet::key(x) {
            Some((edge, body, index)) => self.keyed.contains(&(edge, body.to_owned(), index)),
            None => self.other.iter().any(|y| same_item(x, y)),
        }
    }
}

/// Whether the selection holds the body `body`: selected on its own, or through a selected
/// occurrence (the bodies its placement shows, as its Browser row lists them).
pub(crate) fn holds_body(session: &solidcraft_engine::Session, body: &str) -> bool {
    // Select All holds every shown body.
    if session.all_bodies_selected() {
        return session.body_visible(body);
    }
    session.selection.iter().any(|s| match s {
        Sel::Body { name } => name == body,
        Sel::Occurrence { path } => session.occurrence_bodies_shared(path, true).is_ok_and(|b| b.iter().any(|n| n == body)),
        _ => false,
    })
}

/// Distinct point intents for the alignment command, without creating sketch points.
pub(crate) fn alignment_points(selection: &[Sel]) -> Option<Vec<serde_json::Value>> {
    solidcraft_engine::sketch_selection::alignment_points(selection)
}

/// Coincident's two operands for a two-item selection.
pub(crate) fn coincident_operands(selection: &[Sel]) -> Option<serde_json::Value> {
    solidcraft_engine::sketch_selection::coincident_operands(selection)
}

/// The current middle of a finite straight sketch edge.
pub(crate) fn line_midpoint(sk: &solidcraft_engine::sketch::Sketch, line: usize) -> Option<cad_values::Vec2> {
    let curve = sk.curves.get(line)?;
    if curve.infinite {
        return None;
    }
    let solidcraft_engine::sketch::CurveKind::Line { a, b } = &curve.kind else { return None };
    Some((sk.point(*a)? + sk.point(*b)?) * 0.5)
}

/// What a selection input accepts (bit set).
pub type Accept = u32;
pub const PROFILES: Accept = 1;
pub const EDGES: Accept = 2;
pub const FACES: Accept = 4;
/// Planar faces only.
pub const PLANAR_FACES: Accept = 8;
pub const BODIES: Accept = 16;
/// Origin and construction planes.
pub const PLANES: Accept = 32;
/// Origin axes and straight sketch curves.
pub const AXES: Accept = 64;
pub const VERTICES: Accept = 128;
/// Any sketch curve (a sweep path).
pub const CURVES: Accept = 256;
/// Sketch points of any visible sketch (hole centres); picked as "<sketch id>:<point id>".
pub const POINTS: Accept = 512;
/// Timeline features (pattern objects), picked in the timeline.
pub const FEATURES: Accept = 1024;
/// Bodies (viewport or browser) and/or upstream timeline features whose live created bodies are
/// resolved dynamically on rebuild.
pub const BODY_OR_FEATURE: Accept = BODIES | FEATURES;
/// What Boundary Fill's Tools take: bodies, upstream features, and planes that close them.
pub const FILL_TOOLS: Accept = BODIES | PLANES | FEATURES;
/// Points of the sketch being modified; unlike POINTS these never enable cross-sketch picking.
pub const SKETCH_POINTS: Accept = 2048;
/// The origin point, picked as a vertex of no body (in the viewport or the browser's Origin).
pub const ORIGIN: Accept = 4096;
/// Curves of any sketch, picked with their sketch (`ExternalSketchCurve`): curve ids are a
/// sketch's own, so two sketches can both have a `w2` (frame member lines).
pub const SKETCH_LINES: Accept = 8192;
/// Sketch points with an explicit source sketch; only for commands that consume external references.
pub const EXTERNAL_POINTS: Accept = 16384;
/// Named construction points.
pub const CONSTRUCTION_POINTS: Accept = 32768;
/// Snap points: an edge or face hovered wakes its centre, middle and ends (`snap_wake`).
pub const SNAP_POINTS: Accept = 65536;
/// Placements of components (a pattern of components): a pick in the view or the Browser takes
/// the placement under the active component, as Align's Components do.
pub const OCCURRENCES: Accept = 131072;
/// Sampled points of a visible point cloud (#8933).
pub const CLOUD_POINTS: Accept = 262144;
/// The place on a sketch curve where it is clicked, picked as a point of no body (#37017).
pub const CURVE_PLACES: Accept = 524288;
/// Dimensions of annotation planes, picked by their value text in the view: a `SketchConstraint`
/// named `"<plane id>:<dimension id>"`, as a constraint's id is its own sketch's.
pub const DIMENSIONS: Accept = 2_097_152;
/// Cut faces of the section on show, their edges and corners (#6620): not a body's own, so only
/// what measures takes them.
pub const CUT_FACES: Accept = 1_048_576;
/// An edge and a corner of a cut face, each a kind of its own for the selection filter, which
/// leaves them out with the model's edges and vertices. An input takes them with [`CUT_FACES`].
pub const CUT_EDGES: Accept = 4_194_304;
pub const CUT_VERTICES: Accept = 8_388_608;
/// Named joint origins, picked by name: their triad in the view, or their row in the Browser.
pub const JOINT_ORIGINS: Accept = 16_777_216;
/// What a 3D axis input takes (Revolve, Circular Pattern, Plane at Angle, Move's Rotate): an
/// origin or construction axis, a straight sketch line, and an edge or face of the model that
/// has an axis (a straight or circular edge, a cylinder, cone or torus face; the dialog takes
/// only those, `Dialog::candidate_on`).
pub const AXIS_PICKS: Accept = AXES | EDGES | FACES;
/// What a direction input takes (Rectangular Pattern, Sweep, Ruled Surface, Split Face): an origin
/// or construction axis, a straight sketch line and an edge of the model, a round one standing for
/// its axis (`dialogs::axis_of`).
pub const DIRECTION_PICKS: Accept = AXES | EDGES;
/// What a plane input takes (Create Sketch, Mirror, Offset Plane, Draft's Neutral plane): an
/// origin or construction plane, and a flat face of the model.
pub const PLANE_PICKS: Accept = PLANES | PLANAR_FACES;
/// What a field for one point of the model takes (Offset Plane's Through point, Plane at Angle's
/// Pivot, Cell Grid's Anchor): a vertex, a sketch point, a construction point, a snap point (the
/// middle of an edge, a circle's centre) and the origin. A round edge stands for its centre
/// (`Dialog::circle_centre_pick`), so edges are not among the kinds.
pub const POINT_PICKS: Accept = VERTICES | POINTS | CONSTRUCTION_POINTS | SNAP_POINTS | ORIGIN;
/// What a field for a position and a direction takes (a joint's two sides, Align's From and To
/// while it matches frames): a component and a named joint origin, which are a whole frame each, the origin's and
/// construction planes, axes and points, and a face, an edge or a point of the model
/// (`pick_frame::reference`).
pub const FRAME_PICKS: Accept = POINT_PICKS | FACES | EDGES | PLANES | AXES | OCCURRENCES | JOINT_ORIGINS;

/// What a field for a place on a face takes (Hole's Face, Insert Hardware): a face, flat or curved,
/// at the spot that was clicked, and a sketch point that lies on one.
pub const FACE_PLACE_PICKS: Accept = PLANAR_FACES | FACES | POINTS;
/// What a round face field takes (Gear, Rack and Pinion, Cam's Roller, Axis Through Cylinder): the
/// face, or an edge of it. That the face is round is checked when it is used.
pub const ROUND_FACE_PICKS: Accept = FACES | EDGES;

/// What a pick field is for. The purpose decides the field's filter, its hint, what it draws in
/// the view and how its chips read, so every field of one purpose behaves the same (#39314).
/// Never guess it from [`SelInput::accept`]: ask the purpose ([`SelInput::is_axis`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    /// No shared purpose: the field goes by the kinds it accepts alone.
    #[default]
    Other,
    /// One axis in space ([`SelInput::axis`]).
    Axis,
    /// One axis in space, or the direction square to a flat face ([`SelInput::axis_or_face`]).
    AxisOrFace,
    /// One direction in space ([`SelInput::direction`]). Where the pick lies does not count.
    Direction,
    /// One plane ([`SelInput::plane`]).
    Plane,
    /// One point of the model ([`SelInput::point`]).
    Point,
    /// A position with a direction ([`SelInput::frame`]).
    Frame,
    /// A place on a face ([`SelInput::face_place`]): where the face was clicked counts.
    FacePlace,
    /// One round face, for its axis or its radius ([`SelInput::round_face`]).
    RoundFace,
    /// A place a joint can start at, with its direction ([`SelInput::joint_origin`]).
    JointOrigin,
    /// The direction a joint's side is turned to ([`SelInput::alignment`]).
    Alignment,
    /// A point Move/Copy moves from, to or by ([`SelInput::move_point`]).
    MovePoint,
}

/// The whole objects a field takes and nothing else, where a tool asks which ones it works on: a
/// pattern's Object Type is what its first field takes. A field for one place or direction has a
/// [`Purpose`] instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Objects {
    Bodies,
    BodiesOrFeatures,
    /// Boundary Fill's Tools ([`FILL_TOOLS`]).
    FillTools,
    Features,
    Components,
    Faces,
    FlatFaces,
}

impl Objects {
    /// The objects a set of kinds stands for. This is the one place that compares a whole set.
    pub(crate) fn of(accept: Accept) -> Option<Objects> {
        Some(match accept {
            BODIES => Objects::Bodies,
            BODY_OR_FEATURE => Objects::BodiesOrFeatures,
            FILL_TOOLS => Objects::FillTools,
            FEATURES => Objects::Features,
            OCCURRENCES => Objects::Components,
            FACES => Objects::Faces,
            PLANAR_FACES => Objects::FlatFaces,
            _ => return None,
        })
    }
}

/// One selection input of a command dialog ("Profiles", "Edges", "Plane", ...).
#[derive(Clone, Debug, PartialEq)]
pub struct SelInput {
    pub label: &'static str,
    /// What the pick is for. Set by the purpose's constructor, with the kinds it takes.
    pub purpose: Purpose,
    pub accept: Accept,
    /// Many items (clicks toggle them), or one (a click replaces it).
    pub multi: bool,
    /// Face picks are places on the face, not the face: several on one face add up (a click on
    /// the very spot of one takes it out). For points that pick pieces a face is cut into.
    pub places: bool,
    /// What the input is for, as a message id: its tooltip, and the note a click that picks
    /// nothing leaves under the form (#10428). Without one the tooltip names what it takes.
    pub tip: Option<&'static str>,
    /// Points are picked in order and may repeat: a point pick always appends (a shared corner
    /// picked twice joins two members), Ctrl+click takes out its last occurrence
    /// ([`SelInput::remove_last`]). Other picks toggle as usual. Frame Member's path.
    pub ordered_points: bool,
    pub items: Vec<Sel>,
    /// Where the points picked into this input came from when a hovered flat face offered them
    /// (#11476): a corner, an edge's middle or a hole's centre of that face, with the face, its
    /// outward normal and the edge. A joint origin there lies on the face and follows it by name.
    pub from_face: Vec<(Sel, solidcraft_engine::snap::SnapKind, solidcraft_engine::snap::SnapSource)>,
    /// Whether the input offers Tangent Chain, and whether it is on: `None` for no switch. On,
    /// a picked edge or sketch curve brings its smooth continuations (a path,
    /// rail or boundary to run along: [`crate::dialogs::Dialog::sync_input_chains`]), and in an
    /// input that takes faces alone a picked face brings the faces that continue it smoothly.
    pub chain: Option<bool>,
    /// While Tangent Chain is on: each pick, with the items its chain brought in. `None` for a
    /// pick that lies in an earlier pick's chain: its own chain lies in that one too, so it is
    /// walked only when that earlier pick goes ([`crate::dialogs::Dialog::sync_input_chains`]).
    pub(crate) chain_seeds: Vec<(Sel, Option<Vec<Sel>>)>,
    /// The items as the chains last wrote them: a difference is a pick or a removal to follow.
    pub(crate) chain_written: Vec<Sel>,
    /// The open-loop chain: an edge picked that bounds one
    /// face (a sheet's boundary, or a hole's in it) brings the whole loop of such edges it lies on,
    /// when that loop closes ([`crate::dialogs::Dialog::sync_input_chains`]). An edge of two faces,
    /// or one on open edges that branch or end, stays the edge alone (and its Tangent Chain, when
    /// that is on). Kept in the chains' own `chain_seeds`, so taking out a pick takes its loop out.
    pub open_loops: bool,
    /// The input takes geometry from outside the sketch being edited, never that sketch's own
    /// curves and points (Project and Intersect: the command refuses them, "a sketch cannot
    /// project its own geometry"). A click on one falls through to what lies under it, such as
    /// the body edge a face sketch's projected line covers (#25300).
    pub other_sketches: bool,
    /// The pick box shows because a control asked for it (Extrude's Extent Type for To Object):
    /// that control draws it right under itself, not the pick list at the top of the dialog
    /// ([`crate::dialogs::PickSlots`]).
    pub follows_control: bool,
    /// Points are taken as vertices only: a component's origin, which an input with snap points
    /// otherwise takes as a construction point, is not taken. A plugin's `vertex` field, whose
    /// plugin receives a vertex or nothing.
    pub vertices_only: bool,
}

impl SelInput {
    pub fn new(label: &'static str, accept: Accept, multi: bool) -> SelInput {
        SelInput {
            label,
            purpose: Purpose::Other,
            accept,
            multi,
            places: false,
            tip: None,
            ordered_points: false,
            items: Vec::new(),
            from_face: Vec::new(),
            chain: None,
            chain_seeds: Vec::new(),
            chain_written: Vec::new(),
            open_loops: false,
            other_sketches: false,
            follows_control: false,
            vertices_only: false,
        }
    }

    /// A field for one axis: it takes [`AXIS_PICKS`], an edge or face only where that has an axis
    /// (`dialogs::takes_as_axis`), says so in its hint, draws the axis a round pick stands for and
    /// names it on the chip.
    pub fn axis(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::Axis, ..SelInput::new(label, AXIS_PICKS, false) }
    }

    /// A field for one direction as Translate takes it: an axis field ([`SelInput::axis`]) that also takes a flat face,
    /// for the direction square to it, out of the material.
    pub fn axis_or_face(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::AxisOrFace, ..SelInput::axis(label) }
    }

    /// A field for one direction: it takes [`DIRECTION_PICKS`]. A field that also uses where the
    /// line lies is not one (Perpendicular Plane's Line).
    pub fn direction(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::Direction, ..SelInput::new(label, DIRECTION_PICKS, false) }
    }

    /// A field for one plane: it takes [`PLANE_PICKS`], a face only where it is flat
    /// (`Dialog::candidate_on`).
    pub fn plane(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::Plane, ..SelInput::new(label, PLANE_PICKS, false) }
    }

    /// A field for one point of the model: it takes [`POINT_PICKS`]. Only for a command that keeps
    /// what was picked, or that says it keeps the place alone.
    pub fn point(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::Point, ..SelInput::new(label, POINT_PICKS, false) }
    }

    /// A field for a position and a direction: it takes [`FRAME_PICKS`], and
    /// `pick_frame::reference` says which frame a pick means.
    pub fn frame(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::Frame, ..SelInput::new(label, FRAME_PICKS, false).tip("pick.frame_tip") }
    }

    /// Is this a field for a position and a direction ([`SelInput::frame`])?
    pub fn is_frame(&self) -> bool {
        self.purpose == Purpose::Frame
    }

    /// A field for a place on a face: it takes [`FACE_PLACE_PICKS`]. A field that uses the whole
    /// face, wherever it was clicked, is not one (Lip's Rim face).
    pub fn face_place(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::FacePlace, ..SelInput::new(label, FACE_PLACE_PICKS, false) }
    }

    /// A field for one round face: it takes [`ROUND_FACE_PICKS`].
    pub fn round_face(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::RoundFace, ..SelInput::new(label, ROUND_FACE_PICKS, false) }
    }

    /// A field for a joint's origin or another place read the same way (Joint Origin's Snap,
    /// Motion Trace's Point, Constrain's references): it takes `dialogs_assembly::SNAPS`, and
    /// `dialogs_assembly::picked_snap` says which place a pick means.
    pub fn joint_origin(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::JointOrigin, ..SelInput::new(label, crate::dialogs_assembly::SNAPS, false) }
    }

    /// Is this a field for a joint's origin ([`SelInput::joint_origin`])?
    pub(crate) fn is_joint_origin(&self) -> bool {
        self.purpose == Purpose::JointOrigin
    }

    /// A field for the direction a joint's side is turned to (Joint's and Joint Origin's
    /// alignments): it takes `dialogs_assembly::ALIGNMENTS`, and `dialogs_assembly::alignment_pick`
    /// says which direction a pick means.
    pub(crate) fn alignment(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::Alignment, ..SelInput::new(label, crate::dialogs_assembly::ALIGNMENTS, false) }
    }

    /// A field for a point Move/Copy moves from, to or by: it takes `dialogs_move::ORIGIN_POINTS`,
    /// and `dialogs_move::sel_point` says which point a pick means (a face's place, a round edge's
    /// centre, a component's origin).
    pub(crate) fn move_point(label: &'static str) -> SelInput {
        SelInput { purpose: Purpose::MovePoint, ..SelInput::new(label, crate::dialogs_move::ORIGIN_POINTS, false) }
    }

    /// Is this one of Move/Copy's point fields ([`SelInput::move_point`])?
    pub(crate) fn is_move_point(&self) -> bool {
        self.purpose == Purpose::MovePoint
    }

    /// The whole objects this field takes and nothing else ([`Objects`]).
    pub(crate) fn objects(&self) -> Option<Objects> {
        Objects::of(self.accept)
    }

    /// Give this field the role of `role`, its label, purpose and kinds together, and keep its
    /// picks.
    pub(crate) fn take_role(&mut self, role: SelInput) {
        self.label = role.label;
        self.purpose = role.purpose;
        self.accept = role.accept;
    }

    /// Is this a field for an axis ([`SelInput::axis`], [`SelInput::axis_or_face`])?
    pub fn is_axis(&self) -> bool {
        matches!(self.purpose, Purpose::Axis | Purpose::AxisOrFace)
    }

    /// This input drawn by the control that shows it (see [`SelInput::follows_control`]).
    pub fn follows_control(mut self) -> SelInput {
        self.follows_control = true;
        self
    }

    /// This input with face picks as places (see [`SelInput::places`]).
    pub fn places(mut self) -> SelInput {
        self.places = true;
        self
    }

    /// This input never takes the open sketch's own curves or points (see
    /// [`SelInput::other_sketches`]).
    pub fn other_sketches(mut self) -> SelInput {
        self.other_sketches = true;
        self
    }

    /// This input with a Tangent Chain switch, off (see [`SelInput::chain`]).
    pub fn chains(mut self) -> SelInput {
        self.chain = Some(false);
        self
    }

    /// This input with the open-loop chain (see [`SelInput::open_loops`]): a click on an open edge
    /// takes its whole loop.
    pub fn open_loops(mut self) -> SelInput {
        self.open_loops = true;
        self
    }

    /// Whether the chains rewrite this input's picks: Tangent Chain on, or the open-loop chain.
    pub(crate) fn chained(&self) -> bool {
        self.chain == Some(true) || self.open_loops
    }

    /// This input with a tooltip saying what it is for (see [`SelInput::tip`]).
    pub fn tip(mut self, id: &'static str) -> SelInput {
        self.tip = Some(id);
        self
    }

    /// This input with points picked in order, repeats allowed (see [`SelInput::ordered_points`]).
    pub fn ordered_points(mut self) -> SelInput {
        self.ordered_points = true;
        self
    }

    /// Take out the last occurrence of `sel`; false when it isn't in.
    pub fn remove_last(&mut self, sel: &Sel) -> bool {
        let Some(i) = self.items.iter().rposition(|x| same_item(x, sel)) else { return false };
        self.items.remove(i);
        true
    }

    /// Is this a frame that takes a round sketch curve as its centre (Align's From and To for
    /// bodies)?
    pub(crate) fn takes_curve_centres(&self) -> bool {
        self.is_frame() && self.accept & BODIES == 0 && self.accept & CURVES != 0
    }

    /// A joint's origin and a frame have no position on a sketch curve: `fits`/`accepts` let
    /// `Sel::SketchCurve` through via its `AXES` bit, but `snap_of` can't resolve it. Reject it here
    /// so every path into such an input shares one definition. Free Move's Pivot and Reference,
    /// which take a body too, read a sketch line as the axis it is. A field of another purpose
    /// (Measure's items take sketch curves too) handles them itself. Align's frames for bodies take
    /// a round sketch curve as its centre, so there `field_takes` asks for the curve.
    ///
    /// A field for one point of the model ([`SelInput::point`]) has no reference to a sketch point
    /// on another copy of its part, which `fits` lets through with the snap points: OK would fail
    /// on it.
    pub fn rejects(&self, sel: &Sel) -> bool {
        ((self.is_joint_origin() || self.is_frame() && self.accept & BODIES == 0)
            && match sel {
                Sel::SketchCurve { .. } => !self.takes_curve_centres(),
                Sel::ExternalSketchCurve { .. } => true,
                _ => false,
            })
            || (self.vertices_only && matches!(sel, Sel::ConstructionPoint { .. }))
            || (self.purpose == Purpose::Point && matches!(sel, Sel::PlacedSketchPoint { .. }))
            // A curve or point of the open sketch itself, as a pre-selection or a marquee has it.
            || (self.other_sketches
                && matches!(sel, Sel::SketchCurve { sketch: None, .. } | Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. }))
    }

    /// The selection a hit stands for, if this input accepts it. A curve of another sketch than
    /// the `active` one names its sketch: curve ids repeat from one sketch to the next (#3726).
    pub fn accepts(&self, h: &Hit, active: Option<u64>, planar: impl Fn(&str, usize) -> bool) -> Option<Sel> {
        let a = self.accept;
        if self.other_sketches
            && matches!(h, Hit::SketchCurve { sketch, .. } | Hit::SketchPoint { sketch, .. } | Hit::SketchMidpoint { sketch, .. } if Some(*sketch) == active)
        {
            return None;
        }
        match h {
            Hit::Profile { sketch, index } if a & PROFILES != 0 => Some(Sel::Profile { sketch: *sketch, index: *index }),
            Hit::Edge { body, index, mid, .. } if a & EDGES != 0 => Some(Sel::Edge { body: body.clone(), index: *index, point: *mid }),
            Hit::Face { body, index, point } if a & FACES != 0 || (a & PLANAR_FACES != 0 && planar(body, *index)) => {
                Some(Sel::Face { body: body.clone(), index: *index, point: *point })
            }
            Hit::Face { body, .. } if a & BODIES != 0 => Some(Sel::Body { name: body.clone() }),
            Hit::Plane { name, feature, .. } if a & PLANES != 0 => Some(Sel::Plane { name: name.clone(), feature: *feature }),
            Hit::Axis { name, feature } if a & AXES != 0 => Some(Sel::Axis { name: name.clone(), feature: *feature }),
            Hit::JointOrigin { name, .. } if a & JOINT_ORIGINS != 0 => Some(Sel::JointOrigin { name: name.clone() }),
            Hit::ConstructionPoint { name, feature } if a & CONSTRUCTION_POINTS != 0 => {
                Some(Sel::ConstructionPoint { name: name.clone(), feature: *feature })
            }
            Hit::ConstructionPoint { name, feature } if is_origin(name) && a & (ORIGIN | SNAP_POINTS) != 0 && !self.vertices_only => {
                Some(Sel::ConstructionPoint { name: name.clone(), feature: *feature })
            }
            Hit::SketchPoint3d { sketch, id, .. } if a & POINTS != 0 => Some(Sel::SketchPoint { id: format!("{sketch}:{id}") }),
            // A straight sketch line stands for an axis only in an input that takes axes for
            // what they are: an input that takes curves too (Measure) takes the line as its curve.
            Hit::SketchCurve { sketch, id, straight: true, .. } if a & AXES != 0 && a & CURVES == 0 => Some(curve_pick(id, *sketch, active)),
            Hit::SketchCurve { sketch, id, .. } if a & SKETCH_LINES != 0 => Some(Sel::ExternalSketchCurve { sketch: *sketch, id: id.clone() }),
            Hit::SketchCurve { sketch, id, .. } if a & CURVES != 0 => Some(curve_pick(id, *sketch, active)),
            Hit::SketchCurve { point, .. } if a & CURVE_PLACES != 0 => Some(Sel::Vertex { body: String::new(), point: *point }),
            Hit::SketchPoint { sketch, id, .. } if a & EXTERNAL_POINTS != 0 => Some(Sel::ExternalSketchPoint { sketch: *sketch, id: id.clone() }),
            Hit::SketchPoint { id, .. } if a & SKETCH_POINTS != 0 => Some(Sel::SketchPoint { id: id.clone() }),
            Hit::SketchPoint { sketch, id, .. } if a & POINTS != 0 => Some(Sel::SketchPoint { id: format!("{sketch}:{id}") }),
            Hit::PlacedSketchPoint { sketch, id, path, .. } if a & POINTS != 0 => {
                Some(Sel::PlacedSketchPoint { sketch: *sketch, id: id.clone(), path: path.clone() })
            }
            // The origin, or a snap point of a sketch curve (a line's middle).
            Hit::Vertex { body, point } if body.is_empty() && a & (ORIGIN | SNAP_POINTS) != 0 => {
                Some(Sel::Vertex { body: String::new(), point: *point })
            }
            Hit::Vertex { body, point } if !body.is_empty() && a & VERTICES != 0 => Some(Sel::Vertex { body: body.clone(), point: *point }),
            Hit::PointCloudPoint { cloud, index, point, .. } if a & CLOUD_POINTS != 0 => {
                Some(Sel::PointCloudPoint { cloud: *cloud, index: *index, point: *point })
            }
            Hit::CutFace { .. } | Hit::CutEdge { .. } | Hit::CutVertex { .. } if a & CUT_FACES != 0 => crate::viewport::hit_sel(h),
            _ => None,
        }
    }

    /// Add or remove items: in a multi input a pick toggles, otherwise it replaces. With
    /// [`SelInput::ordered_points`], points append instead.
    pub fn toggle(&mut self, mut picked: Vec<Sel>) {
        if self.multi && self.ordered_points {
            let (points, rest): (Vec<Sel>, Vec<Sel>) = picked.into_iter().partition(is_point);
            self.items.extend(points);
            picked = rest;
        }
        if picked.is_empty() {
            return;
        }
        if !self.multi {
            self.items = picked.into_iter().take(1).collect();
            return;
        }
        // A pick of something already in (or a chain fully in) takes it out.
        let places = self.places;
        let same = |a: &Sel, b: &Sel| same_pick(places, a, b);
        if picked.iter().all(|p| self.items.iter().any(|x| same(x, p))) {
            self.items.retain(|x| !picked.iter().any(|p| same(x, p)));
        } else {
            for p in picked {
                if !self.items.iter().any(|x| same(x, &p)) {
                    self.items.push(p);
                }
            }
        }
    }
}

/// Whether two picks are the same item of an input. Where face picks are `places` (see
/// [`SelInput::places`]), two points on one face are two items (#24384).
pub(crate) fn same_pick(places: bool, a: &Sel, b: &Sel) -> bool {
    match (a, b) {
        (Sel::Face { point: p, .. }, Sel::Face { point: q, .. }) if places => same_item(a, b) && p.dist(*q) <= 1e-9,
        _ => same_item(a, b),
    }
}

/// Is this construction point the origin of the design or of a component, by its name?
pub(crate) fn is_origin(name: &str) -> bool {
    solidcraft_engine::origins::item(name).is_some_and(|(_, item)| item == "O")
}

/// A pick that stands for one point: a vertex (or the origin, or a woken snap point), a sketch
/// point or a construction point.
pub(crate) fn is_point(sel: &Sel) -> bool {
    matches!(sel, Sel::Vertex { .. } | Sel::SketchPoint { .. } | Sel::ConstructionPoint { .. })
}

/// Only visible curve geometry belongs in a path. A 3D point and a brush stroke are also
/// stored as wires. Included curves follow the sketch's Show Projected and link visibility.
pub(crate) fn path_wire(sk: &solidcraft_engine::sketch::Sketch, w: &solidcraft_engine::sketch::Wire) -> bool {
    w.pts.len() >= 2
        && w.ink_diameter.is_none()
        && (!w.fit.is_empty() || !sk.view.hide_projected)
        && !w.link.as_deref().and_then(|id| sk.link(id)).is_some_and(|link| link.hidden)
}

/// A sketch curve as a dialog's pick. A curve of another sketch than the `active` one names its
/// sketch: curve ids repeat from one sketch to the next (#3726).
pub(crate) fn curve_pick(id: &str, sketch: u64, active: Option<u64>) -> Sel {
    Sel::SketchCurve { id: id.to_string(), sketch: (active != Some(sketch)).then_some(sketch) }
}

/// Projections preserve pick order; profile identities occur once, other picks retain repetitions.
pub(crate) trait SelectionExt {
    fn body_names(&self) -> Vec<String>;
    fn curve_ids(&self) -> Vec<String>;
    /// The sketch every curve pick names, when they all name the same one (#3726).
    fn named_sketch(&self) -> Option<u64>;
    fn profiles(&self) -> Vec<(u64, usize)>;
    fn edge_points(&self) -> Vec<Vec3>;
    fn face_points(&self) -> Vec<Vec3>;
}

impl SelectionExt for [Sel] {
    fn body_names(&self) -> Vec<String> {
        self.iter().filter_map(|x| if let Sel::Body { name } = x { Some(name.clone()) } else { None }).collect()
    }
    fn curve_ids(&self) -> Vec<String> {
        self.iter().filter_map(|x| if let Sel::SketchCurve { id, .. } = x { Some(id.clone()) } else { None }).collect()
    }
    fn named_sketch(&self) -> Option<u64> {
        let mut named = self.iter().filter_map(|x| if let Sel::SketchCurve { sketch, .. } = x { Some(*sketch) } else { None });
        let first = named.next()??;
        named.all(|k| k == Some(first)).then_some(first)
    }
    fn profiles(&self) -> Vec<(u64, usize)> {
        let mut seen = std::collections::BTreeSet::new();
        self.iter()
            .filter_map(|x| if let Sel::Profile { sketch, index } = x { Some((*sketch, *index)) } else { None })
            .filter(|profile| seen.insert(*profile))
            .collect()
    }
    fn edge_points(&self) -> Vec<Vec3> {
        self.iter().filter_map(|x| if let Sel::Edge { point, .. } = x { Some(*point) } else { None }).collect()
    }
    fn face_points(&self) -> Vec<Vec3> {
        self.iter().filter_map(|x| if let Sel::Face { point, .. } = x { Some(*point) } else { None }).collect()
    }
}

pub(crate) fn items(inputs: &[SelInput], i: usize) -> &[Sel] {
    inputs.get(i).map(|x| x.items.as_slice()).unwrap_or(&[])
}

pub(crate) fn point_value(v: Vec3) -> serde_json::Value {
    serde_json::json!([v.x, v.y, v.z])
}

/// World size of the origin widget: a fixed fraction of the viewport height, whatever the zoom
/// (`half_height` is half the visible height in mm at the target).
pub fn origin_size(half_height: f64) -> f64 {
    (half_height * 2.0 * 0.075).max(1e-6)
}

/// The three origin plane squares (positive quadrant): name, plane normal and corners.
pub fn origin_quads(size: f64) -> [(&'static str, Vec3, [Vec3; 4]); 3] {
    let s = size;
    [
        ("XY", Vec3::Z, [Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(s, s, 0.0), Vec3::new(0.0, s, 0.0)]),
        ("XZ", Vec3::new(0.0, -1.0, 0.0), [Vec3::ZERO, Vec3::new(s, 0.0, 0.0), Vec3::new(s, 0.0, s), Vec3::new(0.0, 0.0, s)]),
        ("YZ", Vec3::X, [Vec3::ZERO, Vec3::new(0.0, s, 0.0), Vec3::new(0.0, s, s), Vec3::new(0.0, 0.0, s)]),
    ]
}

/// Ray parameter where the ray (o, d) hits the planar quad (corners in order), if it does.
pub fn ray_quad(o: Vec3, d: Vec3, q: &[Vec3; 4]) -> Option<f64> {
    let [a, b, _, dd] = *q;
    let (u, v) = (b - a, dd - a);
    let n = u.cross(v);
    let den = n.dot(d);
    if den.abs() < 1e-12 {
        return None;
    }
    let t = n.dot(a - o) / den;
    if !(t.is_finite() && t >= 0.0) {
        return None;
    }
    let p = o + d * t - a;
    // Coordinates in the (u, v) frame (the quad is a parallelogram).
    let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
    let det = uu * vv - uv * uv;
    if det.abs() < 1e-300 {
        return None;
    }
    let (pu, pv) = (p.dot(u), p.dot(v));
    let s = (pu * vv - pv * uv) / det;
    let r = (pv * uu - pu * uv) / det;
    ((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&r)).then_some(t)
}

/// A rectangle dragged in the viewport selects by window (dragged left to right: items fully
/// inside) or by crossing (right to left: items touching it). A freehand lasso (#4376, the
/// selection shape `UiState::lasso_select`) selects by window whichever way it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxSel {
    /// The rectangle, or the bounds of the lasso.
    pub rect: Rect,
    pub crossing: bool,
    /// The lasso's points in drawing order, closed back to the first; empty for a rectangle.
    pub lasso: Vec<Pos2>,
}

/// Lasso points closer together than this (screen points) add nothing to its shape.
const LASSO_STEP: f32 = 2.0;

impl BoxSel {
    pub fn from_drag(start: Pos2, end: Pos2) -> BoxSel {
        BoxSel { rect: Rect::from_two_pos(start, end), crossing: end.x < start.x, lasso: Vec::new() }
    }

    /// A lasso through these screen points (non-finite ones are left out).
    pub fn lasso(points: &[Pos2]) -> BoxSel {
        let mut sel = BoxSel { rect: Rect::NOTHING, crossing: false, lasso: Vec::new() };
        for p in points {
            sel.extend(*p);
        }
        sel
    }

    /// Is this a lasso rather than a rectangle?
    pub fn is_lasso(&self) -> bool {
        !self.lasso.is_empty()
    }

    /// The lasso drawn on to `p` (a point too close to the last one adds nothing).
    pub fn extend(&mut self, p: Pos2) {
        if !p.is_finite() || self.lasso.last().is_some_and(|q| q.distance(p) < LASSO_STEP) {
            return;
        }
        self.lasso.push(p);
        self.rect = if self.lasso.len() == 1 { Rect::from_min_max(p, p) } else { self.rect.union(Rect::from_min_max(p, p)) };
    }

    /// Does the polyline (screen points) count as selected?
    pub fn takes(&self, pts: &[Pos2]) -> bool {
        if pts.is_empty() {
            return false;
        }
        if self.is_lasso() {
            return self.lasso_takes(pts);
        }
        if !self.crossing {
            return pts.iter().all(|p| self.rect.contains(*p));
        }
        pts.iter().any(|p| self.rect.contains(*p)) || pts.windows(2).any(|w| segment_hits_rect(w[0], w[1], self.rect))
    }

    /// Does the marquee take the rectangular footprint of an on-screen selection target?
    pub(crate) fn takes_rect(&self, rect: Rect) -> bool {
        if !self.crossing {
            // Both a window and a lasso must enclose all four corners. A concave lasso
            // can still cross an edge, so keep its full test for candidates.
            let contained = self.rect.contains_rect(rect);
            if !contained || !self.is_lasso() {
                return contained;
            }
        } else if !self.rect.intersects(rect) && self.rect.is_finite() && self.rect.is_positive() && rect.is_finite() && rect.is_positive() {
            return false;
        }
        self.takes(&[rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()])
    }

    /// Every point inside the closed lasso, and no segment crossing its outline (a concave lasso
    /// can hold both ends of a segment that leaves it in between).
    fn lasso_takes(&self, pts: &[Pos2]) -> bool {
        let n = self.lasso.len();
        if n < 3 || !pts.iter().all(|p| self.rect.contains(*p) && inside_polygon(*p, &self.lasso)) {
            return false;
        }
        let edges = self.lasso.iter().zip(self.lasso.iter().cycle().skip(1));
        !pts.windows(2).any(|w| edges.clone().any(|(&r, &s)| segments_cross(w[0], w[1], r, s)))
    }
}

/// Is `p` inside the closed polygon (even-odd rule)?
pub fn inside_polygon(p: Pos2, polygon: &[Pos2]) -> bool {
    let mut inside = false;
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Does the segment a–b cross the rectangle's boundary or lie inside it?
pub fn segment_hits_rect(a: Pos2, b: Pos2, r: Rect) -> bool {
    if r.contains(a) || r.contains(b) {
        return true;
    }
    let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    (0..4).any(|i| segments_cross(a, b, c[i], c[(i + 1) % 4]))
}

fn segments_cross(p: Pos2, q: Pos2, r: Pos2, s: Pos2) -> bool {
    let o = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let (d1, d2, d3, d4) = (o(r, s, p), o(r, s, q), o(p, q, r), o(p, q, s));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;
    use solidcraft_viewport::{Camera, StandardView};

    #[test]
    fn origin_widget_keeps_its_screen_size() {
        let (w, h) = (1200.0, 800.0);
        let mut sizes = Vec::new();
        for distance in [20.0, 200.0, 5000.0] {
            let mut cam = Camera { distance, ..Default::default() };
            cam.set_view(StandardView::Front);
            let s = origin_size(cam.half_height());
            let a = cam.to_screen(Vec3::ZERO, w, h, distance).unwrap();
            let b = cam.to_screen(Vec3::new(s, 0.0, 0.0), w, h, distance).unwrap();
            sizes.push(b.0 - a.0);
        }
        assert!(sizes.iter().all(|x| (x - sizes[0]).abs() < 1e-6 && *x > 40.0), "{sizes:?}");
    }

    #[test]
    fn rays_hit_origin_quads() {
        let q = origin_quads(10.0);
        // Straight down onto XY at (3, 4).
        let t = ray_quad(Vec3::new(3.0, 4.0, 50.0), Vec3::new(0.0, 0.0, -1.0), &q[0].2).unwrap();
        assert!((t - 50.0).abs() < 1e-12);
        // Outside the quadrant: misses.
        assert!(ray_quad(Vec3::new(-3.0, 4.0, 50.0), Vec3::new(0.0, 0.0, -1.0), &q[0].2).is_none());
        // Parallel: misses.
        assert!(ray_quad(Vec3::new(3.0, 4.0, 50.0), Vec3::X, &q[0].2).is_none());
        // From the front onto XZ.
        assert!(ray_quad(Vec3::new(5.0, -100.0, 5.0), Vec3::Y, &q[1].2).is_some());
        // Behind the ray origin: misses.
        assert!(ray_quad(Vec3::new(3.0, 4.0, -50.0), Vec3::new(0.0, 0.0, -1.0), &q[0].2).is_none());
    }

    #[test]
    fn window_and_crossing_selection() {
        let inside = [pos2(20.0, 20.0), pos2(40.0, 30.0)];
        let partly = [pos2(20.0, 20.0), pos2(140.0, 30.0)];
        let through = [pos2(-10.0, 50.0), pos2(200.0, 50.0)];
        let away = [pos2(300.0, 300.0), pos2(320.0, 330.0)];
        // Left to right: window.
        let w = BoxSel::from_drag(pos2(0.0, 0.0), pos2(100.0, 100.0));
        assert!(!w.crossing);
        assert!(w.takes(&inside) && !w.takes(&partly) && !w.takes(&through) && !w.takes(&away));
        // Right to left: crossing.
        let c = BoxSel::from_drag(pos2(100.0, 100.0), pos2(0.0, 0.0));
        assert!(c.crossing);
        assert!(c.takes(&inside) && c.takes(&partly) && c.takes(&through) && !c.takes(&away));
    }

    #[test]
    fn rectangular_selection_matches_the_original_closed_path() {
        let lasso = BoxSel::lasso(&[pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(40.0, 40.0), pos2(100.0, 100.0), pos2(0.0, 100.0)]);
        let a = pos2(0.0, 0.0);
        let b = pos2(100.0, 100.0);
        for select in [BoxSel::from_drag(a, b), BoxSel::from_drag(b, a), lasso] {
            for x in [-20.0, 0.0, 10.0, 40.0, 100.0, 101.0] {
                for y in [-10.0, 0.0, 50.0, 100.0] {
                    for (w, h) in [(0.0, 0.0), (30.0, 0.0), (30.0, 40.0), (140.0, 120.0)] {
                        let r = Rect::from_two_pos(pos2(x, y), pos2(x + w, y + h));
                        let path = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                        assert_eq!(select.takes_rect(r), select.takes(&path), "{select:?} {r:?}");
                    }
                }
            }
        }
    }

    /// #4376: a freehand lasso takes what is wholly inside it, whichever way it was drawn. An L
    /// shaped loop leaves out what sits in its notch, and a segment whose ends are both inside but
    /// which cuts across the notch.
    #[test]
    fn a_lasso_takes_only_what_is_wholly_inside_it() {
        let l = [pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 40.0), pos2(40.0, 40.0), pos2(40.0, 100.0), pos2(0.0, 100.0)];
        for path in [l.to_vec(), l.iter().rev().copied().collect::<Vec<_>>()] {
            let lasso = BoxSel::lasso(&path);
            assert!(!lasso.crossing, "a lasso selects by window");
            assert!(lasso.takes(&[pos2(10.0, 10.0), pos2(90.0, 20.0)]), "inside the bottom arm");
            assert!(lasso.takes(&[pos2(10.0, 50.0), pos2(30.0, 90.0)]), "inside the left arm");
            assert!(!lasso.takes(&[pos2(60.0, 60.0), pos2(90.0, 90.0)]), "in the notch");
            assert!(!lasso.takes(&[pos2(20.0, 90.0), pos2(90.0, 20.0)]), "both ends inside, across the notch");
            assert!(!lasso.takes(&[pos2(10.0, 10.0), pos2(120.0, 10.0)]), "partly outside");
            assert!(!lasso.takes(&[]), "nothing");
            assert_eq!(lasso.rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)), "the loop's bounds");
        }
        // Fewer than three points enclose nothing; hostile coordinates never panic.
        assert!(!BoxSel::lasso(&[pos2(0.0, 0.0), pos2(10.0, 10.0)]).takes(&[pos2(5.0, 5.0)]));
        let nan = BoxSel::lasso(&[pos2(f32::NAN, 0.0), pos2(10.0, f32::INFINITY), pos2(0.0, 10.0)]);
        assert!(!nan.takes(&[pos2(1.0, 1.0)]));
    }

    #[test]
    fn inputs_toggle_and_filter() {
        let mut inp = SelInput::new("Edges", EDGES, true);
        let e = |i: usize| Sel::Edge { body: "B".into(), index: i, point: Vec3::new(i as f64, 0.0, 0.0) };
        inp.toggle(vec![e(1)]);
        inp.toggle(vec![e(2), e(3)]);
        assert_eq!(inp.items.len(), 3);
        inp.toggle(vec![e(2), e(3)]);
        assert_eq!(inp.items, vec![e(1)]);
        let face = Hit::Face { body: "B".into(), index: 0, point: Vec3::ZERO };
        assert!(inp.accepts(&face, None, |_, _| true).is_none());
        let planes = SelInput::new("Plane", PLANES | PLANAR_FACES, false);
        assert!(planes.accepts(&face, None, |_, _| true).is_some());
        assert!(planes.accepts(&face, None, |_, _| false).is_none());
        let mut one = SelInput::new("Plane", PLANES, false);
        one.toggle(vec![Sel::Plane { name: "XY".into(), feature: None }]);
        one.toggle(vec![Sel::Plane { name: "YZ".into(), feature: None }]);
        assert_eq!(one.items, vec![Sel::Plane { name: "YZ".into(), feature: None }]);
    }
}

#[cfg(test)]
mod shared_geometry_baseline_tests {
    use super::*;

    #[test]
    fn polyline_mid_preserves_degenerate_and_unequal_segments() {
        let p = Vec3::new(10.0, -3.0, 7.0);
        assert_eq!(polyline_mid(&[]), Vec3::ZERO);
        assert_eq!(polyline_mid(&[p]), p);
        assert_eq!(polyline_mid(&[p, p, p]), p);
        assert_eq!(polyline_mid(&[p, p + Vec3::X, p + Vec3::X * 10.0]), p + Vec3::X * 5.0);
        assert_eq!(polyline_mid(&[p, p, p + Vec3::X * 2.0, p + Vec3::X * 2.0 + Vec3::Y * 6.0]), p + Vec3::X * 2.0 + Vec3::Y * 2.0);
        assert_eq!(polyline_mid(&[p, Vec3::new(f64::NAN, 0.0, 0.0)]), p);
    }

    /// Each kind of pick has its own bit: two kinds on one bit make every input that takes one
    /// take the other too (snap points and sketch lines once shared 8192, so Project's
    /// other-sketch line picked its middle as a vertex of no body).
    #[test]
    fn accept_bits_are_distinct() {
        let bits = [
            PROFILES,
            EDGES,
            FACES,
            PLANAR_FACES,
            BODIES,
            PLANES,
            AXES,
            VERTICES,
            CURVES,
            POINTS,
            FEATURES,
            SKETCH_POINTS,
            ORIGIN,
            SKETCH_LINES,
            EXTERNAL_POINTS,
            CONSTRUCTION_POINTS,
            SNAP_POINTS,
            CURVE_PLACES,
            DIMENSIONS,
            CUT_FACES,
            JOINT_ORIGINS,
            CUT_EDGES,
            CUT_VERTICES,
        ];
        assert!(bits.iter().all(|b| b.count_ones() == 1));
        assert_eq!(bits.iter().fold(0, |all, b| all | b).count_ones() as usize, bits.len());
    }
}
