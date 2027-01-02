//! Tool windows for sketch-space modify commands, on the `dialogs_surface` pattern (#19): one
//! `Mod` enum behind one `Kind::SketchModify` variant, grown by one variant and one arm per
//! command rather than by a new module each time. Scale came first, whose toolbar button
//! reached no tool and no dialog at all, so a press ran `sketch.scale` with no parameters and
//! the engine answered "`factor` must be a positive number". Offset joins it here (upstream
//! issue #162 item 1: "Offset does not create a constraint, the size of the offset seems
//! random"), and it now offers the same One Side, Two Sides and Symmetric directions
//! `solid.extrude` already names. Mirror joins them here, which ran as a bare click flow: entities until a
//! right-click, then one more click for the line, with nothing on screen saying what was
//! picked. Move joins them too, which had no toolbar placement, no tool and no dialog: its only
//! route into the UI was the sketch context menu, and that went through the same
//! empty-parameter fallback and reported an engine error. `Mod::Corner` joins them here,
//! serving `sketch.fillet` and the three `sketch.chamfer.*` commands together, the way
//! `solid.fillet` and `solid.chamfer` already share one window. Before it, a click committed a
//! size guessed at 20 percent of the shorter leg and then opened a bare parameter editor, so
//! the design changed before any number was asked for. `sketch.chamfer.distance_angle` sent a
//! hard-coded 45 degrees and `sketch.chamfer.two_distance` forced its second distance equal to
//! the first, leaving both values unreachable from the UI. The rectangular pattern joins them
//! too, whose click tool sent a hard-coded count of 3 and could reach neither the command's
//! second count nor either spacing, so a user who wanted five instances got three and deleted
//! two. The circular pattern is the same gap and joins this module later.
//!
//! The equation curve (#8352) has no picks: its window is the form for the formulas, the range and
//! the tolerance, and reopens on an existing equation curve to edit them.
//!
//! Rebuild Spline takes one spline and how close or how simple the new one should be, and says how
//! far the curve moves, before OK and after it.
//!
//! The Chamfer Type choice is a row of icon buttons rather than a drop-down: the modes differ
//! in shape, and a picture of each shape names it better than a line of text.

use cad_values::{Vec2, Vec3};
use egui::Pos2;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Continuity;
use solidcraft_engine::sketch::{Coordinates, CurveKind, PatternAlignment, PatternDistance, VariableUnit};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome, Quantity};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{CHAMFER_TYPES, Dialog, Kind};
use crate::selection::{AXES, CURVES, PROFILES, SKETCH_POINTS, SelInput};
use crate::tool_form::{Control, Field};
use crate::tool_modifiers::{Audit, Scope, ToolModifiers};
use crate::viewport::{Hit, Proj};

const SELECT_MANIP: &[Scope] = &[Scope::Selection, Scope::Manipulator, Scope::FeaturePreview];
const SELECT_ONLY: &[Scope] = &[Scope::Selection, Scope::FeaturePreview];

/// Per-tool modifier descriptors owned by this host file.
pub const MODIFIERS: &[ToolModifiers] = &[
    ToolModifiers { tool: "sketch.scale", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.offset", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.mirror", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    // Sketch Move: dialog/manipulator inherit only - no invented Alt-copy.
    ToolModifiers { tool: "sketch.move", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.transform", scopes: SELECT_MANIP, bindings: &[], audit: Audit::VerifiedNoOp },
    // Pattern spacing/count live in the dialog - no viewport modifier chords.
    ToolModifiers { tool: "sketch.pattern.rectangular", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.pattern.circular", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.fillet", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.chamfer.equal_distance", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.chamfer.two_distance", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.chamfer.distance_angle", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    // Formulas only: no picks and no viewport modifier chords.
    ToolModifiers { tool: "sketch.equation_curve", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    // Divide Curve: curves and a count; no viewport modifier chords.
    ToolModifiers { tool: "sketch.point.divide", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
    // Rebuild Spline: one spline and typed values; no viewport modifier chords.
    ToolModifiers { tool: "sketch.spline.rebuild", scopes: SELECT_ONLY, bindings: &[], audit: Audit::VerifiedNoOp },
];

/// The equation curve's two forms: x(t) and y(t), or y = f(x).
pub(crate) const EQUATION_FORMS: [&str; 2] = ["Parametric", "Explicit"];

/// How a sketch fillet meets its lines, as the Corner window's `ctype`: tangent (an arc, the
/// default, not sent) or curvature continuous (`type: curvature`).
pub(crate) const ROUND_TANGENT: usize = 0;
pub(crate) const ROUND_CURVATURE: usize = 1;

/// A curvature-continuous round's lead-in when nothing else is said (`lead_in` left out).
const USUAL_LEAD_IN: &str = "1";

/// The parametric form's coordinates (#35574), in the order of [`EQUATION_COORDINATES`]. On the
/// sketch plane cylindrical coordinates are polar ones, and there are no spherical ones.
const EQUATION_COORDINATE_NAMES: [&str; 3] = ["Cartesian", "Cylindrical", "Spherical"];
const PLANE_COORDINATE_NAMES: [&str; 2] = ["Cartesian", "Polar"];
const EQUATION_COORDINATES: [Coordinates; 3] = [Coordinates::Cartesian, Coordinates::Cylindrical, Coordinates::Spherical];

/// The coordinates the window's `index` stands for.
fn equation_coordinates(index: usize) -> Coordinates {
    EQUATION_COORDINATES.get(index).copied().unwrap_or_default()
}

/// The rows' labels for the three formulas of these coordinates.
fn formula_labels(coordinates: Coordinates) -> [&'static str; 3] {
    match coordinates {
        Coordinates::Cartesian => ["x(t)", "y(t)", "z(t)"],
        Coordinates::Cylindrical => ["rho(t)", "phi(t)", "z(t)"],
        Coordinates::Spherical => ["r(t)", "theta(t)", "phi(t)"],
    }
}

/// The formulas a new curve starts with, for t from 0 to 360: a sine wave, a spiral of one turn,
/// or a line round a ball from its top to its bottom.
fn first_formulas(coordinates: Coordinates) -> [&'static str; 3] {
    match coordinates {
        Coordinates::Cartesian => ["t / 9", "5 * sin(t)", ""],
        Coordinates::Cylindrical => ["t / 9", "t", ""],
        Coordinates::Spherical => ["20", "t / 2", "t"],
    }
}

/// The three chamfer types, drawn as the cut each one makes, in `CHAMFER_TYPES` order.
const CHAMFER_TYPE_ICONS: [&str; 3] = ["sketch_chamfer_equal", "sketch_chamfer_two", "sketch_chamfer_angle"];

/// The engine's own cap on the copies one sketch pattern may make.
const MAX_COPIES: f64 = 500.0;
/// The engine's own cap on the pieces Divide Curve cuts one curve into.
const DIVIDE_MAX: i64 = 500;
/// The tolerance a new Rebuild Spline window starts with (mm): the Equation Curve window's.
const REBUILD_TOLERANCE: &str = "0.01";
/// The numbers of control points `sketch.spline.rebuild` takes.
const REBUILD_POINTS: std::ops::RangeInclusive<f64> = 2.0..=500.0;
/// Rebuild Spline's Degree choices: the spline's own (no degree is sent), then the degree itself.
const REBUILD_DEGREES: [&str; 10] = ["ui.rebuild_spline_own_degree", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
const REBUILD_COMMAND: &str = "sketch.spline.rebuild";
/// Rebuild Spline with neither a tolerance nor a number of points: what to type, not a failure.
const REBUILD_NEEDS_A_VALUE: &str = "Type a tolerance, a number of points, or both";

/// The engine's own cap on the offsets `sketch.offset` stacks one behind the other.
const MAX_OFFSET_INSTANCES: i64 = 100;

/// The offset directions, in the words and the order `solid.extrude` already uses for them.
/// One Side offsets the way the distance points. Two Sides adds an independent distance the
/// other way. Symmetric applies the one distance each way.
pub(crate) const OFFSET_MODES: [&str; 3] = ["One Side", "Two Sides", "Symmetric"];
const OFFSET_MODE_ICONS: [&str; 3] = ["offset_one_side", "offset_two_sides", "offset_symmetric"];
/// What closes the ends of an open offset (#14925), in the order of [`OFFSET_END_SHAPES`].
const OFFSET_ENDS: [&str; 3] = ["Open", "Line", "Arc"];
/// `sketch.offset`'s `ends` for each of [`OFFSET_ENDS`]; open is what it does when left out.
const OFFSET_END_SHAPES: [Option<&str>; 3] = [None, Some("line"), Some("arc")];
/// Index of Two Sides in [`OFFSET_MODES`] (the mode with a second distance).
const TWO_SIDES: usize = 1;
/// Index of Symmetric in [`OFFSET_MODES`].
const SYMMETRIC: usize = 2;

/// Whether an offset mode index is Symmetric (which hides Flip and offsets both ways).
pub(crate) fn offset_symmetric(mode: usize) -> bool {
    mode == SYMMETRIC
}

/// Whether an offset mode index is Two Sides (Distance and an independent Distance 2).
pub(crate) fn offset_two_sides(mode: usize) -> bool {
    mode == TWO_SIDES
}

/// A sketch modify tool window's values.
#[derive(Clone, Debug, PartialEq)]
pub enum Mod {
    /// `sketch.scale`: the factor the picked entities scale by. The base point is the second
    /// input; with none picked the command scales about the sketch origin, as its own default
    /// already does.
    Scale { factor: String },
    /// `sketch.offset`: the curves to offset, the distance typed and whether the connected
    /// chain follows. A positive distance is left of the chain, as the command defines it;
    /// `flip` reverses whatever sign the field holds. `mode` indexes [`OFFSET_MODES`], and
    /// `distance2` is the other side's distance that Two Sides asks for. `instances` is how many
    /// offsets stand one behind the other, each the same distance again from the one before it:
    /// one, the offset by itself, by default.
    Offset { distance: String, distance2: String, instances: String, mode: usize, chain: bool, flip: bool, free_ends: bool, ends: usize },
    /// `sketch.mirror`: the entities and the line they reflect in. The command has no number of
    /// its own, so the window's whole job is to show what is picked and let a pick be changed
    /// before anything is committed.
    Mirror,
    /// `sketch.move`: how far the picked entities move along the sketch's own axes, how far they
    /// turn about the centre, and whether the originals stay behind. The command already
    /// carries the copy flag, so the Create Copy row needs no engine change. In a 3D sketch
    /// (`three_d`, taken when the window opens) `z` moves them off the plane along its normal.
    Move { x: String, y: String, z: String, angle: String, copy: bool, three_d: bool },
    /// `sketch.transform`: the picked entities scaled, turned and moved as one, about the picked
    /// Center point or else the middle of their box. `x` and `y` move that point, `factor` scales
    /// and `angle` turns about it.
    /// `frame` is the box (middle and size in the sketch, kept up to date from the picks by
    /// `sketch_transform_ui`) the window's size rows and the handles work on.
    Transform { x: String, y: String, factor: String, angle: String, frame: Option<([f64; 2], [f64; 2])> },
    /// `sketch.pattern.rectangular`: how many instances along the picked direction and how far
    /// apart, then the same along a second picked direction (perpendicular by default).
    /// Each direction's distance type says which of its Quantity, Spacing, Extent and Spacing
    /// List it is set by, as a solid Rectangular Pattern's does (#23878); the values a type
    /// doesn't use stay in the window, so switching back finds them.
    PatternRect {
        count: String,
        spacing: String,
        count2: String,
        spacing2: String,
        alignment: PatternAlignment,
        alignment2: PatternAlignment,
        reversed: bool,
        reversed2: bool,
        distance: PatternDistance,
        distance2: PatternDistance,
        extent: String,
        extent2: String,
        /// The spacing list as typed, its gaps separated by semicolons.
        list: String,
        list2: String,
        copy_at_end: bool,
        copy_at_end2: bool,
    },
    /// `sketch.pattern.circular`: how many instances around the picked centre, and the total
    /// angle they span.
    PatternCirc { count: String, angle: String, alignment: PatternAlignment, reversed: bool },
    /// `sketch.fillet` and the three `sketch.chamfer.*` commands. `chamfer` chooses between a
    /// fillet and a chamfer and never changes while the window is open; `ctype` chooses which
    /// of the three chamfer commands runs (0 equal distance, 1 two distances, 2 distance and
    /// angle). `size` is the radius or the first distance, `distance2` the second distance and
    /// `angle` the angle from the first line. `flip` names the two lines in the other order, so
    /// the first distance lands on the other leg of the corner. For a fillet of two parallel
    /// lines, `flip` joins them at the other end (the half circle's side), and `ctype` is the
    /// round's continuity, [`ROUND_TANGENT`] or [`ROUND_CURVATURE`]; `lead_in` is how long the
    /// lead-in of a curvature-continuous one is.
    Corner { chamfer: bool, ctype: usize, size: String, distance2: String, angle: String, flip: bool, lead_in: String },
    /// `sketch.equation_curve` (or `.edit` on the curve the window's `curve` extra names): the
    /// form (an index into [`EQUATION_FORMS`]), the parametric form's `coordinates` (an index into
    /// [`EQUATION_COORDINATES`], which says what `x`, `y` and `z` give), x(t) and y(t) (or y(x)), z(t), the variable's
    /// range and how far the curve may stray from the formulas. `three_d` is the 3D Sketch
    /// option of the sketch being edited: only then is z(t) offered, and a formula there makes
    /// the curve a 3D one (#12662). `radians_trig` keeps an older curve's radians convention.
    Equation {
        form: usize,
        coordinates: usize,
        x: String,
        y: String,
        explicit_y: String,
        explicit_range: [String; 2],
        explicit_range_unit: bool,
        z: String,
        start: String,
        end: String,
        tolerance: String,
        range_unit: bool,
        radians_trig: bool,
        /// The unit a curve brought from another design reads its plain numbers in, or empty.
        units: String,
        three_d: bool,
    },
    /// `sketch.point.divide` (#8969): the curves picked are each divided into `count` pieces of equal
    /// length by points held at their shares of it.
    Divide { count: String },
    /// `sketch.spline.rebuild` (#34065): the picked spline is replaced by a control point spline.
    /// `tolerance` is how far it may be from the old one and `points` the most control points it
    /// may have, or how many it has when no tolerance is typed. Either may be empty, not both.
    /// `degree` is an index into [`REBUILD_DEGREES`].
    RebuildSpline { tolerance: String, points: String, degree: usize },
    /// `sketch.group.make`, or `sketch.group.properties` on the group the window's `group` extra names
    /// (`editing`): the group's name and whether its scale is free. The Curves input holds its
    /// members; Make Group also takes an optional Origin point.
    Group { name: String, free: bool, show: bool, editing: bool },
}

impl Mod {
    pub fn previews(&self) -> bool {
        matches!(
            self,
            Self::Mirror
                | Self::Move { .. }
                | Self::Scale { .. }
                | Self::PatternRect { .. }
                | Self::PatternCirc { .. }
                | Self::Offset { .. }
                | Self::Corner { .. }
                | Self::Divide { .. }
                | Self::RebuildSpline { .. }
        )
    }

    /// The length a rectangular pattern's second drag arrow sets (#2462): what
    /// [`Mod::primary`] gives for the first direction, for the second.
    pub fn pattern_length2(&mut self) -> Option<&mut String> {
        match self {
            Mod::PatternRect { distance2: PatternDistance::CountExtent, extent2, .. } => Some(extent2),
            Mod::PatternRect { distance2: PatternDistance::CountList, .. } => None,
            Mod::PatternRect { spacing2, .. } => Some(spacing2),
            _ => None,
        }
    }

    /// Whether a rectangular pattern's drag arrow may go below zero: a spacing does, reversing
    /// the direction (#5497); an extent is a length the command wants above zero.
    pub fn pattern_arrow_signed(&self, second: bool) -> bool {
        match self {
            Mod::PatternRect { distance, distance2, .. } => !(if second { distance2 } else { distance }).uses_extent(),
            _ => true,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Mod::Scale { .. } => "SKETCH SCALE",
            Mod::Offset { .. } => "OFFSET",
            Mod::Mirror => "MIRROR",
            Mod::Move { .. } => "MOVE/COPY",
            Mod::Transform { .. } => "TRANSFORM",
            Mod::PatternRect { .. } => "RECTANGULAR PATTERN",
            Mod::PatternCirc { .. } => "CIRCULAR PATTERN",
            Mod::Corner { chamfer: false, .. } => "FILLET",
            Mod::Corner { .. } => "CHAMFER",
            Mod::Equation { .. } => "EQUATION CURVE",
            Mod::Divide { .. } => "DIVIDE CURVE",
            Mod::RebuildSpline { .. } => "REBUILD SPLINE",
            Mod::Group { editing: false, .. } => "MAKE GROUP",
            Mod::Group { .. } => "GROUP PROPERTIES",
        }
    }

    /// The value on the canvas. A move shows its `move_field` (see
    /// [`crate::dialogs_move::value_field`]).
    pub fn primary(&mut self, move_field: usize) -> Option<(&'static str, ValueKind, &mut String)> {
        match self {
            Mod::Scale { factor } => Some(("Factor", ValueKind::Unitless, factor)),
            Mod::Offset { distance, .. } => Some(("Distance", ValueKind::Length, distance)),
            Mod::Move { x, y, z, angle, .. } => Some(match move_field {
                1 => ("Y Distance", ValueKind::Length, y),
                2 => ("Z Distance", ValueKind::Length, z),
                5 => ("Angle", ValueKind::Angle, angle),
                _ => ("X Distance", ValueKind::Length, x),
            }),
            // The handles in the viewport are its manipulator; the window has the numbers.
            Mod::Transform { .. } => None,
            Mod::Mirror => None,
            // The length the first direction's distance type shows: its Extent when that alone
            // sets the gaps, else its Spacing. A spacing list has no one length to drag.
            Mod::PatternRect { distance: PatternDistance::CountExtent, extent, .. } => Some(("ui.pattern_extent", ValueKind::Length, extent)),
            Mod::PatternRect { distance: PatternDistance::CountList, .. } => None,
            Mod::PatternRect { spacing, .. } => Some(("Spacing", ValueKind::Length, spacing)),
            Mod::PatternCirc { angle, .. } => Some(("Angle", ValueKind::Angle, angle)),
            Mod::Corner { chamfer: false, size, .. } => Some(("Radius", ValueKind::Length, size)),
            Mod::Corner { size, .. } => Some(("Distance", ValueKind::Length, size)),
            Mod::Equation { .. } | Mod::Divide { .. } | Mod::RebuildSpline { .. } | Mod::Group { .. } => None,
        }
    }
}

fn inputs(k: &Mod) -> Vec<SelInput> {
    match k {
        Mod::Scale { .. } => {
            vec![SelInput::new("Entities", CURVES | SKETCH_POINTS | PROFILES, true), SelInput::new("Base point", SKETCH_POINTS, false)]
        }
        Mod::Offset { .. } => vec![SelInput::new("Curves", CURVES, true)],
        // AXES is the mask that takes a straight sketch curve (`selection::SelInput::accepts`).
        Mod::Mirror => vec![SelInput::new("Entities", CURVES | SKETCH_POINTS | PROFILES, true), SelInput::new("Mirror line", AXES, false)],
        // From and To (#21235): with both picked, the entities move by To - From (Point to Point).
        // Several To points make a copy at each (#36933), as Move/Copy of bodies does.
        Mod::Move { .. } => vec![
            SelInput::new("Entities", CURVES | SKETCH_POINTS | PROFILES, true),
            SelInput::new("Center", SKETCH_POINTS, false),
            SelInput::new("From", SKETCH_POINTS, false),
            SelInput::new("To", SKETCH_POINTS, true),
        ],
        // Center: the point Scale and Angle work about (#11718); empty, the middle of the picks' box.
        Mod::Transform { .. } => {
            vec![SelInput::new("Entities", CURVES | SKETCH_POINTS | PROFILES, true), SelInput::new("Center", SKETCH_POINTS, false)]
        }
        // The direction is optional: `sketch.pattern.rectangular` documents sketch x as its
        // default, the way the engine reads it.
        Mod::PatternRect { .. } => vec![
            SelInput::new("Entities", CURVES | SKETCH_POINTS | PROFILES, true),
            SelInput { accept: AXES, ..SelInput::direction("Direction") },
            SelInput { accept: AXES, ..SelInput::direction("Direction 2") },
        ],
        // The centre is required: `sketch.pattern.circular` has no default for it.
        Mod::PatternCirc { .. } => {
            vec![SelInput::new("Entities", CURVES | SKETCH_POINTS | PROFILES, true), SelInput::new("Center", SKETCH_POINTS, false)]
        }
        // A fillet rounds any number of corners to one radius, and a chamfer cuts any number
        // alike (`points`). Two lines name the corner between them where more lines meet at its
        // point (#1824), for both.
        Mod::Corner { .. } => vec![SelInput::new("Corners", SKETCH_POINTS | CURVES, true)],
        Mod::Equation { .. } => Vec::new(),
        Mod::Divide { .. } => vec![SelInput::new("Curves", CURVES, true)],
        Mod::Group { editing: true, .. } => vec![SelInput::new("Curves", CURVES | PROFILES, true)],
        Mod::RebuildSpline { .. } => vec![SelInput::new("ui.spline", CURVES, false)],
        // The origin is optional: without it the group's origin goes at its curves' box centre.
        Mod::Group { .. } => vec![SelInput::new("Curves", CURVES | PROFILES, true), SelInput::new("ui.group_origin", SKETCH_POINTS, false)],
    }
}

/// The dialog for a sketch modify command.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let corner = |chamfer: bool, ctype: usize| Mod::Corner {
        chamfer,
        ctype,
        size: crate::dialogs::length_default(&app.session, "2"),
        distance2: crate::dialogs::length_default(&app.session, "2"),
        angle: "45 deg".into(),
        flip: false,
        lead_in: USUAL_LEAD_IN.into(),
    };
    let k = match id {
        "sketch.scale" => Mod::Scale { factor: "2".into() },
        "sketch.offset" => Mod::Offset {
            distance: crate::dialogs::length_default(&app.session, "2"),
            distance2: crate::dialogs::length_default(&app.session, "2"),
            instances: "1".into(),
            mode: 0,
            chain: true,
            flip: false,
            free_ends: false,
            ends: 0,
        },
        "sketch.mirror" => Mod::Mirror,
        "sketch.transform" => Mod::Transform {
            x: crate::dialogs::length_default(&app.session, "0"),
            y: crate::dialogs::length_default(&app.session, "0"),
            factor: "1".into(),
            angle: "0 deg".into(),
            frame: None,
        },
        "sketch.move" => Mod::Move {
            x: crate::dialogs::length_default(&app.session, "0"),
            y: crate::dialogs::length_default(&app.session, "0"),
            z: crate::dialogs::length_default(&app.session, "0"),
            angle: "0 deg".into(),
            copy: false,
            three_d: crate::sketch3d::active(app),
        },
        "sketch.pattern.rectangular" => Mod::PatternRect {
            count: "3".into(),
            spacing: crate::dialogs::length_default(&app.session, "20"),
            count2: "1".into(),
            spacing2: crate::dialogs::length_default(&app.session, "20"),
            alignment: PatternAlignment::Right,
            alignment2: PatternAlignment::Right,
            reversed: false,
            reversed2: false,
            distance: PatternDistance::default(),
            distance2: PatternDistance::default(),
            extent: crate::dialogs::length_default(&app.session, "40"),
            extent2: crate::dialogs::length_default(&app.session, "40"),
            list: String::new(),
            list2: String::new(),
            copy_at_end: false,
            copy_at_end2: false,
        },
        "sketch.pattern.circular" => {
            Mod::PatternCirc { count: "6".into(), angle: "360 deg".into(), alignment: PatternAlignment::Right, reversed: false }
        }
        "sketch.fillet" => corner(false, 0),
        "sketch.chamfer.equal_distance" => corner(true, 0),
        "sketch.chamfer.two_distance" => corner(true, 1),
        "sketch.chamfer.distance_angle" => corner(true, 2),
        // A sine wave to start from: one period, 40 wide and 10 high in the design's unit.
        "sketch.equation_curve" => Mod::Equation {
            form: 0,
            coordinates: 0,
            x: "t / 9".into(),
            y: "5 * sin(t)".into(),
            explicit_y: "5 * sin(x)".into(),
            explicit_range: ["0".into(), "360".into()],
            explicit_range_unit: false,
            z: String::new(),
            start: "0".into(),
            end: "360".into(),
            tolerance: "0.01 mm".into(),
            range_unit: false,
            radians_trig: false,
            units: String::new(),
            three_d: sketch_is_3d(app),
        },
        "sketch.point.divide" => Mod::Divide { count: "4".into() },
        // 0.01 mm is a real size: an inch design starts with about as much, not with 0.01 in.
        "sketch.spline.rebuild" => {
            Mod::RebuildSpline { tolerance: crate::length_input::default(&app.session.doc, REBUILD_TOLERANCE), points: String::new(), degree: 0 }
        }
        "sketch.group.make" => Mod::Group { name: String::new(), free: false, show: false, editing: false },
        _ => return None,
    };
    let i = inputs(&k);
    Some((Kind::SketchModify(k), i))
}

/// Move/Copy Sketch Entities opened in a 3D sketch takes the drawn 3D points selected before it
/// in Entities, as a click in it picks them (`<wire>@<index>`), so its triad sits on them
/// (#29821). A drawn point clicked with no tool is the 3D sketch's own selection, not the app's,
/// and one selected as `<sketch>:<wire>:<index>` (Select 3D Curve Points) is left out of the
/// other windows. Like that click, only while Create Copy is off.
pub(crate) fn take_drawn_points(app: &SolveApp, d: &mut Dialog, preselection: &[Sel]) {
    if !matches!(d.kind, Kind::SketchModify(Mod::Move { three_d: true, copy: false, .. })) {
        return;
    }
    let Some(sid) = app.session.active_sketch else { return };
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sid) else { return };
    let drawn = |wire: &str, index: usize| {
        ss.sketch
            .wires
            .iter()
            .any(|w| w.id == wire && w.ink_diameter.is_none() && index < w.fit.len())
            .then(|| Sel::SketchPoint { id: format!("{wire}@{index}") })
    };
    let mut picks: Vec<Sel> = preselection
        .iter()
        .filter_map(|sel| {
            let Sel::SketchPoint { id } = sel else { return None };
            let (sketch, point) = id.split_once(':')?;
            let (wire, index) = point.rsplit_once(':')?;
            (sketch.parse::<u64>().ok()? == sid).then(|| drawn(wire, index.parse().ok()?)).flatten()
        })
        .collect();
    picks.extend(crate::sketch3d::selected(app).and_then(|(wire, index, _)| drawn(&wire, index)));
    let Some(input) = d.inputs.first_mut() else { return };
    for pick in picks {
        if !input.items.contains(&pick) {
            input.items.push(pick);
        }
    }
}

/// Reopen the equation curve window on curve `id` of the sketch being edited, with its formulas.
/// OK runs `sketch.equation_curve.edit` on it.
pub fn edit_equation(app: &mut SolveApp, id: &str) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(eq) = state.sketch(sid).and_then(|s| s.sketch.equation_of(id)).cloned() else { return false };
    let three_d = state.sketch(sid).is_some_and(|s| s.sketch.view.three_d);
    let kind = Mod::Equation {
        form: usize::from(eq.x.is_none()),
        coordinates: EQUATION_COORDINATES.iter().position(|c| *c == eq.coordinates).unwrap_or_default(),
        x: eq.x.clone().unwrap_or_else(|| "t".into()),
        y: if eq.x.is_some() { eq.y.clone() } else { "5 * sin(t)".into() },
        explicit_y: if eq.x.is_none() { eq.y } else { "5 * sin(x)".into() },
        explicit_range: if eq.x.is_none() { [eq.start.clone(), eq.end.clone()] } else { ["0".into(), "360".into()] },
        explicit_range_unit: eq.x.is_none() && eq.variable_unit == VariableUnit::Range,
        start: if eq.x.is_some() { eq.start } else { "0".into() },
        end: if eq.x.is_some() { eq.end } else { "360".into() },
        z: eq.z.unwrap_or_default(),
        tolerance: format!("{} mm", eq.tolerance),
        range_unit: eq.x.is_some() && eq.variable_unit == VariableUnit::Range,
        radians_trig: eq.radians_trig,
        units: eq.units.unwrap_or_default(),
        three_d,
    };
    let mut dialog = Dialog::new(Kind::SketchModify(kind), Vec::new());
    dialog.extra.insert("curve".into(), json!(id));
    app.tool = None;
    app.dialog = Some(dialog);
    true
}

/// Whether the sketch being edited has its 3D Sketch option on, so an equation curve may leave
/// the plane (#12662).
pub(crate) fn sketch_is_3d(app: &SolveApp) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    crate::open_meshing::session_world(&app.session).sketch(sid).is_some_and(|s| s.sketch.view.three_d)
}

/// Merge Lines (#20317): the selected lines become one. It has no picks of its own: with fewer
/// than two lines selected, the status bar says what to select.
pub fn merge_selected_lines(app: &mut SolveApp) {
    let curves: Vec<String> = app
        .session
        .selection
        .iter()
        .filter(|s| !from_other_sketch(&app.session, s))
        .filter_map(|s| if let Sel::SketchCurve { id, .. } = s { Some(id.clone()) } else { None })
        .collect();
    if curves.len() < 2 {
        let hint = tr!(app, "ui.merge_lines_pick").to_owned();
        app.set_status(hint, false);
        return;
    }
    if let Err(e) = app.run("sketch.merge_lines", json!({ "curves": curves })) {
        app.set_status(e, true);
    }
}

/// The equation curve the selection is, when it is one curve that has formulas.
pub(crate) fn selected_equation(app: &SolveApp) -> Option<String> {
    let [sel @ Sel::SketchCurve { id, .. }] = app.session.selection.as_slice() else { return None };
    if from_other_sketch(&app.session, sel) {
        return None;
    }
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    state.sketch(sid)?.sketch.equation_of(id).map(|e| e.curve.clone())
}

/// What a click on `hit` picks in a sketch modify window: what the active input takes
/// ([`candidate`]), else what the Entities list takes ([`entities_candidate`]).
pub(crate) fn pick_candidate(d: &Dialog, session: &solidcraft_engine::Session, hit: &Hit) -> Option<Sel> {
    candidate(d, session, hit).or_else(|| entities_candidate(d, session, hit))
}

/// The selection a hit adds to the Entities list although another input is active: the commands
/// whose first input is that shared list (Mirror, Move/Copy, Scale, Transform, the patterns) take
/// a curve, point or region the active input refuses there, so one clicked after the window
/// automatically moved on to the mirror line, centre or direction joins the others instead of
/// being dropped without a word (#11700). Once the user explicitly activates that input
/// (`d.awaiting_pick`), clicks stay with it instead of adding to Entities (#25647).
pub(crate) fn entities_candidate(d: &Dialog, session: &solidcraft_engine::Session, hit: &Hit) -> Option<Sel> {
    let active = session.active_sketch?;
    let shared = matches!(
        &d.kind,
        Kind::SketchModify(
            Mod::Scale { .. } | Mod::Mirror | Mod::Move { .. } | Mod::Transform { .. } | Mod::PatternRect { .. } | Mod::PatternCirc { .. }
        )
    );
    if !shared || d.active == 0 || d.awaiting_pick {
        return None;
    }
    if let Hit::SketchCurve { sketch, .. } | Hit::SketchPoint { sketch, .. } | Hit::Profile { sketch, .. } = hit
        && *sketch != active
    {
        return None;
    }
    d.inputs.first().filter(|input| input.multi)?.accepts(hit, Some(active), |_, _| false)
}

/// Whether a click on `hit` goes to the Entities list rather than the active input (see
/// [`entities_candidate`]).
pub(crate) fn picks_entity(d: &Dialog, session: &solidcraft_engine::Session, hit: &Hit) -> bool {
    candidate(d, session, hit).is_none() && entities_candidate(d, session, hit).is_some()
}

/// What the active input of a sketch modify window takes. Sketch modify inputs accept only the
/// sketch being edited. Origin axes remain valid rectangular-pattern directions, while Hole
/// continues using its separate POINTS mask.
pub fn candidate(d: &Dialog, session: &solidcraft_engine::Session, hit: &Hit) -> Option<Sel> {
    let active = session.active_sketch?;
    match hit {
        Hit::SketchCurve { sketch, .. } | Hit::SketchPoint { sketch, .. } | Hit::Profile { sketch, .. } if *sketch != active => None,
        Hit::SketchCurve { id, .. } if matches!(d.kind, Kind::SketchModify(Mod::Corner { .. })) => {
            let state = crate::open_meshing::session_world(session);
            let sk = &state.sketch(active)?.sketch;
            // Fillet rounds the corner of two drawn 3D lines (#21319); it takes no other 3D
            // curve, and Chamfer takes none.
            let line_3d = matches!(d.kind, Kind::SketchModify(Mod::Corner { chamfer: false, .. })) && sk.is_drawn_line(id);
            if !line_3d {
                if sk.is_spatial_corner_curve(id) {
                    return None;
                }
                sk.curve_index(id)?;
            }
            d.active_input()?.accepts(hit, Some(active), |_, _| false)
        }
        // Rebuild Spline takes splines only: another curve neither highlights nor picks.
        Hit::SketchCurve { id, .. } if matches!(d.kind, Kind::SketchModify(Mod::RebuildSpline { .. })) && !is_spline(session, id) => None,
        // Once the picked curves close a shape, Offset takes no curve that meets it at a corner:
        // such a curve neither highlights nor picks. A picked curve still does, so clicking it
        // opens the shape again, and so does a curve of a shape apart from the closed one.
        Hit::SketchCurve { id, .. } if matches!(d.kind, Kind::SketchModify(Mod::Offset { .. })) => {
            let follow = matches!(d.kind, Kind::SketchModify(Mod::Offset { chain: true, .. }));
            let state = crate::open_meshing::session_world(session);
            if solidcraft_engine::cmd::offset_leaves_out(&state.sketch(active)?.sketch, &curve_ids(session, &d.inputs, 0), id, follow) {
                return None;
            }
            d.active_input()?.accepts(hit, Some(active), |_, _| false)
        }
        _ => d.active_input()?.accepts(hit, Some(active), |_, _| false),
    }
}

/// Whether `id` is a spline of the sketch being edited.
fn is_spline(session: &solidcraft_engine::Session, id: &str) -> bool {
    let state = crate::open_meshing::session_world(session);
    let Some(sk) = session.active_sketch.and_then(|active| state.sketch(active)).map(|ss| &ss.sketch) else { return false };
    sk.curve_index(id).and_then(|i| sk.curves.get(i)).is_some_and(|c| matches!(c.kind, CurveKind::Spline { .. }))
}

/// Whether a sketch modify window leaves `sel` out of its inputs, however it was selected (before
/// the window opened, by a box, from a list): an item of another sketch, or a curve Rebuild
/// Spline cannot rebuild.
pub(crate) fn leaves_out(session: &solidcraft_engine::Session, k: &Mod, sel: &Sel) -> bool {
    let not_a_spline = matches!(k, Mod::RebuildSpline { .. }) && matches!(sel, Sel::SketchCurve { id, .. } if !is_spline(session, id));
    not_a_spline || from_other_sketch(session, sel)
}

/// Reopen the same pattern window with its stored parameters. OK reaches the same engine
/// command with the pattern id, so previews and programmatic edits share the implementation.
pub fn edit_pattern(app: &mut SolveApp, id: &str) -> bool {
    use solidcraft_engine::sketch::SketchPatternKind;
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(sk) = state.sketch(sid).map(|s| &s.sketch) else { return false };
    if sk.is_closed_group_pattern(id) {
        return false;
    }
    let Some(pattern) = sk.patterns.iter().find(|p| p.id == id) else { return false };
    let input = |key: &str, fallback: String| pattern.expressions.get(key).cloned().unwrap_or(fallback);
    // A length saved without a unit is in mm: in another design it shows it, so OK keeps its size.
    let kept = |text: &str| app.session.kept_length_text(text, "mm");
    let gaps = |list: &[String]| list.iter().map(|gap| kept(gap)).collect::<Vec<_>>().join("; ");
    let spacing_text = |second: bool, key: &str, value: f64| {
        sk.constraints
            .iter()
            .find_map(|c| match &c.kind {
                solidcraft_engine::sketch::ConstraintKind::PatternSpacing { pattern: p, second: s, .. } if *p == pattern.id && *s == second => Some(
                    c.param
                        .as_deref()
                        .and_then(|p| app.session.doc.param(p))
                        .map(|p| app.session.kept_length_text(&p.expr, &p.unit))
                        .unwrap_or_else(|| app.session.doc.design_length(value).1),
                ),
                _ => None,
            })
            .unwrap_or_else(|| kept(&input(key, format!("{value} mm"))))
    };
    let kind = match &pattern.kind {
        SketchPatternKind::Circular { count, angle, alignment, reversed, .. } => Mod::PatternCirc {
            count: pattern.count_expression.clone().unwrap_or_else(|| input("count", count.to_string())),
            angle: input("angle", format!("{angle} deg")),
            alignment: if *alignment == PatternAlignment::Left { PatternAlignment::Right } else { *alignment },
            reversed: *reversed ^ (*alignment == PatternAlignment::Left),
        },
        SketchPatternKind::Rectangular { count, spacing, count2, spacing2, alignment, alignment2, reversed, reversed2, row, row2, .. } => {
            Mod::PatternRect {
                distance: row.distance,
                distance2: row2.distance,
                extent: row.extent.as_deref().map(kept).unwrap_or_else(|| crate::dialogs::length_default(&app.session, "40")),
                extent2: row2.extent.as_deref().map(kept).unwrap_or_else(|| crate::dialogs::length_default(&app.session, "40")),
                list: gaps(&row.spacing_list),
                list2: gaps(&row2.spacing_list),
                copy_at_end: row.copy_at_end,
                copy_at_end2: row2.copy_at_end,
                count: input("count", count.to_string()),
                spacing: spacing_text(false, "spacing", *spacing),
                count2: input("count2", count2.to_string()),
                spacing2: spacing_text(true, "spacing2", *spacing2),
                alignment: if *alignment == PatternAlignment::Left { PatternAlignment::Right } else { *alignment },
                alignment2: if *alignment2 == PatternAlignment::Left { PatternAlignment::Right } else { *alignment2 },
                reversed: *reversed ^ (*alignment == PatternAlignment::Left),
                reversed2: *reversed2 ^ (*alignment2 == PatternAlignment::Left),
            }
        }
    };
    let mut dialog = Dialog::new(Kind::SketchModify(kind.clone()), inputs(&kind));
    if let Some(input) = dialog.inputs.first_mut() {
        input.items =
            pattern
                .entities
                .iter()
                .map(|id| {
                    if sk.curve_index(id).is_some() { Sel::SketchCurve { id: id.clone(), sketch: None } } else { Sel::SketchPoint { id: id.clone() } }
                })
                .collect();
    }
    match &pattern.kind {
        SketchPatternKind::Circular { center, .. } => {
            if let Some(input) = dialog.inputs.get_mut(1) {
                input.items = vec![Sel::SketchPoint { id: center.clone() }];
            }
        }
        SketchPatternKind::Rectangular { dir, dir2, direction, direction2, .. } => {
            dialog.extra.insert("dir".into(), json!(dir));
            dialog.extra.insert("dir2".into(), json!(dir2));
            for (index, id) in [(1, direction), (2, direction2)] {
                if let Some(id) = id
                    && let Some(input) = dialog.inputs.get_mut(index)
                {
                    input.items = vec![Sel::SketchCurve { id: id.clone(), sketch: None }];
                }
            }
        }
    }
    dialog.extra.insert("pattern".into(), json!(id));
    app.tool = None;
    app.dialog = Some(dialog);
    true
}

/// The member curve ids of group `id` in the sketch being edited.
fn group_members(app: &SolveApp, id: &str) -> Option<Vec<String>> {
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(app.session.active_sketch?)?.sketch;
    sk.groups.iter().find(|b| b.id == id).map(|b| b.curves.clone())
}

/// Open Group Properties on group `id` of the sketch being edited, with its name, scale and members.
/// OK runs `sketch.group.properties` on it.
pub fn edit_group(app: &mut SolveApp, id: &str) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(sk) = state.sketch(sid).map(|s| &s.sketch) else { return false };
    let Some(group) = sk.groups.iter().find(|b| b.id == id) else { return false };
    // An open group is changed in place; Group Properties waits for Close Group. A pattern copy
    // group is driven by its original group.
    if group.is_open() || sk.pattern_copy_group(id).is_some() {
        return true;
    }
    let kind = Mod::Group {
        name: group.name.clone().unwrap_or_default(),
        free: group.scale == solidcraft_engine::sketch::GroupScale::Free,
        show: group.show_held,
        editing: true,
    };
    let members = group.curves.iter().map(|c| Sel::SketchCurve { id: c.clone(), sketch: None }).collect();
    let mut dialog = Dialog::new(Kind::SketchModify(kind.clone()), inputs(&kind));
    if let Some(input) = dialog.inputs.first_mut() {
        input.items = members;
    }
    dialog.extra.insert("group".into(), json!(id));
    dialog.extra.insert("members".into(), json!(group.curves));
    app.tool = None;
    app.dialog = Some(dialog);
    true
}

pub fn double_click_pattern(app: &mut SolveApp, pos: Pos2) -> bool {
    let Some(glyph) = crate::sketch_tools::glyph_at(pos) else { return false };
    let Some(sid) = app.session.active_sketch else { return false };
    let id = crate::open_meshing::session_world(&app.session).sketch(sid).and_then(|ss| {
        ss.sketch
            .patterns
            .iter()
            .find(|p| !ss.sketch.is_closed_group_pattern(&p.id) && p.instances.iter().any(|i| i.constraints.contains(&glyph)))
            .map(|p| p.id.clone())
    });
    id.is_some_and(|id| edit_pattern(app, &id))
}

/// Double-click a sketch curve to add its whole connected chain to the shared Entities input of
/// Mirror, Move/Copy, Scale and the two patterns, as a profile click adds a whole closed region
/// (#8390). The single-curve pick of the double-click's two clicks cancels itself out (each click
/// toggles the same curve), so the chain toggle lands on the state before the double-click.
pub fn double_click_entities(app: &mut SolveApp) -> bool {
    // As for single picks and marquees, hold the submitted inputs until OK finishes.
    if app.applying.is_some() {
        return false;
    }
    let Some(Hit::SketchCurve { sketch, id, .. }) = app.viewport.hover.clone() else {
        return false;
    };
    let Some(dialog) = app.dialog.as_mut() else {
        return false;
    };
    // A path, rail or open section can come from a finished sketch. The two clicks
    // cancel each other, leaving the whole chain to toggle as one pick.
    if dialog.accepts_sketch_path() {
        if app.viewport.hover.as_ref().and_then(|hit| dialog.candidate_on(&app.session, hit, None)).is_none() {
            return false;
        }
        let Some(input) = dialog.inputs.get_mut(dialog.active) else { return false };
        // Group only eligible curves by their solved endpoints. A construction line must
        // never bridge two paths, even if the sketch editor would chain through it.
        let mut curves = crate::dialogs::sketch_path_curves(&app.session, sketch);
        curves.retain(|s| !input.rejects(s));
        let Ok(groups) = crate::dialogs_surface::grouped(&app.session, &curves) else { return false };
        let Some((_, indices)) =
            groups.into_iter().find(|(chain, _)| matches!(chain, crate::dialogs_surface::Chain::Sketch { ids, .. } if ids.contains(&id)))
        else {
            return false;
        };
        input.toggle(indices.into_iter().filter_map(|i| curves.get(i)).cloned().collect());
        return true;
    }
    // Project takes the curves of the other sketches, never the one being edited: the chain
    // joined to the curve goes into Geometry as one toggle, as for the Entities inputs below.
    if matches!(dialog.kind, Kind::SketchProject { .. }) {
        if app.session.active_sketch == Some(sketch) || dialog.active != 0 {
            return false;
        }
        let Ok(v) = app.session.execute("sketch.chain", &json!({ "sketch": sketch, "curve": id })) else {
            return false;
        };
        let Some(input) = dialog.inputs.get_mut(0) else {
            return false;
        };
        let items: Vec<Sel> = v["curves"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str())
            .map(|id| Sel::ExternalSketchCurve { sketch, id: id.to_string() })
            .filter(|s| !input.rejects(s))
            .collect();
        if items.is_empty() {
            return false;
        }
        input.toggle(items);
        return true;
    }
    if app.session.active_sketch != Some(sketch) {
        return false;
    }
    // Only the commands whose first input is the shared Entities list take a chain here; Offset
    // has its own Chain option, and the corner tools take one corner at a time.
    let entities = matches!(
        &dialog.kind,
        Kind::SketchModify(
            Mod::Scale { .. } | Mod::Mirror | Mod::Move { .. } | Mod::Transform { .. } | Mod::PatternRect { .. } | Mod::PatternCirc { .. }
        )
    );
    if !entities || dialog.active != 0 {
        return false;
    }
    let items: Vec<Sel> = if matches!(&dialog.kind, Kind::SketchModify(Mod::PatternRect { .. } | Mod::PatternCirc { .. }))
        && let Ok(sk) = app.session.doc.sketch(sketch)
        && let Some(group) = sk.closed_group_with(&id)
    {
        group.curves.iter().map(|cid| Sel::SketchCurve { id: cid.clone(), sketch: None }).collect()
    } else {
        let Ok(v) = app.session.execute("sketch.chain", &json!({ "curve": id })) else {
            return false;
        };
        v["curves"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str())
            .map(|id| Sel::SketchCurve { id: id.to_string(), sketch: None })
            .collect()
    };
    if items.is_empty() {
        return false;
    }
    if let Some(input) = dialog.inputs.get_mut(0) {
        input.toggle(items);
    }
    true
}

/// Place a circular pattern centre in empty sketch space without creating a document point.
pub fn pick_position(d: &mut Dialog, session: &solidcraft_engine::Session, point: Vec3) -> bool {
    if !matches!(d.kind, Kind::SketchModify(Mod::PatternCirc { .. })) || d.active != 1 {
        return false;
    }
    d.pick(session, Sel::Vertex { body: String::new(), point });
    true
}

/// Command metadata for the active variant, including an explicitly chosen chamfer type.
pub(crate) fn command(k: &Mod) -> &'static str {
    match k {
        Mod::Scale { .. } => "sketch.scale",
        Mod::Offset { .. } => "sketch.offset",
        Mod::Mirror => "sketch.mirror",
        Mod::Move { .. } => "sketch.move",
        Mod::Transform { .. } => "sketch.transform",
        Mod::PatternRect { .. } => "sketch.pattern.rectangular",
        Mod::PatternCirc { .. } => "sketch.pattern.circular",
        Mod::Corner { chamfer: false, .. } => "sketch.fillet",
        Mod::Corner { ctype: 1, .. } => "sketch.chamfer.two_distance",
        Mod::Corner { ctype: 2, .. } => "sketch.chamfer.distance_angle",
        Mod::Corner { .. } => "sketch.chamfer.equal_distance",
        Mod::Equation { .. } => "sketch.equation_curve",
        Mod::Divide { .. } => "sketch.point.divide",
        Mod::RebuildSpline { .. } => REBUILD_COMMAND,
        Mod::Group { editing: false, .. } => "sketch.group.make",
        Mod::Group { .. } => "sketch.group.properties",
    }
}

/// Repeatable operations offer Apply for another selection, with the same typed values.
pub(crate) fn repeatable(k: &Mod) -> bool {
    matches!(k, Mod::Offset { .. } | Mod::Mirror | Mod::PatternRect { .. } | Mod::PatternCirc { .. } | Mod::Divide { .. } | Mod::RebuildSpline { .. })
}

/// The preview's reply for a Rebuild Spline window, or `None` for another window, while the
/// preview is refused or not built, and once a value, the pick or the design differs from what the
/// preview was asked for ([`crate::preview::ASKED`], [`crate::preview::ASKED_REVISION`]): the last
/// reply stays while the next is computed.
fn rebuild_reply<'a>(app: &'a SolveApp, d: &Dialog) -> Option<&'a Value> {
    if !matches!(d.kind, Kind::SketchModify(Mod::RebuildSpline { .. })) || d.error.is_some() || app.preview.error.is_some() {
        return None;
    }
    let reply = app.preview.report.as_ref()?;
    if reply.get(crate::preview::ASKED_REVISION).and_then(Value::as_u64) != Some(app.session.revision) {
        return None;
    }
    let now = crate::dialogs::preview_commands(app, d).ok()?;
    let (_, params) = now.iter().find(|(command, _)| command == REBUILD_COMMAND)?;
    (reply.get(crate::preview::ASKED) == Some(params)).then_some(reply)
}

/// What a Rebuild Spline window says of its preview: the new spline's control points and how far
/// the curve moves. `None` while there is no preview of the values shown.
pub(crate) fn rebuild_note(app: &SolveApp, d: &Dialog) -> Option<String> {
    let (points, distance) = rebuilt(&app.session.doc, rebuild_reply(app, d)?)?;
    Some(tr!("ui.rebuild_spline_within", points = &points, distance = &distance))
}

/// How many constraints and dimensions the previewed rebuild removes with the spline's old
/// points, as the window says it; `None` when it removes none.
pub(crate) fn rebuild_loss(app: &SolveApp, d: &Dialog) -> Option<String> {
    let count = removed_constraints(rebuild_reply(app, d)?)?;
    Some(tr!("ui.rebuild_spline_removes", count = &count.to_string()))
}

/// How many circular patterns about one of the old points the previewed rebuild releases, as the
/// window says it; `None` when it releases none.
pub(crate) fn rebuild_released(app: &SolveApp, d: &Dialog) -> Option<String> {
    let count = released_patterns(rebuild_reply(app, d)?)?;
    Some(tr!("ui.rebuild_spline_releases", count = &count.to_string()))
}

/// After Rebuild Spline: the status line says how far the curve moved and, when constraints,
/// dimensions or patterns went with the old points, how many, with an Undo button that brings
/// them back.
pub(crate) fn rebuild_status(app: &mut SolveApp, language: solidcraft_ui_text::Locale, reply: &Value) {
    let Some((points, distance)) = rebuilt(&app.session.doc, reply) else { return };
    let (removed, released) = (removed_constraints(reply), released_patterns(reply));
    let mut msg = match removed {
        Some(count) => {
            language.format("ui.rebuild_spline_done_removed", &[("points", &points), ("distance", &distance), ("count", &count.to_string())])
        }
        None => language.format("ui.rebuild_spline_done", &[("points", &points), ("distance", &distance)]),
    };
    if let Some(count) = released {
        // The pattern's own constraints go with it, so the sentence before this one has ended.
        msg.push(' ');
        msg.push_str(&language.format("ui.rebuild_spline_releases", &[("count", &count.to_string())]));
    }
    app.set_localized_status(msg, false);
    app.status_undo = removed.is_some() || released.is_some();
}

/// How many constraints and dimensions a Rebuild Spline reply says went, or `None` for none.
fn removed_constraints(reply: &Value) -> Option<usize> {
    reply.get("removed_constraints").and_then(Value::as_array).map(Vec::len).filter(|n| *n > 0)
}

/// How many circular patterns a Rebuild Spline reply says were released, or `None` for none.
fn released_patterns(reply: &Value) -> Option<usize> {
    reply.get("released_patterns").and_then(Value::as_array).map(Vec::len).filter(|n| *n > 0)
}

/// A Rebuild Spline reply's number of control points and its bound, as shown: the command
/// certifies that the curve moved by no more than that.
fn rebuilt(doc: &Document, reply: &Value) -> Option<(String, String)> {
    let points = reply.get("points")?.as_u64()?.to_string();
    Some((points, crate::length_input::shown_at_most(doc, reply.get("bound")?.as_f64()?)))
}

/// Whether `error` is Rebuild Spline refusing by design: the window's own check of what is typed
/// and picked, or the command refusing its input (values that do not fit this spline, a spline it
/// does not rebuild). That is guidance, not a failure to report. An error of any other kind (a
/// sketch that no longer solves, an internal one) still is one.
pub(crate) fn rebuild_guidance(app: &SolveApp, d: &Dialog, error: &str) -> bool {
    matches!(d.kind, Kind::SketchModify(Mod::RebuildSpline { .. }))
        && (error.contains(&format!("invalid parameters for `{REBUILD_COMMAND}`: "))
            || crate::dialogs::apply_commands(app, d).is_err_and(|refusal| refusal == error))
}

/// The Rebuild Spline window's rows, as it shows them and as its definition names them.
fn rebuild_rows<'a>(tolerance: &'a mut String, points: &'a mut String, degree: &'a mut usize) -> [Field<'a>; 3] {
    // An empty Points box means as few as the tolerance allows; without a tolerance it needs a number.
    let no_points = if tolerance.trim().is_empty() { tr!("ui.rebuild_spline_type_points") } else { tr!("ui.rebuild_spline_fewest") };
    [
        Field::positive("tolerance", "Tolerance", tolerance, tr!("ui.rebuild_spline_any")).with_help(tr!("ui.rebuild_spline_tolerance_tip")),
        Field::positive("points", "ui.points", points, no_points).with_quantity(Quantity::Count).with_help(tr!("ui.rebuild_spline_points_tip")),
        Field::advanced(
            "rebuild_spline_advanced",
            vec![Field::choice("degree", "ui.spline_degree", degree, &REBUILD_DEGREES).with_help(tr!("ui.rebuild_spline_degree_tip"))],
        ),
    ]
}

/// What the Rebuild Spline window takes from the user, for the registry test of the commands that
/// open a tool ([`crate::tools::REGISTRATIONS`]): every input of `sketch.spline.rebuild`, by the
/// row it is set in.
pub(crate) fn rebuild_definition() -> Result<(NodeId, Vec<Mode>), String> {
    const WINDOW: &str = "rebuild_spline";
    let node = |path: &str| NodeId::new(path).map_err(|e| format!("{path}: {e}"));
    let row = |name: &str| node(&format!("{WINDOW}/{name}"));
    let (mut tolerance, mut points, mut degree) = (String::new(), String::new(), 0);
    let fields = rebuild_rows(&mut tolerance, &mut points, &mut degree);
    let spline = GeometryPick {
        label: "ui.spline",
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: true,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let mut picked = PickOutcome::default();
    let inputs = [
        Input { parameter: Some("sketch"), route: Route::System { reason: "always the sketch being edited" } },
        Input { parameter: Some("curve"), route: Route::Pick(row("spline")?) },
        Input {
            parameter: Some("tolerance"),
            route: Route::NonSpatial { field: row("tolerance")?, reason: "a limit on how far the curve may move: nothing in the view has that size" },
        },
        Input { parameter: Some("points"), route: Route::Panel(row("points")?) },
        Input { parameter: Some("degree"), route: Route::Panel(row("rebuild_spline_advanced/degree")?) },
    ];
    let mode = Visit::new(node(WINDOW)?)
        .batch(&fields)?
        .resolved_pick(row("spline")?, &Field::accessory("spline", Accessory::GeometryPick(&spline, &mut picked)))?
        .finish(node("rebuild")?, &inputs, None)?;
    Ok((node(WINDOW)?, vec![mode]))
}

fn quantity<'a>(id: &'a str, label: &'a str, value: &'a mut String, min: i64, max: i64, evaluate: &'a dyn Fn(&str) -> Option<f64>) -> Field<'a> {
    Field::control(id, Control::Count { label, value, range: min..=max.max(min), evaluate })
}

fn position<'a>(x: &'a mut String, y: &'a mut String) -> Field<'a> {
    Field::control("position", Control::Pair { label: "Position", values: [x, y], axes: ["X", "Y"], names: Some(["X Distance", "Y Distance"]) })
}

/// How many copies the other direction of a rectangular pattern leaves this one, so that
/// both together stay within `MAX_COPIES`. All of them while the other count is not a number.
fn copies_left(doc: &Document, other: &str) -> i64 {
    let other = doc.eval(other.trim(), ValueKind::Unitless).ok().filter(|v| v.is_finite() && *v >= 1.0).map_or(1.0, f64::round);
    (MAX_COPIES / other).floor() as i64
}

fn alignment<'a>(label: &'a str, centered: &'a mut bool, reversed: &'a mut bool) -> Field<'a> {
    Field::control(
        "alignment",
        Control::Toggles { label, items: vec![("Flip direction", "pattern_flip", reversed), ("Center", "pattern_center", centered)] },
    )
}

/// One direction's group in the sketch Rectangular Pattern window: the message ids of its rows
/// (Quantity, Spacing, Alignment, Distance Type, Extent, Spacing List, Copy at the end) and how
/// many copies the other direction leaves it.
struct PatternRowUi {
    key: &'static str,
    title: &'static str,
    labels: [&'static str; 7],
    type_key: &'static str,
    left: i64,
}

/// The values of one direction of the sketch Rectangular Pattern window.
struct PatternRowFields<'a> {
    distance: &'a mut PatternDistance,
    count: &'a mut String,
    spacing: &'a mut String,
    extent: &'a mut String,
    list: &'a mut String,
    copy_at_end: &'a mut bool,
    alignment: &'a mut PatternAlignment,
    reversed: &'a mut bool,
}

impl PatternRowUi {
    /// The direction's Distance Type, then the values that type takes, in the order the solid
    /// Rectangular Pattern shows them (#23878), then its Alignment. True when a field accepts
    /// Enter.
    fn show(&self, host: &mut impl ToolBody, doc: &Document, fields: PatternRowFields<'_>) -> bool {
        let PatternRowFields { distance, count, spacing, extent, list, copy_at_end, alignment: align, reversed } = fields;
        let [quantity_label, spacing_label, align_label, type_label, extent_label, list_label, end_label] = self.labels;
        let types = crate::dialogs::PATTERN_DISTANCES;
        let type_labels = types.map(|(_, label)| label);
        let mut chosen = types.iter().position(|(kind, _)| kind == distance).unwrap_or(0);
        let mut centered = *align == PatternAlignment::Center;
        let previous_center = centered;
        let evaluate = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
        let mut fields = vec![Field::choice(self.type_key, type_label, &mut chosen, &type_labels)];
        if distance.uses_count() {
            fields.push(quantity("quantity", quantity_label, count, 1, self.left, &evaluate));
        }
        if distance.uses_spacing() {
            fields.push(Field::expr("spacing", spacing_label, spacing, ""));
        }
        if distance.uses_extent() {
            fields.push(Field::expr("extent", extent_label, extent, ""));
        }
        if distance.uses_list() {
            fields.push(Field::expr("spacing_list", list_label, list, "10 mm; 20 mm; 30 mm").with_help(tr!("ui.pattern_spacing_list_tip")));
        }
        if *distance == PatternDistance::SpacingExtent {
            fields.push(Field::toggle("copy_at_end", end_label, copy_at_end));
        }
        fields.push(alignment(align_label, &mut centered, reversed));
        let entered = render(host, [Field::section(self.key, self.title, true, fields)]);
        *distance = types.get(chosen).map(|(kind, _)| *kind).unwrap_or_default();
        if previous_center != centered {
            *align = if centered { PatternAlignment::Center } else { PatternAlignment::Right };
        }
        entered
    }
}

fn pattern_hint<'a>() -> Field<'a> {
    Field::hint("pattern_hint", "Counts include the original. Center balances copies; Flip chooses the extra side for even totals.")
}

/// Dense rows after the selection inputs; true when an expression field accepts Enter.
/// `doc` evaluates the pattern counts the step arrows change.
/// Whether the window's picks are exactly two parallel lines of the sketch being edited: only then
/// does a Fillet join them with a half circle and its "Other end" option mean anything (#16238).
pub(crate) fn picks_two_parallel_lines(app: &SolveApp, inputs: &[SelInput]) -> bool {
    let ids = line_ids(&app.session, inputs, 0);
    let [a, b] = ids.as_slice() else { return false };
    let Some(sid) = app.session.active_sketch else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(sk) = state.sketch(sid).map(|s| &s.sketch) else { return false };
    let dir = |id: &str| match sk.curve_index(id).and_then(|i| sk.shape(i)) {
        Some(solidcraft_engine::sketch::Shape::Line { a, b }) => Some(b - a),
        _ => None,
    };
    let (Some(u), Some(v)) = (dir(a), dir(b)) else { return false };
    let (lu, lv) = (u.len(), v.len());
    lu > 1e-12 && lv > 1e-12 && ((u.x * v.y - u.y * v.x) / (lu * lv)).abs() < 1e-9
}

pub fn rows(
    host: &mut impl ToolBody,
    k: &mut Mod,
    doc: &Document,
    two_parallel_lines: bool,
    allow_spatial: bool,
    extra: &mut Map<String, Value>,
) -> bool {
    let evaluate = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
    match k {
        Mod::Scale { factor } => render(host, [Field::expr("factor", "Factor", factor, "")]),
        Mod::Offset { distance, distance2, instances, mode, chain, flip, free_ends, ends } => {
            let two_sides = *mode == TWO_SIDES;
            let mut options = Vec::new();
            if *mode != SYMMETRIC {
                options.push(Field::toggle("flip", "Flip", flip));
            }
            options.push(Field::toggle("chain", "Chain", chain));
            options.push(Field::toggle("free_ends", "ui.offset_free_ends", free_ends).with_help(tr!("ui.offset_free_ends_tip")));
            let mut fields = vec![
                Field::control(
                    "direction",
                    Control::Icons { leading: None, label: "Direction", labels: &OFFSET_MODES, icons: &OFFSET_MODE_ICONS, selected: mode, off: None },
                ),
                Field::expr("distance", "Distance", distance, ""),
            ];
            if two_sides {
                fields.push(Field::expr("distance_2", "Distance 2", distance2, ""));
            }
            fields.push(quantity("instances", "Instances", instances, 1, MAX_OFFSET_INSTANCES, &evaluate));
            fields.push(Field::choice("ends", "ui.offset_ends", ends, &OFFSET_ENDS).with_help(tr!("ui.offset_ends_tip")));
            fields.push(Field::section("offset_options", "Options", true, options));
            render(host, fields)
        }
        Mod::Mirror => false,
        Mod::Move { x, y, z, angle, copy, three_d } => {
            let (spatial, mut entered) = if allow_spatial { crate::sketch_move_ui::rows(host, extra, doc) } else { (false, false) };
            let mut fields = Vec::new();
            if !spatial {
                fields.push(position(x, y));
                if *three_d {
                    fields.push(Field::expr("translation_z", "Z Distance", z, ""));
                }
                fields.push(Field::expr("rotation", "Angle", angle, ""));
            }
            fields.push(Field::section("move_options", "Options", true, vec![Field::toggle("copy", "Create Copy", copy)]));
            entered |= render(host, fields);
            entered
        }
        Mod::Transform { x, y, factor, angle, frame } => {
            let mut entered = render(host, [position(x, y)]);
            if let Some((_, size)) = frame {
                for (id, label, natural) in [("width", "Width", size[0]), ("height", "Height", size[1])] {
                    if natural <= 1e-9 {
                        continue;
                    }
                    let k = evaluate(factor).filter(|k| k.is_finite() && *k > 0.0).unwrap_or(1.0);
                    let mut shown = format!("{} mm", crate::sketch_transform_ui::plain(natural * k));
                    if render(host, [Field::expr(id, label, &mut shown, "")])
                        && let Ok(mm) = crate::length_input::eval(doc, &shown, ValueKind::Length)
                        && mm.is_finite()
                        && mm > 0.0
                    {
                        *factor = format!("{}", ((mm / natural) * 1e6).round() / 1e6);
                    }
                }
            }
            entered |= render(host, [Field::expr("scale", "Scale", factor, ""), Field::expr("rotation", "Angle", angle, "")]);
            entered
        }
        Mod::PatternRect {
            count,
            spacing,
            count2,
            spacing2,
            alignment: a,
            alignment2,
            reversed,
            reversed2,
            distance,
            distance2,
            extent,
            extent2,
            list,
            list2,
            copy_at_end,
            copy_at_end2,
        } => {
            // A direction that works its count out leaves the other all the copies.
            let left = |uses_count: bool, other: &str| if uses_count { copies_left(doc, other) } else { MAX_COPIES as i64 };
            let (left1, left2) = (left(distance2.uses_count(), count2), left(distance.uses_count(), count));
            let first = PatternRowUi {
                key: "direction1",
                title: "Direction 1",
                labels: [
                    "ui.quantity",
                    "ui.spacing",
                    "pattern.alignment",
                    "ui.pattern_distance_type",
                    "ui.pattern_extent",
                    "ui.pattern_spacing_list",
                    "ui.pattern_copy_at_end",
                ],
                type_key: "sketch_pattern_distance1",
                left: left1,
            };
            let second = PatternRowUi {
                key: "direction2",
                title: "Direction 2",
                labels: [
                    "ui.quantity_2",
                    "ui.spacing_2",
                    "pattern.alignment_2",
                    "ui.pattern_distance_type_2",
                    "ui.pattern_extent_2",
                    "ui.pattern_spacing_list_2",
                    "ui.pattern_copy_at_end_2",
                ],
                type_key: "sketch_pattern_distance2",
                left: left2,
            };
            let mut enter = first.show(host, doc, PatternRowFields { distance, count, spacing, extent, list, copy_at_end, alignment: a, reversed });
            enter |= second.show(
                host,
                doc,
                PatternRowFields {
                    distance: distance2,
                    count: count2,
                    spacing: spacing2,
                    extent: extent2,
                    list: list2,
                    copy_at_end: copy_at_end2,
                    alignment: alignment2,
                    reversed: reversed2,
                },
            );
            enter | render(host, [pattern_hint()])
        }
        Mod::PatternCirc { count, angle, alignment: a, reversed } => {
            let mut centered = *a == PatternAlignment::Center;
            let previous_center = centered;
            // The command takes more than 0 and at most 360 degrees either way: no arrow leaves that
            // range, and a typed value outside it can still be stepped back.
            let accepted = |text: &str| {
                doc.eval(text.trim(), ValueKind::Angle).is_ok_and(|v| {
                    let degrees = v.to_degrees().abs();
                    degrees > 1e-9 && degrees <= 360.0 + 1e-9
                })
            };
            let step = |text: &str, delta| crate::dialogs::angle_step(text, delta, 10.0, None).filter(|next| accepted(next) || !accepted(text));
            let entered = render(
                host,
                [
                    quantity("quantity", "Quantity", count, 2, MAX_COPIES as i64, &evaluate),
                    Field::step("total_angle", "Total angle", angle, "", "10 deg", &step),
                    alignment("Alignment", &mut centered, reversed),
                    pattern_hint(),
                ],
            );
            if previous_center != centered {
                *a = if centered { PatternAlignment::Center } else { PatternAlignment::Right };
            }
            entered
        }
        Mod::Divide { count } => {
            render(host, [quantity("segments", "Segments", count, 2, DIVIDE_MAX, &evaluate), Field::hint("divide", tr!("sketch.divide_hint"))])
        }
        Mod::RebuildSpline { tolerance, points, degree } => render(host, rebuild_rows(tolerance, points, degree)),
        Mod::Group { name, free, show, .. } => {
            let mut scale = usize::from(*free);
            let options = [tr!("ui.group_scale_fixed"), tr!("ui.group_scale_free")];
            let entered = render(
                host,
                [
                    Field::text("group_name", "Name", name, ""),
                    Field::choice("group_scale", "Scale", &mut scale, &options),
                    Field::hint("group_scale_note", tr!("ui.group_scale_note")),
                    Field::toggle("group_show_constraints", tr!("ui.group_show_constraints"), show),
                ],
            );
            *free = scale == 1;
            entered
        }
        Mod::Equation {
            form,
            coordinates,
            x,
            y,
            z,
            three_d,
            explicit_y,
            explicit_range: [x_start, x_end],
            explicit_range_unit,
            start,
            end,
            tolerance,
            range_unit,
            radians_trig,
            units,
        } => {
            let note = if *radians_trig { "ui.equation_angles_legacy" } else { "ui.equation_angles_degrees" };
            let parametric = *form == 0;
            let (start_id, end_id, unit_id, start, end, range_unit) = if parametric {
                ("t_start", "t_end", "t_unit", start, end, range_unit)
            } else {
                ("x_start", "x_end", "x_unit", x_start, x_end, explicit_range_unit)
            };
            let uses_range_unit = *range_unit;
            let mut fields = vec![Field::hint("angle_units", solidcraft_ui_text::tr_by_id(note))];
            let unit_note = (!units.is_empty()).then(|| tr!("ui.equation_copied_units", unit = units.as_str()));
            if let Some(unit_note) = &unit_note {
                fields.push(Field::hint("number_units", unit_note));
            }
            fields.push(Field::choice("equation_form", "Form", form, &EQUATION_FORMS));
            let before = equation_coordinates(*coordinates);
            // A spherical curve keeps its rows in a sketch whose 3D option was turned off since.
            let space = *three_d || before == Coordinates::Spherical;
            if parametric {
                let names: &[&str] = if space { &EQUATION_COORDINATE_NAMES } else { &PLANE_COORDINATE_NAMES };
                fields.push(Field::choice("equation_coordinates", "Coordinates", coordinates, names));
                match before {
                    Coordinates::Cartesian => {}
                    Coordinates::Cylindrical if space => fields.push(Field::hint("equation_axes", tr!("ui.equation_note_cylindrical"))),
                    Coordinates::Cylindrical => fields.push(Field::hint("equation_axes", tr!("ui.equation_note_polar"))),
                    Coordinates::Spherical => fields.push(Field::hint("equation_axes", tr!("ui.equation_note_spherical"))),
                }
                let [first, second, third] = formula_labels(before);
                fields.push(Field::text("parametric_x", first, x, ""));
                fields.push(Field::text("parametric_y", second, y, ""));
                // Also on the plane while something is in it: OK sends it, so it must be there to clear.
                if space || !z.trim().is_empty() {
                    fields.push(Field::text("parametric_z", third, z, ""));
                }
            } else {
                fields.push(Field::text("explicit_y", "y(x)", explicit_y, ""));
            }
            fields.extend([
                Field::expr(start_id, "Start", start, ""),
                Field::expr(end_id, "End", end, ""),
                Field::expr("tolerance", "Tolerance", tolerance, ""),
                Field::toggle(unit_id, tr!("ui.equation_variable_unit"), range_unit),
            ]);
            if uses_range_unit {
                fields.push(Field::hint("equation_range", tr!("ui.equation_note_range")));
            }
            let entered = render(host, fields);
            // Formulas nobody has changed yet mean little in other coordinates: start with theirs.
            let after = equation_coordinates(*coordinates);
            if after != before && [x.as_str(), y.as_str(), z.as_str()] == first_formulas(before) {
                [*x, *y, *z] = first_formulas(after).map(String::from);
            }
            entered
        }
        Mod::Corner { chamfer: false, ctype, size, flip, lead_in, .. } => {
            let mut entered = render(host, [Field::expr("radius", size_label(false, *ctype), size, "")]);
            entered |= round_rows(host, ctype, lead_in);
            if two_parallel_lines && *ctype == ROUND_TANGENT {
                let other = Field::toggle("other_end", "Other end", flip);
                return render(host, [Field::section("corner_options", "Options", true, vec![other])]) | entered;
            }
            entered
        }
        Mod::Corner { ctype, size, distance2, angle, flip, .. } => {
            let mode = *ctype;
            let mut fields = vec![Field::control(
                "chamfer_type",
                Control::Icons {
                    leading: None,
                    label: "Chamfer Type",
                    selected: ctype,
                    labels: &CHAMFER_TYPES,
                    icons: &CHAMFER_TYPE_ICONS,
                    off: None,
                },
            )];
            fields.push(Field::expr("first_distance", size_label(true, mode), size, ""));
            if mode == 1 {
                fields.push(Field::expr("second_distance", "Distance 2", distance2, ""));
            }
            if mode == 2 {
                fields.push(Field::expr("angle", "Angle", angle, ""));
            }
            if mode > 0 {
                fields.push(Field::section("corner_options", "Options", true, vec![Field::toggle("flip", "Flip", flip)]));
            }
            render(host, fields)
        }
    }
}

/// The in-plane direction a picked origin axis or straight sketch curve gives the active
/// sketch, as `sketch.pattern.rectangular` reads its `dir`. None when there is no active
/// sketch, or when the axis stands perpendicular to the sketch plane and so has no direction
/// in it.
fn sketch_dir(app: &SolveApp, sel: &Sel) -> Option<Vec2> {
    let dir = crate::dialogs::picked_axis(app, sel)?.1;
    let plane = crate::open_meshing::session_world(&app.session).sketch(app.session.active_sketch?)?.plane;
    Vec2::new(dir.dot(plane.x), dir.dot(plane.y)).normalized()
}

/// The world direction a sketch modify window's dragged value grows along, for the viewport's
/// value box and its drag arrow (the same machinery `dialogs_sheet::arrow` feeds). The
/// rectangular pattern's spacing follows the picked direction, or the sketch's own x axis, which
/// is what the command uses when nothing is picked. Every other variant keeps the arrow
/// `canvas::anchor` already works out for it.
pub fn arrow(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    let Kind::SketchModify(k) = &d.kind else { return None };
    match k {
        Mod::PatternRect { alignment, reversed, .. } => {
            let plane = crate::open_meshing::session_world(&app.session).sketch(app.session.active_sketch?)?.plane;
            let dir = pattern_dir(app, d)?;
            Some(plane.dir_to_world(if (*alignment == PatternAlignment::Left) ^ *reversed { -dir } else { dir }))
        }
        // A total angle is a rotation. The viewport draws a straight drag arrow and a rotation
        // handle only for Revolve, through machinery tied to its own extents, so the circular
        // pattern takes the value box alone until that manipulator is made general.
        _ => None,
    }
}

/// Where Fillet's radius and Chamfer's distance have their drag arrow (#38923): the first picked
/// corner, pointing into it halfway between its two sides. `None` while the picks make no corner,
/// or where the sides run straight on into each other.
pub(crate) fn corner_handle(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    let Kind::SketchModify(Mod::Corner { chamfer, .. }) = &d.kind else { return None };
    let state = crate::open_meshing::session_world(&app.session);
    let solved = state.sketch(app.session.active_sketch?)?;
    let sk = &solved.sketch;
    let picked = match corner_ids(app, &d.inputs, 0).into_iter().next() {
        Some(point) => PickedCorner::Point(point),
        // Two lines name their corner in the order they were picked, as the command takes them.
        None => match line_ids(&app.session, &d.inputs, 0).as_slice() {
            [a, b] => PickedCorner::Lines(a.clone(), b.clone()),
            lines => picked_corners(app, lines, !*chamfer).ok()?.into_iter().next()?,
        },
    };
    let (point, sides) = match picked {
        PickedCorner::Point(id) => {
            let point = sk.resolve_point(&id)?;
            (point, crate::sketch_tools::corner_curves(sk, point, !*chamfer)?)
        }
        PickedCorner::Lines(a, b) => {
            let sides = (sk.curve_index(&a)?, sk.curve_index(&b)?);
            let ends = |ci: usize| sk.curves.get(ci).and_then(|c| c.kind.ends());
            let ((a0, a1), (b0, b1)) = (ends(sides.0)?, ends(sides.1)?);
            ([a0, a1].into_iter().find(|p| [b0, b1].contains(p))?, sides)
        }
    };
    Some((solved.plane.to_world(sk.point(point)?), solved.plane.dir_to_world(sk.corner_bisector(point, sides)?)))
}

/// The rectangular pattern's first direction in the sketch: the picked one, or the sketch's x axis.
fn pattern_dir(app: &SolveApp, d: &Dialog) -> Option<Vec2> {
    match d.inputs.get(1).and_then(|i| i.items.first()) {
        Some(sel) => sketch_dir(app, sel),
        None => Some(Vec2::X),
    }
}

/// The world direction the rectangular pattern's Spacing 2 grows along, for its own drag arrow
/// (#2462): the picked second direction, the one an edited pattern was made with, or square to
/// the first, as the command does.
pub fn arrow2(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    let Kind::SketchModify(Mod::PatternRect { alignment2, reversed2, .. }) = &d.kind else { return None };
    let plane = crate::open_meshing::session_world(&app.session).sketch(app.session.active_sketch?)?.plane;
    let dir = match d.inputs.get(2).and_then(|i| i.items.first()) {
        Some(sel) => sketch_dir(app, sel)?,
        None => match d.extra.get("dir2").and_then(|v| serde_json::from_value::<Vec2>(v.clone()).ok()).and_then(Vec2::normalized) {
            Some(kept) => kept,
            None => pattern_dir(app, d)?.perp(),
        },
    };
    Some(plane.dir_to_world(if (*alignment2 == PatternAlignment::Left) ^ *reversed2 { -dir } else { dir }))
}

/// How a sketch round meets its lines, in the row Fillet has for a solid's edge: an arc, or the round
/// whose curvature climbs from the lines to its middle; and for that one how long its lead-in is.
fn round_rows(host: &mut impl ToolBody, ctype: &mut usize, lead_in: &mut String) -> bool {
    let mut meets = if *ctype == ROUND_CURVATURE { Continuity::G2 } else { Continuity::G1 };
    crate::dialogs_surface::continuity_row(host, "Continuity", "sketch_fillet_continuity", &mut meets, &[Continuity::G1, Continuity::G2]);
    *ctype = if meets == Continuity::G2 { ROUND_CURVATURE } else { ROUND_TANGENT };
    *ctype == ROUND_CURVATURE
        && render(host, [Field::positive("fi_lead_in", "ui.fillet_lead_in", lead_in, "").with_help(tr!("ui.fillet_lead_in_tip"))])
}

/// The `type` and `lead_in` a round's rows ask for: neither for an arc, the default, and no
/// `lead_in` for the usual one.
fn round_params(p: &mut Value, ctype: usize, lead_in: &str) {
    if ctype == ROUND_CURVATURE {
        p["type"] = json!("curvature");
        let lead_in = lead_in.trim();
        if !lead_in.is_empty() && lead_in != USUAL_LEAD_IN {
            p["lead_in"] = json!(lead_in);
        }
    }
}

/// What the first value means for this corner type.
fn size_label(chamfer: bool, ctype: usize) -> &'static str {
    if !chamfer {
        "Radius"
    } else if ctype == 0 {
        "Distance"
    } else {
        "Distance 1"
    }
}

/// The corner under the cursor while the Fillet or Chamfer window is open: the hover hit and
/// the selection it stands for.
///
/// Corners are resolved through `sketch_tools::corner_point` rather than the ordinary
/// nearest-point test. A rectangle drawn from the origin leaves its own endpoint on top of the
/// fixed origin point, and the nearest-point test returns the origin, which ends no two curves.
/// That resolution chooses among the endpoints that actually make a corner instead.
pub(crate) fn corner_hit(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<(Hit, Sel)> {
    let Some(Kind::SketchModify(Mod::Corner { chamfer, .. })) = app.dialog.as_ref().map(|d| &d.kind) else { return None };
    let sketch = app.session.active_sketch?;
    let (at, id) = crate::sketch_tools::corner_point(app, proj, pos, !*chamfer)?;
    let sel = Sel::SketchPoint { id: id.clone() };
    Some((Hit::SketchPoint { sketch, id, at }, sel))
}

/// The Move window's Point to Point step (#21235): To minus From, on the sketch, when both rows
/// hold a point of the sketch being edited.
pub(crate) fn point_to_point(app: &SolveApp, inputs: &[SelInput]) -> Option<Vec2> {
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(app.session.active_sketch?)?.sketch;
    let at = |i: usize| {
        let id = point_id(&app.session, items(inputs, i).first()?)?;
        sk.resolve_point(id).and_then(|p| sk.point(p))
    };
    Some(at(3)? - at(2)?)
}

/// The Move window's Point to Point with more than one To point, which copies the entities to each
/// (#36933). The 3D window has no From and To.
pub(crate) fn several_destinations(inputs: &[SelInput], extra: &Map<String, Value>) -> bool {
    !crate::sketch_move_ui::enabled(extra) && !items(inputs, 2).is_empty() && items(inputs, 3).len() > 1
}

/// Set in the Move window's `extra` while Create Copy is ticked only because To has several points.
const COPY_FOR_POINTS: &str = "copy_for_points";

/// Keep the Move window's X and Y on To minus From while both are picked, so the rows, the value
/// box and the preview show the step OK will make.
pub fn refresh_move(app: &mut SolveApp) {
    if app.applying.is_some() {
        return;
    }
    if let Some(d) = app.dialog.as_mut()
        && let Kind::SketchModify(Mod::Move { copy, .. }) = &mut d.kind
    {
        // Several To points copy to each: Create Copy ticks itself, and is as the user left it
        // again when one or none is left.
        if several_destinations(&d.inputs, &d.extra) {
            if !*copy {
                *copy = true;
                d.extra.insert(COPY_FOR_POINTS.into(), json!(true));
            }
        } else if d.extra.remove(COPY_FOR_POINTS).is_some() {
            *copy = false;
        }
    }
    let Some(d) = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::SketchModify(Mod::Move { .. }))) else { return };
    if crate::sketch_move_ui::enabled(&d.extra) {
        return;
    }
    let Some(step) = point_to_point(app, &d.inputs) else { return };
    // Whole nanometres: a step of 40 reads "40 mm", not "40.00000000000001 mm".
    let mm = |v: f64| format!("{} mm", (v * 1e6).round() / 1e6 + 0.0);
    if let Some(Kind::SketchModify(Mod::Move { x, y, .. })) = app.dialog.as_mut().map(|d| &mut d.kind) {
        *x = mm(step.x);
        *y = mm(step.y);
    }
}

/// What input `i` holds.
fn items(inputs: &[SelInput], i: usize) -> &[Sel] {
    inputs.get(i).map(|x| x.items.as_slice()).unwrap_or(&[])
}

/// A local point id. Qualified ids supplied by scripts or older selections are also accepted;
/// commands check that their sketch prefix identifies the sketch being edited.
pub(crate) fn point_id<'a>(session: &solidcraft_engine::Session, sel: &'a Sel) -> Option<&'a str> {
    let Sel::SketchPoint { id } = sel else { return None };
    let Some((owner, point)) = id.split_once(':') else { return Some(id) };
    let active = session.active_sketch?;
    // Custom local ids may themselves contain ':'. Preserve them before interpreting a
    // legacy qualified selection, whose owner must match the sketch being edited.
    if crate::open_meshing::session_world(session).sketch(active).is_some_and(|sk| sk.sketch.point_index(id).is_some()) {
        Some(id)
    } else {
        (owner.parse::<u64>().ok() == Some(active)).then_some(point)
    }
}

/// Whether `sel` belongs to another sketch than the one being edited, so no sketch-modify
/// command takes it into an input (preselection, marquee or direct picks; #33394).
pub(crate) fn from_other_sketch(session: &solidcraft_engine::Session, sel: &Sel) -> bool {
    let active = session.active_sketch;
    match sel {
        Sel::ExternalSketchCurve { sketch, .. } | Sel::ExternalSketchPoint { sketch, .. } | Sel::Profile { sketch, .. } => active != Some(*sketch),
        Sel::SketchCurve { sketch: Some(sketch), .. } => active != Some(*sketch),
        Sel::SketchPoint { .. } => point_id(session, sel).is_none(),
        Sel::PlacedSketchPoint { .. } => true,
        _ => false,
    }
}

/// The curves and lone points picked in input `i`, as the engine's `entities` list. A profile
/// pick expands to the curves of its outline (#8390): a shape drawn inside it is a region of its
/// own, picked by a click inside that shape, so a click between two nested rectangles takes the
/// outer one alone (#14496). With the `region_pick_takes_holes` preference on, the pick also
/// takes the curves of the region's holes, as it did before.
pub(crate) fn entity_ids(app: &SolveApp, inputs: &[SelInput], i: usize) -> Vec<String> {
    let session = &app.session;
    let holes = app.preferences.region_pick_takes_holes;
    let mut out = Vec::new();
    for x in items(inputs, i) {
        if from_other_sketch(session, x) {
            continue;
        }
        match x {
            Sel::SketchCurve { id, .. } => out.push(id.clone()),
            Sel::Profile { sketch, index } => {
                if let Some(ids) = crate::open_meshing::session_world(session)
                    .sketch(*sketch)
                    .and_then(|ss| ss.profiles.get(*index))
                    .map(|p| if holes { p.curve_ids() } else { p.outer_curves.clone() })
                {
                    out.extend(ids);
                }
            }
            _ => {
                if let Some(id) = point_id(session, x) {
                    out.push(id.to_string());
                }
            }
        }
    }
    out
}

/// Sketch curve ids of the active sketch picked in input `i`, expanding picked profiles (such as
/// text letters) to their outer curves and expanding any selected text curve to all curves of its
/// text link so Group Properties never drops counter loops. When editing an existing group
/// (`shown` is `Some`), a pattern whose members were partially removed from `shown` is not
/// re-expanded so Group Properties passes the removal to the engine (which releases that pattern).
fn group_curve_ids(app: &SolveApp, inputs: &[SelInput], i: usize, shown: Option<&std::collections::HashSet<&str>>) -> Vec<String> {
    let session = &app.session;
    let mut out = Vec::new();
    for x in items(inputs, i) {
        if from_other_sketch(session, x) {
            continue;
        }
        match x {
            Sel::SketchCurve { id, .. } => {
                if !out.contains(id) {
                    out.push(id.clone());
                }
            }
            Sel::Profile { sketch, index } => {
                if let Some(ids) =
                    crate::open_meshing::session_world(session).sketch(*sketch).and_then(|ss| ss.profiles.get(*index)).map(|p| &p.outer_curves)
                {
                    for id in ids {
                        if !out.contains(id) {
                            out.push(id.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(sid) = session.active_sketch
        && let Ok(sk) = session.doc.sketch(sid)
    {
        let expand_texts = |out: &mut Vec<String>| {
            let mut links: Vec<String> = Vec::new();
            for id in out.iter() {
                if let Some(ci) = sk.curve_index(id)
                    && sk.is_text_curve(ci)
                    && let Some(link) = sk.curves[ci].link.as_ref()
                    && !links.contains(link)
                {
                    links.push(link.clone());
                }
            }
            for link in links {
                for ci in sk.link_curves(&link) {
                    if let Some(cid) = sk.curves.get(ci).map(|c| &c.id)
                        && !out.contains(cid)
                    {
                        out.push(cid.clone());
                    }
                }
            }
        };
        expand_texts(&mut out);
        let picked_before_patterns: std::collections::HashSet<String> = out.iter().cloned().collect();
        loop {
            let before = out.len();
            for pat in sk.patterns.iter().filter(|p| !p.patterns_groups()) {
                let removed_member = shown.is_some_and(|s| s.iter().any(|id| pat.owns_curve(id) && !picked_before_patterns.contains(*id)));
                if !removed_member && out.iter().any(|id| pat.owns_curve(id)) {
                    for eid in pat.entities.iter().filter(|e| sk.curve_index(e).is_some()) {
                        if !out.contains(eid) {
                            out.push(eid.clone());
                        }
                    }
                    for inst in &pat.instances {
                        for cid in &inst.curves {
                            if !out.contains(cid) {
                                out.push(cid.clone());
                            }
                        }
                    }
                }
            }
            expand_texts(&mut out);
            if out.len() == before {
                break;
            }
        }
    }
    out
}

/// Sketch curve ids of the active sketch picked in input `i`.
fn curve_ids(session: &solidcraft_engine::Session, inputs: &[SelInput], i: usize) -> Vec<String> {
    items(inputs, i)
        .iter()
        .filter(|x| !from_other_sketch(session, x))
        .filter_map(|x| if let Sel::SketchCurve { id, .. } = x { Some(id.clone()) } else { None })
        .collect()
}

/// A typed scale factor as the command wants it: the field evaluated against the document's
/// parameters, in the range the command accepts. Checking the range here lets the window say
/// so in its own error line instead of the status bar.
pub(crate) fn factor(app: &SolveApp, text: &str) -> Result<f64, String> {
    crate::length_input::no_definition(text, "Factor")?;
    let v = app.session.doc.eval(text.trim(), ValueKind::Unitless).map_err(|e| format!("Factor: {e}"))?;
    if !(v.is_finite() && v > 1e-9 && v < 1e6) {
        return Err("Factor must be a positive number".into());
    }
    Ok(v)
}

/// A typed field as the command wants it: evaluated against the document's parameters, so an
/// expression works, with a bare number read in the design's own units. An empty field is zero,
/// the way an untouched row should leave the geometry where it is.
pub(crate) fn value(app: &SolveApp, text: &str, kind: ValueKind, label: &str) -> Result<f64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(0.0);
    }
    crate::length_input::no_definition(text, label)?;
    let doc = &app.session.doc;
    let v = crate::length_input::eval(doc, text, kind).map_err(|e| format!("{label}: {e}"))?;
    if !v.is_finite() {
        return Err(format!("{label} must be a number"));
    }
    Ok(v)
}

/// A typed distance as the command wants it: the field evaluated against the document's
/// parameters, with the sign reversed when Flip is set. A bare number means the design's units,
/// as a typed sketch value does everywhere else.
fn signed_length(app: &SolveApp, label: &str, text: &str, flip: bool) -> Result<f64, String> {
    let doc = &app.session.doc;
    let v = crate::length_input::eval(doc, text.trim(), ValueKind::Length).map_err(|e| format!("{label}: {e}"))?;
    if !v.is_finite() || v.abs() <= 1e-9 {
        return Err(format!("{label} must be a non-zero number"));
    }
    Ok(if flip { -v } else { v })
}

/// Validate a typed count before sending its expression to the command.
fn whole(app: &SolveApp, label: &str, text: &str) -> Result<u64, String> {
    let v = app.session.doc.eval(text.trim(), ValueKind::Unitless).map_err(|e| format!("{label}: {e}"))?;
    if !v.is_finite() || !(1.0..=MAX_COPIES).contains(&v) || (v - v.round()).abs() > 1e-9 {
        return Err(format!("{label} must be a whole number from 1 to {MAX_COPIES:.0}"));
    }
    Ok(v.round() as u64)
}

/// Validate a typed offset instance count before sending it to the command.
fn offset_instances(app: &SolveApp, text: &str) -> Result<u64, String> {
    let v = app.session.doc.eval(text.trim(), ValueKind::Unitless).map_err(|e| format!("Instances: {e}"))?;
    if !v.is_finite() || !(1.0..=MAX_OFFSET_INSTANCES as f64).contains(&v) || (v - v.round()).abs() > 1e-9 {
        return Err(format!("Instances must be a whole number from 1 to {MAX_OFFSET_INSTANCES}"));
    }
    Ok(v.round() as u64)
}

/// A typed length as the command wants it, in millimetres. A bare number means the design's
/// units, as a typed sketch value does everywhere else. `value` above reads an empty row as
/// zero, which a Move window wants and a pattern spacing does not.
fn length(app: &SolveApp, label: &str, text: &str) -> Result<f64, String> {
    let doc = &app.session.doc;
    let v = crate::length_input::eval(doc, text.trim(), ValueKind::Length).map_err(|e| format!("{label}: {e}"))?;
    if !v.is_finite() {
        return Err(format!("{label} must be a number"));
    }
    Ok(v)
}
/// The curve ids of the active sketch picked in input `i` (a corner's two lines, #1824).
fn line_ids(session: &solidcraft_engine::Session, inputs: &[SelInput], i: usize) -> Vec<String> {
    items(inputs, i)
        .iter()
        .filter(|x| !from_other_sketch(session, x))
        .filter_map(|x| match x {
            Sel::SketchCurve { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// Corner point ids within the active sketch, including qualified script selections.
fn corner_ids(app: &SolveApp, inputs: &[SelInput], i: usize) -> Vec<String> {
    items(inputs, i).iter().filter_map(|sel| point_id(&app.session, sel).map(str::to_string)).collect()
}

/// A corner size evaluated against the document's parameters, which every corner command needs
/// to be strictly positive. A bare number means the design's units for a length and degrees for
/// an angle, as every other typed sketch value does. `value` above is the Move window's reading
/// of a field, where an empty row means zero and a negative distance is a direction; neither is
/// a radius or a chamfer leg, so this one is its own.
fn corner_size(app: &SolveApp, label: &str, text: &str, kind: ValueKind) -> Result<f64, String> {
    crate::length_input::no_definition(text, label)?;
    let doc = &app.session.doc;
    let v = crate::length_input::eval(doc, text.trim(), kind).map_err(|e| format!("{label}: {e}"))?;
    if !v.is_finite() || v <= 1e-9 {
        return Err(format!("{label} must be a positive number"));
    }
    Ok(v)
}

/// The corner as a chamfer command takes it. Unflipped it is the point itself, and the command
/// resolves the two lines in curve order. Flipped it names those two lines in the other order,
/// so `distance` applies to the other leg.
fn corner_ref(app: &SolveApp, point: &str, flip: bool) -> Result<Value, String> {
    if !flip {
        return Ok(json!({ "point": point }));
    }
    let gone = || "that corner is no longer in the sketch".to_string();
    let sketch = app.session.active_sketch.ok_or("open a sketch first")?;
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(sketch).ok_or_else(gone)?.sketch;
    let index = sk.resolve_point(point).ok_or_else(gone)?;
    let (a, b) = crate::sketch_tools::corner_curves(sk, index, false).ok_or("a chamfer needs a corner of exactly two lines")?;
    let id = |c: usize| sk.curves.get(c).map(|x| x.id.clone()).ok_or_else(gone);
    Ok(json!({"a": id(b)?, "b": id(a)?}))
}

/// A corner that picked curves make, as the corner commands take it.
#[derive(Debug, PartialEq)]
enum PickedCorner {
    /// The corner's point, when it names this corner alone: the same as picking the point.
    Point(String),
    /// The two curves in curve order, where other curves of the sketch end at the point too
    /// and the point names no single corner (#1824).
    Lines(String, String),
}

/// The corners three or more picked curves make (#27497): one at each point where two of them
/// end, as if that point had been picked. A picked curve that ends at no other picked curve's
/// end makes no corner and is left as it is; a pick that makes no corner at all is refused.
/// Where more than two picked curves end at one point, construction curves (a centre
/// rectangle's diagonals) are set aside, as `corner_curves` does for a picked point; if more
/// than two are still left the point names no single corner and the pick is refused rather
/// than guessed. Corners come in point order.
fn picked_corners(app: &SolveApp, lines: &[String], curves_ok: bool) -> Result<Vec<PickedCorner>, String> {
    let gone = || "the picked lines are no longer in the sketch".to_string();
    let sketch = app.session.active_sketch.ok_or("open a sketch first")?;
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(sketch).ok_or_else(gone)?.sketch;
    let mut ending: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for id in lines {
        let Some(ci) = sk.curve_index(id) else { continue };
        let Some((a, b)) = sk.curves.get(ci).and_then(|c| c.kind.ends()) else { continue };
        ending.entry(a).or_default().push(ci);
        if b != a {
            ending.entry(b).or_default().push(ci);
        }
    }
    let mut corners = Vec::new();
    for (point, mut curves) in ending {
        curves.sort_unstable();
        curves.dedup();
        if curves.len() > 2 {
            curves.retain(|c| sk.curves.get(*c).is_some_and(|c| !c.construction));
        }
        let (a, b) = match curves[..] {
            [a, b] => (a, b),
            [] | [_] => continue,
            _ => return Err(format!("select only the two lines of each corner: {} picked lines end at one point", curves.len())),
        };
        let id = |c: usize| sk.curves.get(c).map(|x| x.id.clone()).ok_or_else(gone);
        corners.push(match crate::sketch_tools::corner_curves(sk, point, curves_ok) {
            Some(pair) if pair == (a, b) => PickedCorner::Point(sk.points.get(point).map(|p| p.id.clone()).ok_or_else(gone)?),
            _ => PickedCorner::Lines(id(a)?, id(b)?),
        });
    }
    if corners.is_empty() {
        return Err("select lines that meet at their ends: the picked lines make no corner".into());
    }
    Ok(corners)
}

/// A typed total angle as the command wants it, in degrees. A bare number means degrees, as a
/// typed angle does everywhere else. `sketch.pattern.circular` takes the full turn as 360 and
/// refuses anything outside that range.
fn total_angle(app: &SolveApp, label: &str, text: &str) -> Result<f64, String> {
    let v = app.session.doc.eval(text.trim(), ValueKind::Angle).map_err(|e| format!("{label}: {e}"))?.to_degrees();
    if !v.is_finite() || v.abs() <= 1e-9 || v.abs() > 360.0 {
        return Err(format!("{label} must be more than 0 and at most 360 degrees"));
    }
    Ok(v)
}

/// The bare sketch point id of a single point pick, as a command's `center` or `base` reads it.
/// `point_id` above takes one `Sel`; this one takes the first pick of an input.
fn picked_point(session: &solidcraft_engine::Session, inputs: &[SelInput], i: usize) -> Option<String> {
    items(inputs, i).first().and_then(|sel| point_id(session, sel)).map(str::to_string)
}

/// Tab and Shift+Tab in sketch Mirror, with no box holding the keyboard, make the next or
/// previous pick field the active one (#24829): the curves and then the line are picked from the
/// viewport without a click into the window. Runs before layout, so egui does not first hand the
/// keyboard to the window's first button.
pub(crate) fn tab_between_picks(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::SketchModify(Mod::Mirror)) && d.inputs.len() > 1) else {
        return;
    };
    if ctx.memory(|m| m.focused().is_some()) || ctx.egui_wants_keyboard_input() {
        return;
    }
    // Shift+Tab first: a plain Tab pattern also matches a press with Shift held.
    let back = ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
    if !back && !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab)) {
        return;
    }
    ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    let last = d.inputs.len().saturating_sub(1);
    let at = d.active.min(last);
    let to = if back {
        at.checked_sub(1).unwrap_or(last)
    } else if at >= last {
        0
    } else {
        at.saturating_add(1)
    };
    activate_pick(d, to);
}

/// Enter in sketch Mirror with the curves picked and the line still empty goes on to the line
/// field (#24829) instead of refusing with "Select the mirror line". Returns whether it did.
pub(crate) fn enter_moves_on(app: &SolveApp, d: &mut Dialog) -> bool {
    if !matches!(d.kind, Kind::SketchModify(Mod::Mirror)) || d.active_input().is_none_or(|i| i.items.is_empty()) {
        return false;
    }
    let next = d.inputs.iter().enumerate().skip(d.active.saturating_add(1)).find(|(_, i)| i.items.is_empty()).map(|(n, _)| n);
    let Some(next) = next.filter(|_| crate::dialogs::apply_commands(app, d).is_err()) else { return false };
    activate_pick(d, next);
    true
}

fn activate_pick(d: &mut Dialog, i: usize) {
    d.active = i;
    d.awaiting_pick = true;
    d.pick_refused = None;
    d.error = None;
}

/// The command a sketch modify dialog makes. Scale, Move, and patterns send evaluated
/// numbers, except circular Quantity, which keeps its authored expression. Offset and Fillet
/// retain expressions in persistent driving dimensions.
pub fn commands(app: &SolveApp, k: &Mod, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    if inputs.iter().flat_map(|input| &input.items).any(|sel| matches!(sel, Sel::SketchPoint { .. }) && point_id(&app.session, sel).is_none()) {
        return Err("Select points of the sketch being edited".into());
    }
    if inputs.iter().flat_map(|input| &input.items).any(|sel| from_other_sketch(&app.session, sel)) {
        return Err("Select curves of the sketch being edited".into());
    }
    if let Mod::Move { x, y, z, angle, three_d, .. } = k
        && several_destinations(inputs, extra)
    {
        // One copy at each To point, each moved from From to it; the original stays (#36933).
        let one = Mod::Move { x: x.clone(), y: y.clone(), z: z.clone(), angle: angle.clone(), copy: true, three_d: *three_d };
        let mut each = inputs.to_vec();
        let mut out = Vec::new();
        let turn = value(app, angle, ValueKind::Angle, "Angle")?;
        let rise = if *three_d { value(app, z, ValueKind::Length, "Z Distance")? } else { 0.0 };
        for to in items(inputs, 3) {
            if let Some(input) = each.get_mut(3) {
                input.items = vec![to.clone()];
            }
            // A To point where From is: the original stays there already, so it gets no copy.
            if point_to_point(app, &each).is_some_and(|step| step.x.abs() < 1e-9 && step.y.abs() < 1e-9) && turn.abs() < 1e-9 && rise.abs() < 1e-9 {
                continue;
            }
            out.extend(commands(app, &one, &each, extra)?);
        }
        if out.is_empty() {
            return Err("Type a distance or an angle to move by".into());
        }
        return Ok(out);
    }
    let (cmd, mut params) = match k {
        Mod::Scale { factor: text } => {
            let entities = entity_ids(app, inputs, 0);
            if entities.is_empty() {
                return Err("Select the sketch curves or points to scale first".into());
            }
            let f = factor(app, text)?;
            let mut p = json!({"entities": entities, "factor": f});
            if let Some(base) = items(inputs, 1).first().and_then(|sel| point_id(&app.session, sel)) {
                p["base"] = json!(base);
            }
            ("sketch.scale", p)
        }
        Mod::Transform { x, y, factor: text, angle, frame } => {
            let entities = entity_ids(app, inputs, 0);
            if entities.is_empty() {
                return Err("Select the sketch curves or points to transform first".into());
            }
            let Some((middle, _)) = frame else { return Err("Select the sketch curves or points to transform first".into()) };
            let f = factor(app, text)?;
            let turn = value(app, angle, ValueKind::Angle, "Angle")?.to_degrees();
            let (dx, dy) = (value(app, x, ValueKind::Length, "X")?, value(app, y, ValueKind::Length, "Y")?);
            let center = items(inputs, 1).first().and_then(|sel| point_id(&app.session, sel)).map_or_else(|| json!(middle), |id| json!(id));
            ("sketch.transform", json!({"entities": entities, "factor": f, "angle": turn, "center": center, "translate": [dx, dy]}))
        }
        Mod::Offset { distance, distance2, instances, mode, chain, flip, free_ends, ends } => {
            let curves = curve_ids(&app.session, inputs, 0);
            if curves.is_empty() {
                return Err("Select the curves to offset first".into());
            }
            // Symmetric hides Flip, so a flip left over from another mode does not travel with it.
            signed_length(app, "Distance", distance, *flip && *mode != SYMMETRIC)?;
            // The count is not kept in the design, so the command gets the number it evaluates to
            // rather than the text, the way Scale and the pattern spacings send theirs.
            let count = offset_instances(app, instances)?;
            let mut params =
                json!({"curves": curves, "distance": distance.trim(), "flip": *flip && *mode != SYMMETRIC, "chain": chain, "instances": count});
            if let Value::Object(m) = &mut params {
                if *free_ends {
                    m.insert("free_ends".into(), json!(true));
                }
                if let Some(shape) = OFFSET_END_SHAPES.get(*ends).copied().flatten() {
                    m.insert("ends".into(), json!(shape));
                }
                if *mode == SYMMETRIC {
                    m.insert("symmetric".into(), json!(true));
                }
                if *mode == TWO_SIDES {
                    let d2 = signed_length(app, "Distance 2", distance2, false)?;
                    // The other way is the value negated; a definition keeps its name (#4071).
                    let negated = match solidcraft_engine::doc::expr::definition(distance2) {
                        Some((name, rhs)) => format!("{name} = -({rhs})"),
                        None => format!("-({})", distance2.trim()),
                    };
                    m.insert("distance2".into(), json!(if d2 > 0.0 { distance2.trim().to_string() } else { negated }));
                }
            }
            ("sketch.offset", params)
        }
        Mod::Mirror => {
            let entities = entity_ids(app, inputs, 0);
            if entities.is_empty() {
                return Err("Select the sketch curves or points to mirror first".into());
            }
            let line = match items(inputs, 1).first() {
                Some(Sel::SketchCurve { id, .. }) => json!(id),
                Some(sel @ Sel::Axis { name, feature: None }) if matches!(name.as_str(), "X" | "Y" | "Z") => {
                    if let Some(axis) = crate::tools::sketch_axis_of(app, name) {
                        json!(axis)
                    } else if sketch_dir(app, sel).is_some() {
                        // An axis outside the plane still gives the line it makes in the plane.
                        json!({"axis":name})
                    } else {
                        return Err("The origin axis is perpendicular to the sketch plane, so it has no line in the plane".into());
                    }
                }
                // A component's origin axis by its Browser key, or a construction axis (#29270):
                // the command brings its line into the sketch, or says it has none there.
                // A construction axis goes by its id, so another of the same name is never taken
                // for it.
                Some(sel @ Sel::Axis { name, feature }) => {
                    if crate::dialogs::picked_axis(app, sel).is_some() && sketch_dir(app, sel).is_none() {
                        return Err("The origin axis is perpendicular to the sketch plane, so it has no line in the plane".into());
                    }
                    json!({"axis": Sel::pick_key(name, *feature)})
                }
                Some(_) => return Err("The mirror line must be a straight curve of this sketch or an origin axis in its plane".into()),
                None => return Err("Select the mirror line".into()),
            };
            // The mirror line may itself be among the entities (a chain or profile the user
            // picked in one action): the command leaves the line in place and mirrors the rest.
            ("sketch.mirror", json!({"entities": entities, "line": line}))
        }
        Mod::Move { x, y, z, angle, copy, three_d } => {
            if crate::sketch_move_ui::enabled(extra) {
                ("sketch.move", crate::sketch_move_ui::parameters(app, inputs, extra, *copy)?)
            } else {
                let entities = entity_ids(app, inputs, 0);
                if entities.is_empty() {
                    return Err("Select the sketch curves or points to move first".into());
                }
                let (dx, dy) = match point_to_point(app, inputs) {
                    Some(d) => (d.x, d.y),
                    None => (value(app, x, ValueKind::Length, "X Distance")?, value(app, y, ValueKind::Length, "Y Distance")?),
                };
                let deg = value(app, angle, ValueKind::Angle, "Angle")?.to_degrees();
                let dz = if *three_d { value(app, z, ValueKind::Length, "Z Distance")? } else { 0.0 };
                if dx.abs() < 1e-9 && dy.abs() < 1e-9 && dz.abs() < 1e-9 && deg.abs() < 1e-9 {
                    return Err("Type a distance or an angle to move by".into());
                }
                let mut p = json!({"entities": entities, "translate": [dx, dy], "angle": deg, "copy": copy});
                if dz.abs() >= 1e-9 {
                    p["z"] = json!(dz);
                }
                if let Some(center) = items(inputs, 1).first().and_then(|sel| point_id(&app.session, sel)) {
                    p["center"] = json!(center);
                }
                ("sketch.move", p)
            }
        }
        Mod::PatternRect {
            count,
            spacing,
            count2,
            spacing2,
            alignment,
            alignment2,
            reversed,
            reversed2,
            distance,
            distance2,
            extent,
            extent2,
            list,
            list2,
            copy_at_end,
            copy_at_end2,
        } => {
            let entities = entity_ids(app, inputs, 0);
            if entities.is_empty() {
                return Err("Select the sketch curves or points to pattern first".into());
            }
            // Only the values a direction's distance type shows are checked here; the command
            // checks the rest (an extent above zero, a spacing that fits it) and says why.
            let n1 = if distance.uses_count() { whole(app, "Quantity", count)? } else { 1 };
            let n2 = if distance2.uses_count() { whole(app, "Quantity 2", count2)? } else { 1 };
            for (distance, n, text, label, zero) in [
                (distance, n1, spacing, "Spacing", "Spacing must be a non-zero number"),
                (distance2, n2, spacing2, "Spacing 2", "Spacing 2 must be a non-zero number"),
            ] {
                if distance.uses_spacing() && (n > 1 || !distance.uses_count()) && length(app, label, text)?.abs() <= 1e-9 {
                    return Err(zero.into());
                }
            }
            for (distance, text, label) in [(distance, extent, "Extent"), (distance2, extent2, "Extent 2")] {
                if distance.uses_extent() {
                    length(app, label, text)?;
                }
            }
            if n1.saturating_mul(n2) > MAX_COPIES as u64 {
                return Err(format!("Quantity and Quantity 2 together must make at most {MAX_COPIES:.0} instances"));
            }
            // The command reads a formula's bare numbers in mm; typed here they are in the design's unit.
            // A direction's values that its distance type doesn't use are not sent, so not checked.
            let paper = app.session.sheet_sketching();
            let in_unit = |label: &str, text: &str| -> Result<String, String> {
                let text = text.trim();
                if paper {
                    return Ok(text.to_string());
                }
                app.session.typed_length_text(text).ok_or_else(|| {
                    let unit = crate::length_input::unit(&app.session.doc);
                    format!("{label}: write the unit of each length in `{text}`, as in `1 {unit}`")
                })
            };
            let spacing = if distance.uses_spacing() { in_unit("Spacing", spacing)? } else { spacing.clone() };
            let spacing2 = if distance2.uses_spacing() { in_unit("Spacing 2", spacing2)? } else { spacing2.clone() };
            let mut p = json!({"entities": entities, "count": count, "spacing": spacing, "count2": count2, "spacing2": spacing2, "alignment": alignment, "alignment2": alignment2, "reversed": reversed, "reversed2": reversed2});
            // The distance types go with the pattern only when one is chosen, or when an edited
            // pattern has to learn it is back to Quantity and Spacing (a key left out keeps its
            // value): a new pattern by Quantity and Spacing is sent as it always was.
            let editing = extra.contains_key("pattern");
            for (k, distance, extent, list, copy_at_end, count_key, spacing_key) in
                [("1", distance, extent, list, copy_at_end, "count", "spacing"), ("2", distance2, extent2, list2, copy_at_end2, "count2", "spacing2")]
            {
                if distance.is_default() && !editing {
                    continue;
                }
                // Only the values the type uses, as the solid pattern's window sends them.
                if let Some(sent) = p.as_object_mut() {
                    if !distance.uses_count() {
                        sent.remove(count_key);
                    }
                    if !distance.uses_spacing() {
                        sent.remove(spacing_key);
                    }
                }
                p[format!("distance{k}")] = json!(distance.as_str());
                if distance.uses_extent() {
                    p[format!("extent{k}")] = json!(in_unit(if k == "1" { "Extent" } else { "Extent 2" }, extent)?);
                }
                if distance.uses_list() {
                    // Each gap with the design's unit made explicit, as the other lengths are sent.
                    let gaps = crate::dialogs::spacing_list_values(&app.session.doc, list);
                    let gaps = gaps.iter().map(|gap| in_unit("Spacing", gap)).collect::<Result<Vec<_>, _>>()?;
                    p[format!("spacing_list{k}")] = json!(gaps);
                }
                p[format!("copy_at_end{k}")] = json!(*copy_at_end && *distance == PatternDistance::SpacingExtent);
            }
            // A picked direction that has no component in the sketch plane is reported rather
            // than quietly replaced by the default.
            for (index, vector_key, line_key) in [(1, "dir", "direction"), (2, "dir2", "direction2")] {
                if let Some(sel) = inputs.get(index).and_then(|i| i.items.first()) {
                    let d = sketch_dir(app, sel).ok_or("The direction must be an axis or a straight sketch curve that lies in the sketch plane")?;
                    p[vector_key] = json!([d.x, d.y]);
                    p[line_key] = match sel {
                        Sel::SketchCurve { id, .. } => json!(id),
                        _ => Value::Null,
                    };
                } else {
                    p[line_key] = Value::Null;
                }
            }
            ("sketch.pattern.rectangular", p)
        }
        Mod::Group { name, free, show, editing } => {
            let scale = if *free { "free" } else { "fixed" };
            if !*editing {
                let curves = group_curve_ids(app, inputs, 0, None);
                if curves.is_empty() {
                    return Err("Select the sketch curves of the group first".into());
                }
                let mut p = json!({"curves": curves, "scale": scale});
                if !name.trim().is_empty() {
                    p["name"] = json!(name.trim());
                }
                if *show {
                    p["show_constraints"] = json!(true);
                }
                if let Some(origin) = picked_point(&app.session, inputs, 1) {
                    p["origin"] = json!(origin);
                }
                ("sketch.group.make", p)
            } else {
                let group = extra.get("group").and_then(Value::as_str).ok_or("Select the group to edit first")?;
                let live = group_members(app, group).ok_or("That group is no longer in the sketch")?;
                // Changes against the members the dialog showed: a member added since stays.
                let shown: Vec<String> = extra.get("members").and_then(|m| serde_json::from_value(m.clone()).ok()).unwrap_or_else(|| live.clone());
                let shown_set: std::collections::HashSet<&str> = shown.iter().map(String::as_str).collect();
                let curves = group_curve_ids(app, inputs, 0, Some(&shown_set));
                if curves.is_empty() {
                    return Err("Select the sketch curves of the group first".into());
                }
                let (live, picked): (std::collections::HashSet<&str>, std::collections::HashSet<&str>) =
                    (live.iter().map(String::as_str).collect(), curves.iter().map(String::as_str).collect());
                let add: Vec<&String> = curves.iter().filter(|c| !shown_set.contains(c.as_str()) && !live.contains(c.as_str())).collect();
                let remove: Vec<&String> = shown.iter().filter(|m| !picked.contains(m.as_str()) && live.contains(m.as_str())).collect();
                ("sketch.group.properties", json!({"scale": scale, "name": name.trim(), "add": add, "remove": remove, "show_constraints": show}))
            }
        }
        Mod::Divide { count } => {
            let curves = curve_ids(&app.session, inputs, 0);
            if curves.is_empty() {
                return Err("Select the curves to divide first".into());
            }
            let v = app.session.doc.eval(count.trim(), ValueKind::Unitless).map_err(|e| format!("Segments: {e}"))?;
            if !v.is_finite() || !(2.0..=DIVIDE_MAX as f64).contains(&v) || (v - v.round()).abs() > 1e-9 {
                return Err(format!("Segments must be a whole number from 2 to {DIVIDE_MAX}"));
            }
            ("sketch.point.divide", json!({"curves": curves, "segments": v.round()}))
        }
        Mod::RebuildSpline { tolerance, points, degree } => {
            let curves = curve_ids(&app.session, inputs, 0);
            let Some(curve) = curves.first() else { return Err("Select the spline to rebuild first".into()) };
            let mut p = json!({ "curve": curve });
            if !tolerance.trim().is_empty() {
                let tol = length(app, "Tolerance", tolerance)?;
                if !(1e-4..=10.0).contains(&tol) {
                    return Err("Tolerance must be from 0.0001 mm to 10 mm".into());
                }
                p["tolerance"] = json!(tol);
            }
            if !points.trim().is_empty() {
                let n = app.session.doc.eval(points.trim(), ValueKind::Unitless).map_err(|e| format!("Points: {e}"))?;
                if !REBUILD_POINTS.contains(&n) || (n - n.round()).abs() > 1e-9 {
                    return Err(format!("Points must be a whole number from {} to {}", REBUILD_POINTS.start(), REBUILD_POINTS.end()));
                }
                p["points"] = json!(n.round() as u64);
            }
            if p.get("tolerance").is_none() && p.get("points").is_none() {
                return Err(REBUILD_NEEDS_A_VALUE.into());
            }
            if *degree > 0 {
                p["degree"] = json!(degree);
            }
            (REBUILD_COMMAND, p)
        }
        Mod::PatternCirc { count, angle, alignment, reversed } => {
            let entities = entity_ids(app, inputs, 0);
            if entities.is_empty() {
                return Err("Select the sketch curves or points to pattern first".into());
            }
            let center = match items(inputs, 1).first() {
                Some(Sel::Vertex { body, point }) if body.is_empty() => {
                    let plane = crate::open_meshing::session_world(&app.session)
                        .sketch(app.session.active_sketch.ok_or("open a sketch first")?)
                        .ok_or("sketch is missing")?
                        .plane;
                    let p = plane.to_local(*point);
                    json!([p.x, p.y])
                }
                _ => json!(picked_point(&app.session, inputs, 1).ok_or("Select the centre the pattern turns around first")?),
            };
            let n = whole(app, "Quantity", count)?;
            if n < 2 {
                return Err("Quantity must be at least 2".into());
            }
            total_angle(app, "Total angle", angle)?;
            (
                "sketch.pattern.circular",
                json!({"entities": entities, "center": center, "count": count, "angle": angle, "alignment": alignment, "reversed": reversed}),
            )
        }
        Mod::Corner { chamfer: false, ctype, size, flip, lead_in, .. } => {
            let corners = corner_ids(app, inputs, 0);
            let lines = line_ids(&app.session, inputs, 0);
            // The engine keeps its millimetre API; bare UI values use the design unit.
            // Keep expressions intact so the radius remains a driving dimension.
            let radius = crate::length_input::expression(&app.session.doc, size, ValueKind::Length);
            let (command, mut p) = match (corners.is_empty(), lines.as_slice()) {
                (true, []) => return Err("select the corners to round first".into()),
                (false, []) => ("sketch.fillet", json!({"points": corners, "radius": radius})),
                // Two lines name their corner even where other lines end at its point (#1824).
                // `end` only matters for two parallel lines, which a half circle joins at the
                // start of the first line, or at its end with "Other end" (#16238).
                (true, [a, b]) => ("sketch.fillet", json!({"a": a, "b": b, "radius": radius, "end": if *flip { "end" } else { "start" }})),
                // More lines round every corner where two of them end (#27497).
                (true, [_, _, _, ..]) => {
                    let points: Vec<Value> = picked_corners(app, &lines, true)?
                        .into_iter()
                        .map(|corner| match corner {
                            PickedCorner::Point(point) => json!(point),
                            PickedCorner::Lines(a, b) => json!({"a": a, "b": b}),
                        })
                        .collect();
                    ("sketch.fillet", json!({"points": points, "radius": radius}))
                }
                _ => return Err("select corner points, or the lines that meet at the corners".into()),
            };
            round_params(&mut p, *ctype, lead_in);
            (command, p)
        }
        Mod::Corner { ctype, size, distance2, angle, flip, .. } => {
            let flipped = *flip && *ctype > 0;
            let mut p = match (corner_ids(app, inputs, 0).as_slice(), line_ids(&app.session, inputs, 0).as_slice()) {
                ([point], []) => corner_ref(app, point, flipped)?,
                // Several corners are cut alike, each flipped as one alone would be.
                (points, []) if !points.is_empty() => {
                    json!({"points": points.iter().map(|point| corner_ref(app, point, flipped)).collect::<Result<Vec<_>, _>>()?})
                }
                // Flip swaps the lines, so `distance` applies to the other leg.
                ([], [a, b]) if flipped => json!({"a": b, "b": a}),
                ([], [a, b]) => json!({"a": a, "b": b}),
                ([], []) => return Err("select the corner to cut first".into()),
                // More lines cut every corner where two of them end (#27497), each flipped as
                // its point would be.
                ([], lines @ [_, _, _, ..]) => json!({"points": picked_corners(app, lines, false)?
                    .into_iter()
                    .map(|corner| match corner {
                        PickedCorner::Point(point) => corner_ref(app, &point, flipped),
                        PickedCorner::Lines(a, b) if flipped => Ok(json!({"a": b, "b": a})),
                        PickedCorner::Lines(a, b) => Ok(json!({"a": a, "b": b})),
                    })
                    .collect::<Result<Vec<_>, _>>()?}),
                _ => return Err("select corner points, or the lines that meet at the corners".into()),
            };
            p["distance"] = json!(corner_size(app, size_label(true, *ctype), size, ValueKind::Length)?);
            match ctype {
                1 => {
                    p["distance2"] = json!(corner_size(app, "Distance 2", distance2, ValueKind::Length)?);
                    ("sketch.chamfer.two_distance", p)
                }
                2 => {
                    // The command takes degrees; an evaluated angle is in radians.
                    p["angle"] = json!(corner_size(app, "Angle", angle, ValueKind::Angle)?.to_degrees());
                    ("sketch.chamfer.distance_angle", p)
                }
                _ => ("sketch.chamfer.equal_distance", p),
            }
        }
        Mod::Equation {
            form,
            coordinates,
            x,
            y,
            z,
            explicit_y,
            explicit_range: [x_start, x_end],
            explicit_range_unit,
            start,
            end,
            tolerance,
            range_unit,
            ..
        } => {
            let (start, end, range_unit) = if *form == 0 { (start, end, range_unit) } else { (x_start, x_end, explicit_range_unit) };
            let filled = |label: &str, text: &str| -> Result<String, String> {
                let text = text.trim();
                if text.is_empty() { Err(format!("{label} is empty")) } else { Ok(text.to_string()) }
            };
            let tol = crate::length_input::eval(&app.session.doc, tolerance.trim(), ValueKind::Length).map_err(|e| format!("Tolerance: {e}"))?;
            if !(tol.is_finite() && (1e-4..=10.0).contains(&tol)) {
                return Err("Tolerance must be from 0.0001 mm to 10 mm".into());
            }
            let system = equation_coordinates(*coordinates);
            let [first, second, third] = formula_labels(system);
            let mut p = json!({"y": if *form == 0 { filled(second, y)? } else { filled("y(x)", explicit_y)? }, "start": filled("Start", start)?, "end": filled("End", end)?, "tolerance": tol});
            if *form == 0 {
                p["x"] = json!(filled(first, x)?);
                p["coordinates"] = json!(system);
                // Empty leaves a new curve on the plane; on an edit it takes the formula away and
                // the curve is a plane curve again, where leaving `z` out would keep it (#12662).
                // Spherical coordinates always take the third formula.
                if !z.trim().is_empty() || system == Coordinates::Spherical {
                    p["z"] = json!(filled(third, z)?);
                } else if extra.contains_key("curve") {
                    p["z"] = json!(null);
                }
            } else {
                p["explicit"] = json!(true);
            }
            p["variable_unit"] = json!(if *range_unit { "range" } else { "number" });
            (if extra.contains_key("curve") { "sketch.equation_curve.edit" } else { "sketch.equation_curve" }, p)
        }
    };
    if let Value::Object(m) = &mut params {
        for (key, value) in extra {
            if !key.starts_with("spatial_") {
                m.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
    Ok(vec![(cmd.to_string(), params)])
}
