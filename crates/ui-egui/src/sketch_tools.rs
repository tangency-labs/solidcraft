//! More interactive sketch tools: projection and other model-pick tools, curve tools (trim,
//! extend, break, offset, fillet, chamfer), multi-pick tools (mirror, patterns, polygon), point
//! tools for free-form curves and slots, text placement, and constraint glyphs. Like `tools`,
//! these are UI state only: every action runs a command.

use crate::i18n::tr_engine_error;
use crate::icons::markers::{glyph_icon, snap_icon};
use crate::ui_kit::BackingTooltipExt as _;
use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::cell::{Cell, RefCell};

use cad_values::{Plane, Vec2, Vec3};
use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::kernel::Continuity;

use crate::SolveApp;
use crate::selection::nearest_glyph;
use crate::tool_modifiers::{Audit, Binding, Match, ModAction, ModifierCombo, Scope, ToolModifiers, Trigger};
use crate::tools::{Kind, Tool};
use crate::viewport::{Hit, Proj, pick_for_tool as pick, sketch_point_at};

const DRAW_SCOPES: &[Scope] = &[Scope::SketchDraw, Scope::SketchDrag];
const NONE: &[Scope] = &[];

const ISOCURVE_ALT: &[Binding] = &[Binding {
    action: ModAction::IsoCurveAlternate,
    defaults: &[ModifierCombo::SHIFT],
    matching: Match::AtLeast,
    trigger: Trigger::Press,
    rebindable: true,
}];

/// Extend: Shift picks the second curve of the two-curve form (`ExtendPair`). Shift does not snap
/// the clicked point to a midpoint here (an empty binding overrides the sketch scopes' one), so the
/// end nearest the click stays where it was clicked.
const EXTEND_BINDINGS: &[Binding] = &[
    Binding { action: ModAction::ExtendPair, defaults: &[ModifierCombo::SHIFT], matching: Match::AtLeast, trigger: Trigger::Press, rebindable: true },
    Binding { action: ModAction::TargetMidpoint, defaults: &[], matching: Match::AtLeast, trigger: Trigger::Live, rebindable: true },
];

/// Per-tool modifier descriptors owned by this host file.
pub const MODIFIERS: &[ToolModifiers] = &[
    ToolModifiers { tool: "sketch.construction_line", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.horizontal", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.vertical", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.angle", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.parallel", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.perpendicular", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.tangent_external", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.tangent_at", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.tangent_two", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.construction_line.bisector", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.project", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.repair_link", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.intersect", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.include_3d", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.fit_curves_to_section", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.isoparametric_curve", scopes: NONE, bindings: ISOCURVE_ALT, audit: Audit::Implemented },
    ToolModifiers { tool: "inspect.curvature_comb", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "inspect.minimum_radius", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "inspect.center_of_mass", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "inspect.isocurve", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "inspect.control_net", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "canvas.insert", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "canvas.decal", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.trim", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.extend", scopes: NONE, bindings: EXTEND_BINDINGS, audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.break", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.line.midpoint", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.arc.tangent", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.ellipse", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.conic", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.slot.center_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.slot.arc_three_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.slot.arc_center", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.spline.fit_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.spline.control_point", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.spline.control_point_5", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.text", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.edit_text", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.blend_curve", scopes: DRAW_SCOPES, bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.constraint.curvature", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.circle.two_tangent", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.circle.three_tangent", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constrainer", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.constraint.polygon", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.centerline", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    // Shift or Ctrl adds a face to those projected onto, as it adds to the selection (#41886).
    ToolModifiers { tool: "sketch.project_to_surface", scopes: &[Scope::Selection], bindings: &[], audit: Audit::Implemented },
    ToolModifiers { tool: "sketch.intersection_curve", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
    ToolModifiers { tool: "sketch.spun_profile", scopes: NONE, bindings: &[], audit: Audit::VerifiedNoOp },
];

thread_local! {
    /// Shift held this frame.
    static SHIFT: Cell<bool> = const { Cell::new(false) };
    /// Extend's two-curve chord (`ModAction::ExtendPair`) held this frame.
    static EXTEND_PAIR: Cell<bool> = const { Cell::new(false) };
    /// A key that adds to the selection (`ModAction::SelectAdd` or `SelectToggle`) held this frame,
    /// for Project to Surface's faces (#41886).
    static ADD_FACE: Cell<bool> = const { Cell::new(false) };
    /// Glyphs drawn this frame (constraint id, screen centre) and the selected one.
    static GLYPHS: RefCell<Vec<(String, Pos2)>> = const { RefCell::new(Vec::new()) };
    /// The side of the glyphs drawn this frame (screen pixels), for [`glyph_at`] (#10794).
    /// Fix glyphs drawn this frame for geometry fixed by its own flag (its id, screen centre).
    /// They stand for no constraint, so they stay apart from `GLYPHS`, whose ids a click or a
    /// box selection picks as constraints.
    static FIXED_GLYPHS: RefCell<Vec<(String, Pos2)>> = const { RefCell::new(Vec::new()) };
    static GLYPH_PX: Cell<f32> = const { Cell::new(GLYPH) };
    /// The glyph centres (constraint and fixed) each view drew last, by window and canvas: a
    /// second Model window draws its own, at its own camera, and Automatic placement in one view
    /// must not avoid the other's (#29997 review). A few views at most; the oldest is dropped.
    static GLYPHS_BY_VIEW: RefCell<Vec<(GlyphView, Vec<Pos2>)>> = const { RefCell::new(Vec::new()) };
    static PICKED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Simulated break-off Coincident glyph shown when hovering a shared endpoint of a selected curve.
    static DETACH_PREVIEW: RefCell<Option<DetachPreview>> = const { RefCell::new(None) };
    /// Active automatic constraint/snap badges and target entities at the cursor.
    static SNAP: RefCell<Option<SnapState>> = const { RefCell::new(None) };
    /// The point-cloud sample the cursor snapped to (#14352): the measured sample, where it
    /// projects onto the sketch plane, and how far off the plane it lies, for the snap feedback.
    static CLOUD_SNAP: Cell<Option<solidcraft_engine::point_cloud_pick::SketchProjection>> = const { Cell::new(None) };
    /// Set while a sketch point query places something other than drawn geometry (pasted
    /// geometry, a dimension's text): a point-cloud sample takes no snap then (#14352).
    static NO_CLOUD_SNAP: Cell<bool> = const { Cell::new(false) };
    /// The comb tool's options: comb length (a multiplier on the automatic length) and teeth.
    static COMB_OPTIONS: Cell<CombOptions> = const { Cell::new(CombOptions::DEFAULT) };
    /// Project to Surface's direction (#6994): along this sketch's normal (false, the default) or
    /// along the normal of each curve's own sketch (true).
    static SURFACE_ALONG_CURVES: Cell<bool> = const { Cell::new(false) };
    /// Project to Surface's Past Edge (#34823): a curve that runs past the face's edge goes on
    /// along the face's surface continued (true) or stops at the edge (false, the default).
    static SURFACE_PAST_EDGE: Cell<bool> = const { Cell::new(false) };
    /// The points that snap lined the cursor up with, and where it went (#7828).
    static LINED: RefCell<Option<(Vec2, Vec<Lined>)>> = const { RefCell::new(None) };
    /// The points so far of the tool whose click is running, whether it is the Line tool, and
    /// whether it is the 3-Point Arc waiting for its third point: a click takes the tool out of
    /// the app while it runs, and must place what the hover showed. None outside a click, so a
    /// paste or a pick after the tool has ended takes no inference from its points (#29526).
    static TOOL: RefCell<Option<(Vec<Vec2>, bool, bool)>> = const { RefCell::new(None) };
    /// The image file a Canvas or Decal tool places.
    static IMAGE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The face a Canvas or Decal click was refused on, when a fixed plane would do.
    static FIXED_OFFER: RefCell<Option<FixedOffer>> = const { RefCell::new(None) };
    /// The link the Repair Link tool gives a new source.
    static REPAIR: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The tool finished its job with this click and ends.
    static ENDED: Cell<bool> = const { Cell::new(false) };
    /// Analysis markers shown while an analysis tool is active: (where, label).
    static MARKS: RefCell<Vec<(Vec3, String)>> = const { RefCell::new(Vec::new()) };
    /// Center of Mass has just started: measure everything on the next frame.
    static DEFERRED: Cell<bool> = const { Cell::new(false) };
    /// A Trim drag: the pieces its path would remove (sketch polylines), and where the path's
    /// last point is on screen.
    static TRIM_REMOVED: RefCell<Vec<Vec<Vec2>>> = const { RefCell::new(Vec::new()) };
    static TRIM_LAST: Cell<Option<Pos2>> = const { Cell::new(None) };
}

/// Screen distance the pointer moves before a Trim drag's path takes another point.
const TRIM_STEP_PX: f32 = 4.0;

/// The sketch-plane position under screen position `pos`.
fn on_sketch_plane(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Vec2> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(active_sketch(app)?)?;
    let (o, d) = proj.ray(pos);
    ss.plane.intersect_ray(o, d).map(|w| ss.plane.to_local(w))
}

/// A piece is selected on the side of its boundary under the cursor. Drawing snaps can move
/// a click across that boundary, so both hover and click use the pointer's plane position.
pub(super) fn tool_point_at(app: &SolveApp, proj: &Proj, pos: Pos2, cmd: Option<&str>) -> Option<(Vec2, Option<String>)> {
    if matches!(cmd, Some("sketch.break" | "sketch.trim")) {
        on_sketch_plane(app, proj, pos).map(|p| (p, None))
    } else {
        sketch_point_at(app, proj, pos)
    }
}

/// Clicking the selected curve's endpoint with Break can detach it from its neighbour.
fn picked_shared_end(app: &SolveApp, curve: &str, hits: &[Hit]) -> Option<Vec2> {
    let sid = active_sketch(app)?;
    let at = hits.iter().find_map(|hit| match hit {
        Hit::SketchPoint { sketch, at, .. } if *sketch == sid => Some(*at),
        _ => None,
    })?;
    let solve = solved_sketch(app, sid)?;
    let sk = &solve.sketch;
    solidcraft_engine::cmd::break_shared_end(sk, sk.curve_index(curve)?, at).map(|_| at)
}

/// A press and drag with Trim draws a path from `press`; true when it started one. Each piece
/// the path crosses is trimmed when it is let go (`sketch.trim.path`).
pub fn trim_drag_start(app: &mut SolveApp, proj: &Proj, press: Pos2) -> bool {
    let Some(q) = on_sketch_plane(app, proj, press) else { return false };
    let Some(tool) = app.tool.as_mut().filter(|t| t.cmd == "sketch.trim") else { return false };
    tool.pts = vec![(q, None)];
    TRIM_LAST.with(|c| c.set(Some(press)));
    TRIM_REMOVED.with(|r| r.borrow_mut().clear());
    true
}

/// The Trim drag's path reaches `pos`: the pieces it would remove light up (a dry run of the
/// command the release runs).
pub fn trim_drag_to(app: &mut SolveApp, proj: &Proj, pos: Pos2) {
    if TRIM_LAST.with(Cell::get).is_some_and(|last| last.distance(pos) < TRIM_STEP_PX) {
        return;
    }
    let Some(q) = on_sketch_plane(app, proj, pos) else { return };
    let Some(tool) = app.tool.as_mut().filter(|t| t.cmd == "sketch.trim" && !t.pts.is_empty()) else { return };
    if tool.pts.len() >= TRIM_PATH_MAX {
        return;
    }
    tool.pts.push((q, None));
    TRIM_LAST.with(|c| c.set(Some(pos)));
    let points: Vec<[f64; 2]> = tool.pts.iter().map(|p| [p.0.x, p.0.y]).collect();
    let removed = app
        .session
        .execute("sketch.trim.path", &json!({"points": points, "dry_run": true}))
        .map(|v| {
            v["removed"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|piece| piece.as_array().into_iter().flatten().filter_map(solidcraft_engine::params::vec2).collect())
                .collect()
        })
        .unwrap_or_default();
    TRIM_REMOVED.with(|r| *r.borrow_mut() = removed);
}

/// The Trim drag is let go at `pos`: the path takes it as its last point even when it is
/// closer than a step to the one before, once the path has left the press (a press that never
/// moved a step away stays a click).
pub fn trim_drag_release_at(app: &mut SolveApp, proj: &Proj, pos: Pos2) {
    let left_press = app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.trim" && t.pts.len() >= 2);
    if left_press && TRIM_LAST.with(Cell::get) != Some(pos) {
        TRIM_LAST.with(|c| c.set(None));
    }
    trim_drag_to(app, proj, pos);
}

/// Most points a Trim drag's path keeps (the command's limit).
const TRIM_PATH_MAX: usize = 2_000;

/// The Trim drag is let go: trim every piece its path crossed, in one undo step. False when the
/// path crossed nothing (the caller takes the release as a click).
pub fn trim_drag_end(app: &mut SolveApp) -> bool {
    TRIM_LAST.with(|c| c.set(None));
    let crossed = TRIM_REMOVED.with(|r| !std::mem::take(&mut *r.borrow_mut()).is_empty());
    let Some(tool) = app.tool.as_mut().filter(|t| t.cmd == "sketch.trim") else { return false };
    let points: Vec<[f64; 2]> = std::mem::take(&mut tool.pts).iter().map(|p| [p.0.x, p.0.y]).collect();
    if !crossed || points.len() < 2 {
        return false;
    }
    let _ = app.run("sketch.trim.path", json!({"points": points}));
    true
}

/// Run an analysis and keep its result as a marker.
fn analysis(app: &mut SolveApp, cmd: &str, p: Value) {
    let Ok(v) = app.run(cmd, p) else { return };
    let mark = match cmd {
        "inspect.center_of_mass" => v3(&v["center"]).map(|c| (c, center_label(app, c))),
        _ => v3(&v["at"]).zip(v["min_radius"].as_f64()).map(|(c, r)| (c, format!("R min {}", crate::prefs::show_mm(app, r, 1)))),
    };
    if let Some(m) = mark {
        MARKS.with(|k| k.borrow_mut().push(m));
    } else if cmd == "inspect.minimum_radius" {
        // A refused reading is not a straight face (#36576).
        if v["unmeasured"].as_u64().is_some_and(|n| n > 0) {
            app.set_status(tr!(app, "ui.minimum_radius_unmeasured").to_string(), true);
        } else {
            app.set_status(tr!(app, "inspect.status.minimum_radius_straight").to_string(), false);
        }
    }
}

/// Mass Center's marker label: the centre's coordinates in the design's units, written as
/// Design Properties writes them.
fn center_label(app: &SolveApp, c: Vec3) -> String {
    let at = |v: f64| crate::prefs::show_mm_bare(app, v);
    let unit = crate::prefs::unit_scale(&app.session.doc.units).1;
    format!("Center of mass ({}, {}, {}) {unit}", at(c.x), at(c.y), at(c.z))
}

/// The message id of the class a seam whose highest order met is `order` reads as: a gap, a
/// crease (G0 only), or the word of its order (Tangent … Smooth curvature change).
pub(crate) fn order_class(order: Option<Continuity>) -> &'static str {
    match order {
        None => "ui.continuity_gap",
        Some(Continuity::G0) => "ui.continuity_crease",
        Some(g) => g.label_id(),
    }
}

/// The measure a seam of `order` fails the next order on: its reply key, symbol and unit.
fn next_measure(order: Continuity) -> Option<(&'static str, &'static str, &'static str)> {
    match order {
        Continuity::G1 => Some(("curvature_jump_per_mm", "\u{394}k", "/mm")),
        Continuity::G2 => Some(("curvature_change_jump_per_mm2", "\u{394}k\u{2032}", "/mm\u{b2}")),
        Continuity::G3 => Some(("curvature_change_rate_jump_per_mm3", "\u{394}k\u{2033}", "/mm\u{b3}")),
        Continuity::G0 | Continuity::G4 => None,
    }
}

/// A seam from an `inspect.continuity` reply as a marker label: its class in words and the
/// measure that keeps it from the next order (the gap, the angle between the faces' normals, or
/// the jump of the curvature, of its change, or of that change's rate).
fn continuity_label(app: &SolveApp, seam: &Value) -> String {
    let deg = |key: &str| seam[key]["value"].as_f64().map(|x| format!("{x:.3}\u{b0}")).unwrap_or_default();
    let order = seam["order"].as_str().and_then(Continuity::parse);
    let class = solidcraft_ui_text::tr_by_id(order_class(order));
    match order {
        None => format!("{class} {}", seam["gap_mm"]["value"].as_f64().map(|g| crate::prefs::show_mm(app, g, 1)).unwrap_or_default()),
        Some(g) => {
            let next = next_measure(g)
                .and_then(|(key, symbol, unit)| seam[key]["value"].as_f64().map(|x| format!(" {symbol} {x:.4}{unit}")))
                .unwrap_or_default();
            format!("{class} {}{next}", deg("normal_angle_deg"))
        }
    }
}

/// Analysis markers: a target with its label.
fn marks(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if !app.tool.as_ref().is_some_and(|t| matches!(t.cmd, "inspect.minimum_radius" | "inspect.center_of_mass" | "inspect.continuity")) {
        MARKS.with(|m| m.borrow_mut().clear());
        return;
    }
    let tk = solidcraft_theme::Tokens::get();
    MARKS.with(|m| {
        for (at, label) in m.borrow().iter() {
            let Some(q) = proj.to_screen(*at) else { continue };
            painter.circle(q, 6.0, tk.panel.gamma_multiply(0.8), Stroke::new(1.6, tk.accent));
            painter.line_segment([q - egui::vec2(10.0, 0.0), q + egui::vec2(10.0, 0.0)], Stroke::new(1.2, tk.accent));
            painter.line_segment([q - egui::vec2(0.0, 10.0), q + egui::vec2(0.0, 10.0)], Stroke::new(1.2, tk.accent));
            let r = painter.text(
                q + egui::vec2(12.0, -12.0),
                egui::Align2::LEFT_BOTTOM,
                label,
                egui::FontId::proportional(solidcraft_theme::Tokens::get().font_body),
                tk.text,
            );
            painter.rect_filled(r.expand(3.0), tk.radius_sm.saturating_sub(1), tk.panel.gamma_multiply(0.85));
            painter.text(
                q + egui::vec2(12.0, -12.0),
                egui::Align2::LEFT_BOTTOM,
                label,
                egui::FontId::proportional(solidcraft_theme::Tokens::get().font_body),
                tk.text,
            );
        }
    });
}

/// Commands that start with a step of their own: Canvas and Decal ask for the image first,
/// Edit Canvas opens the canvas panel. False when the command should not go on.
pub fn start_hook(app: &mut SolveApp, id: &str) -> bool {
    if id == "inspect.section" && app.preferences.viewport_section_status && !app.session.section.is_empty() {
        let _ = app.run(id, json!({"clear":true}));
        return false;
    }
    if id == "sketch.intersect"
        && let Some(dialog) = crate::dialogs::Dialog::for_command(app, id)
    {
        if dialog.wants_picks() && app.session.has_selection() {
            let _ = app.session.execute("select.clear", &json!({}));
        }
        app.dialog = Some(dialog);
        return false;
    }
    if id == "sketch.edit_text"
        && let Some(dialog) = crate::dialogs::Dialog::for_command(app, id)
    {
        app.dialog = Some(dialog);
        return false;
    }
    // Surface analyses toggle: a second click turns the same one off.
    use solidcraft_engine::SurfaceAnalysis as A;
    let same = match (id, app.session.analysis) {
        ("inspect.zebra", Some(A::Zebra { .. })) => Some(true),
        ("inspect.draft", Some(A::Draft { .. })) => Some(true),
        ("inspect.overhang", Some(A::Overhang { .. })) => Some(true),
        ("inspect.curvature_map", Some(A::Curvature { .. })) => Some(true),
        ("inspect.environment_map", Some(A::Environment)) => Some(true),
        ("inspect.accessibility", Some(A::Access { .. })) => Some(true),
        ("inspect.thickness", Some(A::Thickness { .. })) => Some(true),
        (
            "inspect.zebra"
            | "inspect.draft"
            | "inspect.overhang"
            | "inspect.curvature_map"
            | "inspect.environment_map"
            | "inspect.accessibility"
            | "inspect.thickness",
            _,
        ) => Some(false),
        _ => None,
    };
    if let Some(on) = same {
        let p = if on { json!({"clear": true}) } else { json!({}) };
        if app.run(id, p).is_ok() {
            let status = if on { tr!(app, "inspect.status.analysis_off") } else { tr!(app, "inspect.status.analysis_on") };
            app.set_status(status.to_string(), false);
        }
        return false;
    }
    if id == "inspect.continuity" {
        // Every edge of the shown bodies at once; the tool stays for clicking single edges. With
        // seams shaded, the button turns the analysis off.
        MARKS.with(|m| m.borrow_mut().clear());
        if !app.session.continuity.is_empty() {
            if app.run(id, json!({"clear": true})).is_ok() {
                app.set_status(tr!(app, "inspect.status.analysis_off").to_string(), false);
            }
            return false;
        }
        let Ok(v) = app.run(id, json!({})) else { return false };
        let summary = &v["summary"];
        // Each class in the legend's words, best first.
        let gaps = summary["gap"].as_u64().filter(|n| *n > 0).map(|n| format!("{n} {}", solidcraft_ui_text::tr_by_id(order_class(None))));
        let counts: Vec<String> = Continuity::ALL
            .into_iter()
            .rev()
            .filter_map(|g| {
                summary["orders"][g.as_str()]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .map(|n| format!("{n} {}", solidcraft_ui_text::tr_by_id(order_class(Some(g)))))
            })
            .chain(gaps)
            .collect();
        let counts = counts.join(", ");
        app.set_status(tr!(app, "inspect.status.continuity", counts = &counts).to_string(), false);
        return true;
    }
    if id == "inspect.curvature_comb" {
        // With combs shown the button turns the analysis off; otherwise it turns it on (any other
        // view analysis off) and the tool combs the curves clicked.
        if app.session.comb.is_some() {
            if app.run(id, json!({"clear": true})).is_ok() {
                app.set_status(tr!(app, "inspect.status.analysis_off").to_string(), false);
            }
            return false;
        }
        comb(app, json!({}));
        return app.session.comb.is_some();
    }
    if id == "inspect.isocurve" && !app.session.isocurves.is_empty() {
        // With curves shown, the button turns the analysis off; otherwise the tool picks faces.
        if app.run(id, json!({"clear": true})).is_ok() {
            app.set_status(tr!(app, "inspect.status.analysis_off").to_string(), false);
        }
        return false;
    }
    if id == "inspect.control_net" && !app.session.control_nets.is_empty() {
        // With nets shown, the button turns them off; otherwise the tool picks faces.
        if app.run(id, json!({"clear": true})).is_ok() {
            app.set_status(tr!(app, "inspect.status.analysis_off").to_string(), false);
        }
        return false;
    }
    if id == "inspect.center_of_mass" {
        // The whole model at once; the tool stays for picking single bodies.
        MARKS.with(|m| m.borrow_mut().clear());
        DEFERRED.with(|d| d.set(true));
        return true;
    }
    if id == "canvas.edit" {
        // The browser's canvas panel (one panel for canvases). A canvas picked in the Browser
        // is the one to edit, not just the first one (#16518).
        let picked = app.tree.picked_canvases.last().copied();
        let target = picked.or_else(|| app.session.doc.canvases.first().map(|c| c.id));
        if let Some(c) = target {
            app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(app, c, false));
        }
        return false;
    }
    if !matches!(id, "canvas.insert" | "canvas.decal") {
        return true;
    }
    let command = id.to_string();
    // Offer the image types first: the default Open filter lists only designs and meshes. An SVG
    // is drawn into a PNG as the command inserts it.
    app.pick_open_for(&["png", "jpg", "jpeg", "svg"], move |app, path| {
        if let Some(path) = path {
            start_image_placement(app, &command, path);
        }
    });
    false
}

/// Whether `path` names an image the Canvas tool takes (PNG or JPEG, by its extension).
pub(crate) fn is_canvas_image(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Start placing image `path` with `command` (Canvas or Decal), as when it is chosen in the
/// tool's file dialog: the next click on a plane or face (or the sketch plane) places it.
/// Home closes, since the click needs the viewport (a picture can be dropped on Home).
pub(crate) fn start_image_placement(app: &mut SolveApp, command: &str, path: String) {
    app.home.open = false;
    IMAGE.with(|i| *i.borrow_mut() = Some(path));
    FIXED_OFFER.with(|offer| *offer.borrow_mut() = None);
    app.last_command = solidcraft_engine::find_command(command).map(|spec| (spec.id.into(), spec.label.into()));
    app.tool = crate::tools::Tool::for_command(command);
}

/// A face the running Canvas or Decal tool was refused on because it can't keep an attachment:
/// the Sketch panel offers "Use fixed plane" for it, as Create Sketch's window does (#37893).
struct FixedOffer {
    cmd: &'static str,
    /// The face pick as it was sent, and where it was clicked.
    plane: Value,
    at: Vec3,
    /// The design and its model as they were then: the pick's face index is good only for them.
    design: (String, u64),
}

fn offer_design(app: &SolveApp) -> (String, u64) {
    (app.session.document_id.clone(), app.session.model_revision())
}

/// Whether the running Canvas or Decal tool was refused on a face it can take as a fixed plane.
pub(crate) fn fixed_plane_offered(app: &SolveApp) -> bool {
    let Some(tool) = &app.tool else { return false };
    FIXED_OFFER.with(|offer| offer.borrow().as_ref().is_some_and(|offer| offer.cmd == tool.cmd && offer.design == offer_design(app)))
}

/// "Use fixed plane": place the image on the refused face's plane as it is now.
pub(crate) fn place_on_fixed_plane(app: &mut SolveApp) {
    if !fixed_plane_offered(app) {
        return;
    }
    let Some(FixedOffer { cmd, mut plane, at, .. }) = FIXED_OFFER.with(|offer| offer.borrow_mut().take()) else { return };
    if let Some(pick) = plane.as_object_mut() {
        pick.insert("fixed".into(), json!(true));
    }
    place_image(app, cmd, plane, at);
}

/// Place the Canvas or Decal tool's image on `plane` where it was clicked, and end the tool. On a
/// face that can't keep an attachment the tool stays on and "Use fixed plane" is offered; the offer
/// stays when it was used and refused, for another try.
fn place_image(app: &mut SolveApp, cmd: &'static str, mut plane: Value, at: Vec3) {
    FIXED_OFFER.with(|offer| *offer.borrow_mut() = None);
    let Some(path) = IMAGE.with(|i| i.borrow().clone()) else { return };
    // On the plane of the sketch being edited, the image follows a construction rectangle
    // drawn around it in that sketch (#18405), when the tool's option in the Sketch Palette
    // asks for it (`sketch_palette`, "Frame the image in the sketch"). The engine
    // decides whether the image lies on that plane ("auto"); off it, the image is free.
    // With no sketch open, the image is framed in a new sketch on its own plane (true).
    let frame = app.preferences.frame_images_in_sketch.then(|| if app.session.active_sketch.is_some() { json!("auto") } else { json!(true) });
    let on_face = plane.get("face").is_some();
    let mut p = if cmd == "canvas.decal" {
        json!({"path": path, "face": if on_face { plane.clone() } else { Value::Null }})
    } else {
        json!({"path": path, "plane": plane.clone(), "at": [at.x, at.y, at.z]})
    };
    if let (Some(frame), Some(o)) = (frame, p.as_object_mut()) {
        o.insert("frame".into(), frame);
    }
    let used = plane.get("fixed").is_some();
    let said = app.notice_frame.status_revision;
    match app.run(cmd, p) {
        Ok(v) => {
            IMAGE.with(|i| *i.borrow_mut() = None);
            app.tool = None;
            // A framed image is placed and sized by its rectangle's constraints, not the card.
            if let Some(id) = v.get("canvas").and_then(solidcraft_engine::doc::ids::ObjectId::from_json).filter(|_| v.get("frame").is_none()) {
                app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(app, id, false));
            }
        }
        Err(error) => {
            if on_face && (used || crate::dialogs::names_fixed_plane(&error)) {
                if let Some(pick) = plane.as_object_mut() {
                    pick.remove("fixed");
                }
                let design = offer_design(app);
                FIXED_OFFER.with(|offer| *offer.borrow_mut() = Some(FixedOffer { cmd, plane, at, design }));
            }
            // `SolveApp::run` reports what a command refuses, but not that a file operation is in
            // progress, which it says before the command runs.
            if app.notice_frame.status_revision == said {
                app.set_status(error, true);
            }
        }
    }
}

fn v3(v: &Value) -> Option<Vec3> {
    Some(Vec3::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?))
}

/// The Curvature Comb tool's options: how long the teeth are, as a multiple of the automatic
/// length (`inspect.curvature_comb`'s `length`), and how many each comb has (`density`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CombOptions {
    pub length: f64,
    pub teeth: usize,
}

impl CombOptions {
    const DEFAULT: CombOptions = CombOptions { length: 1.0, teeth: 40 };
    const LENGTH: std::ops::RangeInclusive<f64> = 0.25..=8.0;
    const TEETH: std::ops::RangeInclusive<usize> = 4..=200;
}

/// The comb tool's options now.
pub(crate) fn comb_options() -> CombOptions {
    COMB_OPTIONS.with(Cell::get)
}

/// The combs shown, each as its teeth (foot, tip).
#[cfg(test)]
pub(crate) fn shown_combs(app: &SolveApp) -> Vec<Vec<[Vec3; 2]>> {
    app.session.comb().map(|v| v.teeth.clone()).unwrap_or_default()
}

/// Comb `picks` (the comb command's parameters for curves or edges; none: draw those shown
/// again) beside the combs already shown, every comb at one scale with the tool's options. A
/// failure leaves those shown as they were (the status line says why).
fn comb(app: &mut SolveApp, picks: Value) {
    let options = comb_options();
    let mut params = picks;
    params["add"] = json!(true);
    params["density"] = json!(options.teeth);
    params["length"] = json!(options.length);
    let _ = app.run("inspect.curvature_comb", params);
}

/// Change the comb tool's options and draw the combs shown again with them.
pub(crate) fn set_comb_options(app: &mut SolveApp, options: CombOptions) {
    let options = CombOptions {
        length: options.length.clamp(*CombOptions::LENGTH.start(), *CombOptions::LENGTH.end()),
        teeth: options.teeth.clamp(*CombOptions::TEETH.start(), *CombOptions::TEETH.end()),
    };
    if COMB_OPTIONS.with(|o| o.replace(options)) == options {
        return;
    }
    if app.session.comb.is_some() {
        comb(app, json!({}));
    }
}

/// The comb tool's options at the top left of the free viewport while it runs (the analysis and
/// continuity legends keep the lower left): Comb length and Teeth. Changing either draws the
/// combs shown again.
fn comb_options_card(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj) {
    if app.tool.as_ref().map(|t| t.cmd) != Some("inspect.curvature_comb") {
        return;
    }
    let tk = solidcraft_theme::Tokens::get();
    let available = crate::shell::workspace_content(app, crate::shell::content_rect(app, proj.rect));
    let width = tk.form_card_width.min(available.width() - 2.0 * tk.space_16).max(0.0);
    let mut options = comb_options();
    let (length_tip, teeth_tip) = (tr!(app, "ui.comb_length_tip").to_string(), tr!(app, "ui.comb_teeth_tip").to_string());
    let shown = crate::ui_kit::Container::new(ctx, crate::ui_kit::Surface::Canvas)
        .area(egui::Id::unique("sc_comb_options"))
        .fixed_pos(available.left_top() + egui::vec2(tk.space_16, tk.space_16))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            crate::ui_kit::Container::popup_frame(ui.style()).fill(tk.dialog_body).inner_margin(tk.space_8).show(ui, |ui| {
                crate::ui_kit::scope(ui, |ui| {
                    ui.set_width(width);
                    let length = crate::ui_kit::row(ui, "ui.comb_length", |ui| {
                        let format = |v: f64| format!("{v:.2}\u{d7}");
                        crate::ui_kit::slider(
                            ui,
                            &mut options.length,
                            CombOptions::LENGTH,
                            crate::ui_kit::Slider { step: Some(0.25), format, ..Default::default() },
                        )
                    });
                    length.backing_on_hover_text(&length_tip);
                    let teeth = crate::ui_kit::row(ui, "ui.comb_teeth", |ui| {
                        crate::ui_kit::slider(
                            ui,
                            &mut options.teeth,
                            CombOptions::TEETH,
                            crate::ui_kit::Slider { integer: true, format: |v| format!("{v:.0}"), ..Default::default() },
                        )
                    });
                    teeth.backing_on_hover_text(&teeth_tip);
                });
            });
        });
    crate::scenario::publish_rect("comb_options", shown.response.rect);
    set_comb_options(app, options);
}

/// Whether Project to Surface projects along the normal of each curve's own sketch.
pub(crate) fn surface_along_curves() -> bool {
    SURFACE_ALONG_CURVES.with(Cell::get)
}

/// Set Project to Surface's direction: along each curve's own sketch (true) or this sketch.
pub(crate) fn set_surface_along_curves(along: bool) {
    SURFACE_ALONG_CURVES.with(|c| c.set(along));
}

/// Whether Project to Surface continues a curve past the face's edge on the face's surface.
pub(crate) fn surface_past_edge() -> bool {
    SURFACE_PAST_EDGE.with(Cell::get)
}

/// Why Past Edge does not work with the picks, in words, where the command refuses it for them:
/// it takes whole sketch curves.
pub(crate) fn surface_past_edge_refusal<'a>(app: &'a SolveApp, tool: &Tool) -> Option<&'a str> {
    let whole = |source: &Sel| match source {
        Sel::Feature { .. } => true,
        Sel::Profile { sketch, index } => {
            solved_sketch(app, *sketch).is_some_and(|ss| ss.profiles.get(*index).is_some_and(|profile| profile.whole_curve_boundaries().is_some()))
        }
        _ => false,
    };
    (!tool.surface.sources.iter().all(whole)).then(|| tr!(app, "sketch.surface.past_edge_whole_curves"))
}

/// Set Project to Surface's Past Edge: continue curves past the face's edge (true) or stop there.
pub(crate) fn set_surface_past_edge(past: bool) {
    SURFACE_PAST_EDGE.with(|c| c.set(past));
}

/// Curvature combs (`Session::comb`): teeth and the envelope through their tips.
fn combs(app: &mut SolveApp, painter: &egui::Painter, proj: &Proj) {
    if app.session.comb.is_none() {
        return;
    }
    // The cached teeth are in world space and can be stale on moving bodies. Skip them
    // on GPU motion frames so drawing needs no CPU placement or sampling until motion ends.
    if crate::viewport::joint_motions::world(app).is_some() {
        return;
    }
    // The teeth are the design's: not while a value is typed and the sketch is drawn at it.
    if crate::dim_view::preview_world(app).is_some() {
        return;
    }
    let Some(shown) = app.session.comb() else { return };
    // A message with an Undo button stays until it is read: the notice waits for it.
    if !app.status_undo
        && let Some(issues) = shown.take_notice()
    {
        let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
        let message = issues.iter().map(|issue| issue.message(locale)).collect::<Vec<_>>().join(" ");
        app.set_localized_status(message, true);
    }
    let tk = solidcraft_theme::Tokens::get();
    for comb in &shown.teeth {
        let mut tips: Vec<Pos2> = Vec::new();
        for [a, b] in comb {
            let (Some(p), Some(q)) = (proj.to_screen(*a), proj.to_screen(*b)) else { continue };
            painter.line_segment([p, q], Stroke::new(1.0, tk.comb_teeth));
            tips.push(q);
        }
        painter.add(egui::Shape::line(tips, Stroke::new(1.4, tk.comb_envelope)));
    }
}

/// A point the cursor lined up with while drawing (#7828): its sketch point id (none for a point
/// of the shape being drawn, not in the sketch yet), where it is, and the axis the cursor
/// shares with it: level (`horizontal`, the same y) or plumb (the same x).
#[derive(Clone, Debug, PartialEq)]
pub struct Lined {
    pub id: Option<String>,
    pub at: Vec2,
    pub horizontal: bool,
}

/// The points the cursor can line up with: the sketch's visible points on screen (line ends,
/// centres, standalone points, the origin) and the shape's own points so far.
fn align_targets(proj: &Proj, sk: &solidcraft_engine::sketch::Sketch, plane: &cad_values::Plane, own: &[Vec2]) -> Vec<(Option<String>, Vec2)> {
    let visible = solidcraft_engine::view::SketchPointVisibility::new(sk);
    let on_screen = |p: Vec2| proj.to_screen(plane.to_world(p)).is_some_and(|q| proj.rect.contains(q));
    let mut out: Vec<(Option<String>, Vec2)> =
        sk.points.iter().filter(|p| visible.takes(p) && on_screen(p.pos)).map(|p| (Some(p.id.clone()), p.pos)).collect();
    out.extend(own.iter().map(|p| (None, *p)));
    out
}

/// The nearest point level with `lp` (within `tol` across, more than `tol` along) and the
/// nearest plumb with it, each on its own axis, as a dragged point lines up (`drag_snap::find`).
pub(crate) fn line_up(points: &[(Option<String>, Vec2)], lp: Vec2, tol: f64) -> (Option<Lined>, Option<Lined>) {
    let (mut level, mut plumb): (Option<(f64, Lined)>, Option<(f64, Lined)>) = (None, None);
    for (id, p) in points {
        let (dx, dy) = ((lp.x - p.x).abs(), (lp.y - p.y).abs());
        if dy < tol && dx > tol && level.as_ref().is_none_or(|l| dy < l.0) {
            level = Some((dy, Lined { id: id.clone(), at: *p, horizontal: true }));
        }
        if dx < tol && dy > tol && plumb.as_ref().is_none_or(|l| dx < l.0) {
            plumb = Some((dx, Lined { id: id.clone(), at: *p, horizontal: false }));
        }
    }
    (level.map(|l| l.1), plumb.map(|l| l.1))
}

/// What the last snap lined a point placed at `at` up with (#7828).
pub(crate) fn lined_at(at: Vec2) -> Vec<Lined> {
    LINED.with(|l| l.borrow().as_ref().filter(|(p, _)| p.dist(at) < 1e-9).map(|(_, lined)| lined.clone()).unwrap_or_default())
}

/// The active sketch's point ids, to tell the points a command makes from those it had.
pub(crate) fn point_ids(app: &SolveApp) -> Vec<String> {
    let st = crate::open_meshing::session_world(&app.session);
    app.session.active_sketch.and_then(|id| st.sketch(id)).map(|ss| ss.sketch.points.iter().map(|p| p.id.clone()).collect()).unwrap_or_default()
}

/// Once a shape is made (#7828): each new point that was placed lined up with a sketch point
/// (`placed`, the shape's points) stays level or plumb with it. Only what the sketch doesn't
/// already have is added, in the shape's undo step.
pub(crate) fn constrain_lined(app: &mut SolveApp, tool: &mut Tool, placed: &[Vec2], before: &[String]) {
    let lined = std::mem::take(&mut tool.lined);
    let new: Vec<(String, Vec2)> = {
        let st = crate::open_meshing::session_world(&app.session);
        let Some(ss) = app.session.active_sketch.and_then(|id| st.sketch(id)) else { return };
        ss.sketch.points.iter().filter(|p| !before.contains(&p.id)).map(|p| (p.id.clone(), p.pos)).collect()
    };
    let history = std::mem::take(&mut app.session.undo);
    for (at, targets) in lined.iter().filter(|(at, _)| placed.iter().any(|p| p.dist(*at) < 1e-9)) {
        let Some((point, _)) = new.iter().find(|(_, p)| p.dist(*at) < 1e-6) else { continue };
        for target in targets {
            let Some(id) = &target.id else { continue };
            let mode = if target.horizontal { "horizontal" } else { "vertical" };
            let other = id.strip_prefix("mid:").map_or_else(|| json!(id), |line| json!({"midpoint": line}));
            let params = json!({"points": [point, other], "mode": mode, "if_redundant": "refuse"});
            let _ = app.session.execute("sketch.constraint.horizontal_vertical", &params);
        }
    }
    app.session.undo = history;
}

/// The point of `poly` nearest `p`; None for fewer than two points.
fn nearest_on_polyline(poly: &[Vec2], p: Vec2) -> Option<Vec2> {
    poly.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let t = if ab.len2() > 0.0 { ((p - a).dot(ab) / ab.len2()).clamp(0.0, 1.0) } else { 0.0 };
            a + ab * t
        })
        .min_by(|x, y| x.dist(p).total_cmp(&y.dist(p)))
}

#[derive(Clone, Debug, PartialEq)]
enum SnapTarget {
    Curve(String),
    Point(Vec2),
}

#[derive(Clone, Debug)]
struct SnapState {
    at: Vec2,
    reference: bool,
    /// From the model or a point cloud, where the point goes to its place on the sketch plane.
    projected: bool,
    labels: Vec<&'static str>,
    targets: Vec<SnapTarget>,
}

/// Clear the source cue before a new drawing-point query, including a direct own-point hit.
pub(crate) fn clear_reference_snap() {
    SNAP.with(|snap| {
        if let Some(snap) = snap.borrow_mut().as_mut() {
            snap.reference = false;
        }
    });
}

/// The drawing snap at `at` is a point of the model or of a point cloud, projected onto the plane.
pub(crate) fn projected_snap_at(at: Vec2) -> bool {
    SNAP.with(|snap| snap.borrow().as_ref().is_some_and(|snap| snap.projected && snap.at == at))
}

/// The actual drawing snap at `at` came from a point woken on another sketch.
pub(crate) fn reference_snap_at(at: Vec2) -> bool {
    SNAP.with(|snap| snap.borrow().as_ref().is_some_and(|snap| snap.reference && snap.at == at))
}

impl SnapState {
    fn new(at: Vec2) -> Self {
        Self { at, reference: false, projected: false, labels: Vec::new(), targets: Vec::new() }
    }

    fn push_label(&mut self, label: &'static str) {
        if label == "H+V" {
            self.push_label("H");
            self.push_label("V");
            return;
        }
        if !self.labels.contains(&label) {
            self.labels.push(label);
        }
    }

    fn push_curve(&mut self, id: impl Into<String>) {
        let target = SnapTarget::Curve(id.into());
        if !self.targets.contains(&target) {
            self.targets.push(target);
        }
    }

    fn push_point(&mut self, pt: Vec2) {
        if !self.targets.iter().any(|t| matches!(t, SnapTarget::Point(p) if p.dist(pt) < 1e-9)) {
            self.targets.push(SnapTarget::Point(pt));
        }
    }
}

/// Append compatible directional (`H`, `V`, `//`, `⊥`, `T`, `Ext`) and alignment constraints that
/// hold at a locked snap point `p`.
#[allow(clippy::too_many_arguments)]
fn add_constraints_at_point(
    sk: &solidcraft_engine::sketch::Sketch,
    prev: Option<Vec2>,
    targets: &[(Option<String>, Vec2)],
    line_tool: bool,
    mid_only: bool,
    align_points: bool,
    allow_lined: bool,
    p: Vec2,
    state: &mut SnapState,
    lined: &mut Vec<Lined>,
) {
    if mid_only {
        return;
    }
    let mut axis = false;
    if line_tool && let Some(prev) = prev {
        let d = p - prev;
        let len = d.len();
        if len > 1e-6 {
            if d.y.abs() <= len * 1e-9 {
                state.push_label("H");
                axis = true;
            } else if d.x.abs() <= len * 1e-9 {
                state.push_label("V");
                axis = true;
            }
            let saved = crate::inference::all();
            let has_dir = saved.iter().any(|i| !matches!(i.kind, crate::inference::Kind::Extension));
            let has_ext = saved.iter().any(|i| matches!(i.kind, crate::inference::Kind::Extension));
            let dir_cand = if !has_dir {
                crate::inference::tangent(sk, prev, p, 1e-4)
                    .or_else(|| crate::inference::through_center(sk, prev, p, 1e-4))
                    .or_else(|| (!axis).then(|| crate::inference::lines_directions(sk, prev, p, 1e-4)).flatten())
            } else {
                None
            };
            let ext_cand = (!has_ext).then(|| crate::inference::extension(sk, prev, p, 1e-4)).flatten();
            crate::inference::clear();
            for s in saved {
                crate::inference::add_pending(s);
            }
            for mut inf in [dir_cand, ext_cand].into_iter().flatten() {
                if inf.at.dist(p) <= 1e-4 {
                    inf.at = p;
                    inf.guide.1 = p;
                    state.push_label(inf.label());
                    state.push_curve(inf.curve.clone());
                    crate::inference::add_pending(inf);
                }
            }
        }
    }
    if align_points {
        let other: Vec<_> = targets.iter().filter(|(_, q)| q.dist(p) > 1e-6 && prev.is_none_or(|pr| q.dist(pr) > 1e-6)).cloned().collect();
        let (level, plumb) = line_up(&other, p, 1e-4);
        if let Some(l) = level
            && (p.y - l.at.y).abs() <= 1e-6
        {
            state.push_label("H");
            state.push_point(l.at);
            if allow_lined && !lined.iter().any(|existing| existing.horizontal) {
                lined.push(l);
            }
        }
        if let Some(pl) = plumb
            && (p.x - pl.at.x).abs() <= 1e-6
        {
            state.push_label("V");
            state.push_point(pl.at);
            if allow_lined && !lined.iter().any(|existing| !existing.horizontal) {
                lined.push(pl);
            }
        }
    }
}

/// Forget any pending snap badge, alignment guide, and line-tool inference.
pub(crate) fn clear_snap() {
    crate::inference::clear();
    SNAP.with(|s| *s.borrow_mut() = None);
    LINED.with(|l| *l.borrow_mut() = None);
    CLOUD_SNAP.with(|c| c.set(None));
}

/// The snap badge of a point-cloud sample (#14352); painted as `sketch.cloud_snap_badge`.
pub(crate) const CLOUD_SNAP_BADGE: &str = "Scan";

/// The point-cloud sample the last drawing snap took (#14352), if it took one.
pub(crate) fn cloud_snap() -> Option<solidcraft_engine::point_cloud_pick::SketchProjection> {
    CLOUD_SNAP.with(Cell::get)
}

/// Forget the point-cloud sample of the last snap (#14352). Each sketch point query starts with
/// it, so a query that returns before `refine_snap` (an existing sketch point under the cursor,
/// snapping suppressed) can't leave the ring and offset of a sample it no longer uses.
pub(crate) fn clear_cloud_snap() {
    CLOUD_SNAP.with(|c| c.set(None));
}

/// Run a sketch point query that places something other than drawn geometry (pasted geometry, a
/// dimension's text): the Snap to point-cloud samples preference is for drawing, so a sample
/// takes no snap and the point stays under the cursor's other snaps (#14352).
pub(crate) fn without_cloud_snap<R>(f: impl FnOnce() -> R) -> R {
    let before = NO_CLOUD_SNAP.with(|c| c.replace(true));
    let out = f();
    NO_CLOUD_SNAP.with(|c| c.set(before));
    out
}

/// Whether the point `p` a drawing tool is about to place is the last snap's point-cloud
/// projection (#14352): it goes exactly there, so no axis snap moves it off the sample the
/// view marks.
pub(crate) fn is_cloud_snap_point(p: Vec2) -> bool {
    cloud_snap().is_some_and(|c| c.local.dist(p) < 1e-9)
}

/// Whether `cmd` is an extra sketch constraint-picking tool (`Mode::Entities(_)`).
pub(crate) fn is_entity_constraint_tool(cmd: &str) -> bool {
    matches!(cmd, "sketch.constraint.curvature" | "sketch.constrainer" | "sketch.constraint.polygon")
}

/// A tool's points, whether it is the Line tool, and whether it is the 3-Point Arc, as
/// [`refine_snap`] reads them.
fn tool_state(t: &Tool) -> (Vec<Vec2>, bool, bool) {
    (t.pts.iter().map(|p| p.0).collect(), t.cmd == "sketch.line", t.cmd == "sketch.arc.three_point")
}

/// Run a tool's click: while it runs the tool is out of the app, and [`refine_snap`] takes the
/// clicked tool's points from here. Outside it, no tool means no points (#29526).
pub(crate) fn with_clicked_tool<R>(app: &mut SolveApp, f: impl FnOnce(&mut SolveApp) -> R) -> R {
    let before = TOOL.with(|c| c.replace(app.tool.as_ref().map(tool_state)));
    let out = f(app);
    TOOL.with(|c| *c.borrow_mut() = before);
    out
}

/// Whether a tool's click is running ([`with_clicked_tool`]).
pub(crate) fn clicking() -> bool {
    TOOL.with(|c| c.borrow().is_some())
}

/// The point indices on `kind` that correspond to a woken `End` or `Centre` snap.
fn curve_snap_point_indices(kind: &solidcraft_engine::sketch::CurveKind, snap: solidcraft_engine::snap::SnapKind) -> Vec<usize> {
    use solidcraft_engine::sketch::CurveKind;
    use solidcraft_engine::snap::SnapKind;
    match (kind, snap) {
        (CurveKind::Line { a, b }, SnapKind::End) => vec![*a, *b],
        (CurveKind::Arc { a, b, .. }, SnapKind::End) => vec![*a, *b],
        (CurveKind::Spline { pts, .. }, SnapKind::End) => pts.first().into_iter().chain(pts.last()).copied().collect(),
        (CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } | CurveKind::Ellipse { c, .. }, SnapKind::Centre) => vec![*c],
        _ => Vec::new(),
    }
}

/// Resolve a snap argument for a woken point on another sketch's curve (#41651): reuse an
/// existing active projection when present, otherwise emit `"sketch:<id>:p:<point>"` or
/// `"sketch:<id>:mid:<curve>"` so the drawing command projects and links it in one undo step.
fn external_sketch_snap_arg(
    app: &SolveApp,
    sk: &solidcraft_engine::sketch::Sketch,
    src_sketch: u64,
    src_curve: &str,
    kind: solidcraft_engine::snap::SnapKind,
    world_point: Vec3,
    local: Vec2,
) -> Option<String> {
    use solidcraft_engine::sketch::{CurveKind, LinkKind, LinkSource, Shape};
    use solidcraft_engine::snap::SnapKind;
    let active = active_sketch(app)?;
    let local_tol = 1e-6 * (1.0 + local.len());
    // 1. If the active sketch already projects `src_curve`, snap straight onto that projection
    //    so `snap_wake` never hides a projected line's midpoint or endpoints behind the source.
    if let Some(link) = sk.links.iter().find(|l| {
        l.kind == LinkKind::Project
            && !l.frozen
            && !l.lost
            && matches!(&l.source, LinkSource::SketchCurve { sketch, curve } if *sketch == src_sketch && curve == src_curve)
    }) {
        if let Some(&ci) = sk.link_curves(&link.id).first() {
            let curve = sk.curves.get(ci)?;
            if kind == SnapKind::Middle {
                if let Some(Shape::Line { a, b }) = sk.shape(ci)
                    && ((a + b) * 0.5).dist(local) <= local_tol
                {
                    return Some(format!("mid:{}", curve.id));
                }
            } else {
                let best = curve_snap_point_indices(&curve.kind, kind)
                    .into_iter()
                    .filter_map(|pi| sk.points.get(pi).map(|p| (p.pos.dist(local), p.id.as_str())))
                    .filter(|(d, _)| *d <= local_tol)
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((_, pid)) = best {
                    return Some(pid.to_string());
                }
            }
        } else if let Some(&pi) = sk.link_points(&link.id).first()
            && let Some(p) = sk.points.get(pi)
            && p.pos.dist(local) <= local_tol
        {
            return Some(p.id.clone());
        }
    }
    // 2. Otherwise only link sketches that precede the active sketch in the timeline.
    let (Some(src_idx), Some(active_idx)) = (app.session.doc.feature_index(src_sketch), app.session.doc.feature_index(active)) else {
        return None;
    };
    if src_idx >= active_idx {
        return None;
    }
    let world = crate::open_meshing::shown_world(app);
    let src_ss = world.sketch(src_sketch)?;
    let src_ci = src_ss.sketch.curve_index(src_curve)?;
    let curve = src_ss.sketch.curves.get(src_ci)?;
    if kind == SnapKind::Middle {
        return matches!(curve.kind, CurveKind::Line { .. }).then(|| format!("sketch:{src_sketch}:mid:{src_curve}"));
    }
    let world_tol = 1e-6 * (1.0 + world_point.len());
    let (_, src_pid) = curve_snap_point_indices(&curve.kind, kind)
        .into_iter()
        .filter_map(|pi| {
            let p = src_ss.sketch.points.get(pi)?;
            Some((src_ss.plane.to_world(p.pos).dist(world_point), p.id.as_str()))
        })
        .filter(|(d, _)| *d <= world_tol)
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    // Reuse an existing non-frozen projection of this exact source point when already present.
    if let Some(link) = sk.links.iter().find(|l| {
        l.kind == LinkKind::Project
            && !l.frozen
            && !l.lost
            && matches!(&l.source, LinkSource::SketchPoint { sketch, point } if *sketch == src_sketch && point == src_pid)
    }) && let Some(&pi) = sk.link_points(&link.id).first()
        && let Some(p) = sk.points.get(pi)
        && p.pos.dist(local) <= local_tol
    {
        return Some(p.id.clone());
    }
    Some(format!("sketch:{src_sketch}:p:{src_pid}"))
}

/// Snap a cursor point on the sketch plane to what is inferred while drawing: a crossing of
/// two curves, a line's midpoint, or alignment (horizontal/vertical) with the previous point
/// of the tool. None: nothing near, use the grid.
pub fn refine_snap(
    app: &SolveApp,
    proj: &Proj,
    sk: &solidcraft_engine::sketch::Sketch,
    plane: &cad_values::Plane,
    lp: Vec2,
) -> Option<(Vec2, Option<String>)> {
    crate::inference::clear();
    LINED.with(|l| *l.borrow_mut() = None);
    CLOUD_SNAP.with(|c| c.set(None));
    // Millimetres per pixel here.
    let (a, b) = (proj.to_screen(plane.to_world(lp))?, proj.to_screen(plane.to_world(lp + Vec2::X))?);
    let px = 1.0 / (a.distance(b) as f64).max(1e-9);
    let tol = 7.0 * px;
    // The tool's points and kind (a click takes the tool out of the app while it runs, so it is
    // the clicked tool's: a rectangle's click takes no Line tool inference its hover didn't). With
    // no tool, none: a tool that has ended leaves nothing for a later paste or pick (#29526).
    let (own, line_tool, arc_tool) = match app.tool.as_ref() {
        Some(t) => tool_state(t),
        None => TOOL.with(|c| c.borrow().clone()).unwrap_or_default(),
    };
    // The 3-Point Arc takes none of them, on hover or on click, when its tangent snap is on (#20719).
    let arc_snap = arc_tool && app.preferences.sketch_arc_tangent_snap;
    let line_tool = line_tool && !arc_snap;
    let prev = own.last().copied();
    // A snap held with `]` or `[` stands instead of what the cursor is on: a fixed place is a
    // locked snap, and on a curve the point goes on as if the cursor were on that curve.
    let held = crate::snap_cycle::held(app, sk, lp);
    let lp = held.as_ref().map_or(lp, crate::snap_cycle::Snap::at);
    let free = held.is_none();
    // Held to a direction, the point takes no snap that would take it off that line.
    let along = matches!(held, Some(crate::snap_cycle::Snap::Along { .. }));
    let stays = |p: Vec2| !along || p.dist(lp) <= 1e-9;
    let mid_only = free && crate::tool_modifiers::target_midpoint();
    // Shift midpoint mode: widen the midpoint capture a little and skip other inferences.
    let mid_tol = if mid_only { tol * 1.5 } else { tol };
    let align_points = app.preferences.sketch_align_points;
    // Points to line up with as well (#7828): with `sketch_align_points` off, none, so only the
    // previous point, one axis at a time, as before.
    // A hovered line's midpoint guide lines up too, as the "mid:<line>" point the constraint
    // command makes on that line (#13413). It comes first: `line_up` keeps the first of equally
    // near points, so a free point that happens to share the coordinate does not take its place.
    let mut targets: Vec<(Option<String>, Vec2)> = Vec::new();
    if align_points {
        targets.extend(app.viewport.tracking.line_midpoints(sk).into_iter().map(|(line, at)| (Some(format!("mid:{line}")), at)));
        targets.extend(align_targets(proj, sk, plane, &own));
    }
    let mut lined = Vec::new();

    // Helper to finish any snap state + optional alignment lines.
    let finish = |state: SnapState, lined: Vec<Lined>, arg: Option<String>| -> Option<(Vec2, Option<String>)> {
        let p = state.at;
        SNAP.with(|s| *s.borrow_mut() = (!state.labels.is_empty()).then_some(state));
        LINED.with(|l| *l.borrow_mut() = (!lined.is_empty()).then_some((p, lined)));
        Some((p, arg))
    };

    // 1. Locked positional snaps: model/sketch vertices, curve crossings, midpoints, recent tracking
    // crossings, off-circle tangent points, and circle centers/rims.
    let mut reference_point = false;
    let mut projected = false;
    let mut locked: Option<(Vec2, &'static str, Option<String>, Vec<SnapTarget>, Option<crate::inference::Inference>)> = None;
    let hits = if free { pick(app, proj, a) } else { Vec::new() };
    for h in hits.iter().cloned() {
        if let Hit::Vertex { point, body } = h {
            use solidcraft_engine::snap::SnapKind;
            // A later vertex can guide a click, but cannot become a linked sketch point.
            let vertex = app.session.can_link_sketch_vertex(&body, point).then(|| format!("vertex:{},{},{}", point.x, point.y, point.z));
            let woken_kind = crate::snap_wake::woken_at(app, point).map(|p| p.kind);
            let ext_curve = match app.viewport.woken.item.as_ref() {
                Some(solidcraft_engine::Sel::ExternalSketchCurve { sketch, id }) if Some(*sketch) != active_sketch(app) && body.is_empty() => {
                    Some((*sketch, id.as_str()))
                }
                _ => None,
            };
            let ext_arg = |kind| {
                let (src_sketch, src_curve) = ext_curve?;
                external_sketch_snap_arg(app, sk, src_sketch, src_curve, kind, point, plane.to_local(point))
            };
            let (label, arg) = match woken_kind {
                Some(kind @ (SnapKind::Centre | SnapKind::FaceCentre)) => ("Ctr", ext_arg(kind)),
                Some(kind @ (SnapKind::Middle | SnapKind::AxisMiddle)) => ("Mid", ext_arg(kind)),
                Some(kind @ SnapKind::End) if body.is_empty() => ("End", ext_arg(kind)),
                Some(SnapKind::End) => ("End", vertex),
                Some(SnapKind::Vertex) | None => ("Pt", vertex),
            };
            let local = plane.to_local(point);
            reference_point = ext_curve.is_some() && woken_kind.is_some();
            projected = true;
            locked = Some((local, label, arg, vec![SnapTarget::Point(local)], None));
            break;
        }
    }
    if let Some(crate::snap_cycle::Snap::At { at, label, arg, curves, inferred }) = &held {
        let targets = curves.iter().cloned().map(SnapTarget::Curve).chain([SnapTarget::Point(*at)]).collect();
        locked = Some((*at, *label, arg.clone(), targets, inferred.first().cloned()));
    }
    if locked.is_none()
        && free
        && !mid_only
        && let Some((q, i, j)) = solidcraft_engine::sketch::nearest_curve_intersection(sk, lp, tol)
        && let (Some(ca), Some(cb)) = (sk.curves.get(i), sk.curves.get(j))
    {
        let arg = Some(format!("x:{}+{}:{},{}", ca.id, cb.id, q.x, q.y));
        locked = Some((q, "X", arg, vec![SnapTarget::Curve(ca.id.clone()), SnapTarget::Curve(cb.id.clone())], None));
    }
    if locked.is_none() && free {
        let mut best_mid: Option<(f64, String, Vec2)> = None;
        for (i, c) in sk.curves.iter().enumerate() {
            if let solidcraft_engine::sketch::CurveKind::Line { .. } = c.kind
                && let Some(solidcraft_engine::sketch::Shape::Line { a, b }) = sk.shape(i)
            {
                let m = (a + b) * 0.5;
                let d = m.dist(lp);
                if d < mid_tol && best_mid.as_ref().is_none_or(|x| d < x.0) {
                    best_mid = Some((d, c.id.clone(), m));
                }
            }
        }
        if let Some((_, id, m)) = best_mid {
            locked = Some((m, "Mid", Some(format!("mid:{id}")), vec![SnapTarget::Curve(id)], None));
        }
    }
    // A shown point-cloud sample under the cursor (#14352), when the Sketch Palette asks for it:
    // the point goes where the sample projects straight onto the sketch plane, not where the
    // cursor's ray meets the plane. The model's vertices and the sketch's own crossings and
    // midpoints come first. The pick already leaves out hidden, filtered and clipped samples and
    // those out of reach on screen. No snap argument: the point keeps plain coordinates and is
    // never tied to the cloud, so moving, reloading or deleting the cloud leaves it in place.
    // The snap is for drawing: the Dimension tool and paste don't take it.
    if locked.is_none()
        && free
        && !mid_only
        && app.preferences.sketch_snap_to_point_clouds
        && !NO_CLOUD_SNAP.with(Cell::get)
        && !app.tool.as_ref().is_some_and(|t| t.kind == Kind::Dimension)
        && let Some(projection) = hits.iter().find_map(|h| match h {
            Hit::PointCloudPoint { point, .. } => solidcraft_engine::point_cloud_pick::project_onto_sketch(*point, plane),
            _ => None,
        })
    {
        CLOUD_SNAP.with(|c| c.set(Some(projection)));
        projected = true;
        locked = Some((projection.local, CLOUD_SNAP_BADGE, None, vec![SnapTarget::Point(projection.local)], None));
    }
    // The two most recent midpoints or centres: snap where their axes meet. Off unless Sketch
    // preferences ask for it. One reference stays a visual guide. Shift skips this. With
    // `sketch_align_points` on, the point lines up with both references below, as it would
    // without this snap (#20859); otherwise it is a free coordinate and adds no constraint.
    let mut crossing = None;
    if locked.is_none()
        && free
        && !mid_only
        && app.preferences.sketch_recent_snap
        && let Some(meeting) = app.viewport.tracking.meeting_of(sk, plane, proj, a)
    {
        locked = Some((meeting.at, "+", None, Vec::new(), None));
        crossing = Some(meeting);
    }
    if locked.is_none()
        && free
        && !mid_only
        && line_tool
        && let Some(pr) = prev
    {
        if let Some(i) = crate::inference::tangent(sk, pr, lp, tol) {
            crate::inference::clear();
            if crate::inference::direction_line(sk, pr, &i).is_none() {
                let target = SnapTarget::Curve(i.curve.clone());
                let arg = Some(format!("on:{}:{},{}", i.curve, i.at.x, i.at.y));
                locked = Some((i.at, i.label(), arg, vec![target], Some(i)));
            }
        }
        if locked.is_none()
            && let Some(i) = crate::inference::through_center(sk, pr, lp, tol)
        {
            crate::inference::clear();
            if i.arg.is_some() {
                let target = SnapTarget::Curve(i.curve.clone());
                let arg = i.arg.clone();
                locked = Some((i.at, i.label(), arg, vec![target], Some(i)));
            }
        }
    }
    // 3-Point Arc: the third point that makes the arc tangent to a line or arc it starts or ends
    // on (#20719), exact: the point of that tangent circle nearest the cursor. It and the centre
    // snap below win over an earlier snap when their point is nearer the cursor.
    let mut arc_locked = false;
    if free
        && !mid_only
        && arc_snap
        && let [start, end] = own[..]
        && let Some(i) = crate::inference::arc_tangent(sk, start, end, lp, tol)
        && locked.as_ref().is_none_or(|l| i.at.dist(lp) < l.0.dist(lp))
    {
        locked = Some((i.at, i.label(), None, Vec::new(), None));
        arc_locked = true;
    }
    // 3-Point Arc: the centre lands on a sketch point (#20719); the click keeps it there.
    if free
        && !mid_only
        && arc_snap
        && !(arc_locked && locked.as_ref().is_some_and(|l| l.1 == "T"))
        && let [start, end] = own[..]
        && let Some(i) = crate::inference::arc_centre(sk, start, end, lp, tol)
        && locked.as_ref().is_none_or(|l| i.at.dist(lp) < l.0.dist(lp))
    {
        locked = Some((i.at, i.label(), None, Vec::new(), None));
        arc_locked = true;
    }
    if let Some((p, label, arg, lock_targets, inf)) = locked {
        let mut state = SnapState::new(p);
        state.reference = reference_point && !arc_locked;
        state.projected = projected && !arc_locked;
        state.push_label(label);
        for t in lock_targets {
            match t {
                SnapTarget::Curve(id) => state.push_curve(id),
                SnapTarget::Point(pt) => state.push_point(pt),
            }
        }
        if let Some(inf) = inf {
            if matches!(inf.kind, crate::inference::Kind::Tangent) && arg.as_deref().is_some_and(|a| a.starts_with("on:")) {
                state.push_label("On");
            }
            crate::inference::set_pending(inf);
        }
        if let Some(crate::snap_cycle::Snap::At { inferred, .. }) = &held {
            for other in inferred.iter().skip(1) {
                state.push_label(other.label());
                crate::inference::add_pending(other.clone());
            }
        }
        // Where two guides meet, the point lines up with the two references the guides come from:
        // level with one and plumb with the other (#20859), never with another point that happens
        // to share a coordinate.
        let has_crossing = crossing.is_some();
        if let Some(meeting) = crossing.filter(|_| align_points) {
            if let Some((id, at)) = meeting.level {
                state.push_label("H");
                state.push_point(at);
                lined.push(Lined { id: Some(id), at, horizontal: true });
            }
            if let Some((id, at)) = meeting.plumb {
                state.push_label("V");
                state.push_point(at);
                lined.push(Lined { id: Some(id), at, horizontal: false });
            }
        }
        let allow_lined = !matches!(label, "End" | "Pt");
        add_constraints_at_point(
            sk,
            prev,
            &targets,
            line_tool,
            mid_only,
            align_points && !has_crossing && !arc_locked,
            allow_lined,
            p,
            &mut state,
            &mut lined,
        );
        return finish(state, lined, arg);
    }

    // 2. Non-locked candidates: curve "On", Line-tool H/V or directional inference, and point alignment.
    // The free coordinate still follows the grid: on the drawn step (#7114), or on the finer
    // lattice between the lines with the preference off (#41286).
    let grid_ctx = crate::prefs::grid_draw_context(&app.preferences, &app.session.doc.units, 0.0);
    let (minor, fine) = solidcraft_engine::view::sketch_grid_step_with(app.cam.half_height(), grid_ctx);
    // `fixed` is the coordinate the point lines up with, on the other axis: the crossing has to
    // run through it. Snap off (Sketch Palette) changes nothing here.
    let g = |free: f64, fixed: f64| {
        if app.preferences.sketch_snap_to_visible_grid {
            solidcraft_engine::view::sketch_grid_free(free, fixed, minor, fine)
        } else {
            solidcraft_engine::view::sketch_grid_lattice_axis(free, solidcraft_engine::view::sketch_grid_fine_step(minor))
        }
    };

    let mut best_on: Option<(f64, usize, String, Vec2)> = None;
    if let Some(crate::snap_cycle::Snap::On { at, index, id }) = &held {
        best_on = Some((0.0, *index, id.clone(), *at));
    } else if !mid_only && !along {
        for (i, c) in sk.curves.iter().enumerate() {
            let (d, q) = match sk.shape(i) {
                Some(sh) => (sh.dist(lp), sh.project(lp)),
                None if c.kind.is_freeform() => {
                    let Some(q) = nearest_on_polyline(&sk.polyline(i), lp) else { continue };
                    (q.dist(lp), q)
                }
                None => continue,
            };
            if d < tol * 0.8 && best_on.as_ref().is_none_or(|x| d < x.0) {
                best_on = Some((d, i, c.id.clone(), q));
            }
        }
    }

    let axis_from_prev = (!mid_only && line_tool).then_some(prev).flatten().and_then(|pr| {
        let (dx, dy) = ((lp.x - pr.x).abs(), (lp.y - pr.y).abs());
        if dy < tol && dx > tol && stays(Vec2::new(lp.x, pr.y)) {
            Some(("H", pr, Vec2::X))
        } else if dx < tol && dy > tol && stays(Vec2::new(pr.x, lp.y)) {
            Some(("V", pr, Vec2::Y))
        } else {
            None
        }
    });

    let (dir_inf, ext_cand) = if !mid_only
        && line_tool
        && let Some(pr) = prev
    {
        let d = crate::inference::tangent(sk, pr, lp, tol)
            .filter(|i| stays(i.at))
            .or_else(|| crate::inference::through_center(sk, pr, lp, tol).filter(|i| stays(i.at)))
            .or_else(|| crate::inference::lines_directions(sk, pr, lp, tol).filter(|i| stays(i.at)));
        let e = crate::inference::extension(sk, pr, lp, tol).filter(|i| stays(i.at));
        crate::inference::clear();
        (d, e)
    } else {
        (None, None)
    };
    let dir_line = dir_inf.as_ref().and_then(|i| prev.and_then(|pr| crate::inference::direction_line(sk, pr, i)));
    let ext_line = ext_cand.as_ref().and_then(|i| prev.and_then(|pr| crate::inference::direction_line(sk, pr, i)));
    let (level, plumb) = if !mid_only && align_points { line_up(&targets, lp, tol) } else { (None, None) };
    let align_with_line = |origin: Vec2, dir: Vec2, require_forward: bool| -> Option<(Vec2, Lined, &'static str)> {
        [
            level.as_ref().and_then(|l| solidcraft_engine::sketch::intersect_infinite_lines(origin, dir, l.at, Vec2::X).map(|q| (q, l.clone(), "H"))),
            plumb
                .as_ref()
                .and_then(|pl| solidcraft_engine::sketch::intersect_infinite_lines(origin, dir, pl.at, Vec2::Y).map(|q| (q, pl.clone(), "V"))),
        ]
        .into_iter()
        .flatten()
        .filter(|(q, _, _)| (!require_forward || (*q - origin).dot(dir) > 1e-6) && q.dist(lp) <= tol * 1.2)
        .min_by(|a, b| a.0.dist(lp).total_cmp(&b.0.dist(lp)))
    };

    if let Some((_, ci, cid, q_on)) = best_on {
        if let Some((axis_label, origin, dir)) = axis_from_prev
            && let Some(q) = solidcraft_engine::sketch::intersect_curve_with_line(sk, ci, origin, dir, lp, tol * 1.4)
        {
            let mut state = SnapState::new(q);
            state.push_label(axis_label);
            state.push_label("On");
            state.push_curve(cid.clone());
            add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, q, &mut state, &mut lined);
            return finish(state, lined, Some(format!("on:{cid}:{},{}", q.x, q.y)));
        }
        // Square to the very line the segment ends on: the crossing is the foot on it (#14368).
        if let (Some(mut inf), Some((origin, dir))) = (dir_inf.clone(), dir_line)
            && (inf.curve != cid || inf.kind == crate::inference::Kind::Perpendicular)
            && let Some(q) = solidcraft_engine::sketch::intersect_curve_with_line(sk, ci, origin, dir, lp, tol * 1.4)
        {
            inf.at = q;
            inf.guide.1 = q;
            let mut state = SnapState::new(q);
            state.push_label(inf.label());
            state.push_curve(inf.curve.clone());
            crate::inference::set_pending(inf);
            state.push_label("On");
            state.push_curve(cid.clone());
            add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, q, &mut state, &mut lined);
            return finish(state, lined, Some(format!("on:{cid}:{},{}", q.x, q.y)));
        }
        if let (Some(mut ext), Some((origin, dir))) = (ext_cand.clone(), ext_line)
            && ext.curve != cid
            && let Some(q) = solidcraft_engine::sketch::intersect_curve_with_line(sk, ci, origin, dir, lp, tol * 1.4)
            && (q - origin).dot(dir) > 1e-6
        {
            ext.at = q;
            ext.guide.1 = q;
            let mut state = SnapState::new(q);
            state.push_label(ext.label());
            state.push_curve(ext.curve.clone());
            crate::inference::set_pending(ext);
            state.push_label("On");
            state.push_curve(cid.clone());
            add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, q, &mut state, &mut lined);
            return finish(state, lined, Some(format!("on:{cid}:{},{}", q.x, q.y)));
        }
        let align_hit = [
            level.as_ref().and_then(|l| {
                solidcraft_engine::sketch::intersect_curve_with_line(sk, ci, l.at, Vec2::X, lp, tol * 1.4).map(|q| (q.dist(lp), q, l.clone(), "H"))
            }),
            plumb.as_ref().and_then(|pl| {
                solidcraft_engine::sketch::intersect_curve_with_line(sk, ci, pl.at, Vec2::Y, lp, tol * 1.4).map(|q| (q.dist(lp), q, pl.clone(), "V"))
            }),
        ]
        .into_iter()
        .flatten()
        .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, q, l, align_label)) = align_hit {
            let mut state = SnapState::new(q);
            state.push_label(align_label);
            state.push_point(l.at);
            lined.push(l);
            state.push_label("On");
            state.push_curve(cid.clone());
            add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, q, &mut state, &mut lined);
            return finish(state, lined, Some(format!("on:{cid}:{},{}", q.x, q.y)));
        }
        let mut state = SnapState::new(q_on);
        state.push_label("On");
        state.push_curve(cid.clone());
        add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, q_on, &mut state, &mut lined);
        return finish(state, lined, Some(format!("on:{cid}:{},{}", q_on.x, q_on.y)));
    }

    if let Some((axis_label, pr, axis_dir)) = axis_from_prev {
        if let (Some(mut ext), Some((ext_origin, ext_dir))) = (ext_cand.clone(), ext_line)
            && let Some(q) = solidcraft_engine::sketch::intersect_extension_ray(pr, axis_dir, ext_origin, ext_dir, lp, tol * 1.4)
        {
            ext.at = q;
            ext.guide.1 = q;
            let mut state = SnapState::new(q);
            state.push_label(axis_label);
            state.push_label(ext.label());
            state.push_curve(ext.curve.clone());
            crate::inference::set_pending(ext);
            add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, q, &mut state, &mut lined);
            return finish(state, lined, None);
        }
        let p = match (axis_label, plumb.as_ref(), level.as_ref()) {
            ("H", Some(pl), _) => Vec2::new(pl.at.x, pr.y),
            ("H", None, _) => Vec2::new(g(lp.x, pr.y), pr.y),
            ("V", _, Some(l)) => Vec2::new(pr.x, l.at.y),
            _ => Vec2::new(pr.x, g(lp.y, pr.x)),
        };
        let mut state = SnapState::new(p);
        state.push_label(axis_label);
        if axis_label == "H"
            && let Some(pl) = plumb
        {
            state.push_label("V");
            state.push_point(pl.at);
            lined.push(pl);
        } else if axis_label == "V"
            && let Some(l) = level
        {
            state.push_label("H");
            state.push_point(l.at);
            lined.push(l);
        }
        add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, p, &mut state, &mut lined);
        return finish(state, lined, None);
    }

    if let Some(mut inf) = dir_inf {
        let arg = inf.arg.clone();
        let (p, extra_ext, extra_align) = if let (Some((origin, dir)), Some(mut ext), Some((ext_origin, ext_dir))) = (dir_line, ext_cand, ext_line)
            && ext.curve != inf.curve
            && let Some(q) = solidcraft_engine::sketch::intersect_extension_ray(origin, dir, ext_origin, ext_dir, lp, tol * 1.4)
        {
            inf.at = q;
            inf.guide.1 = q;
            ext.at = q;
            ext.guide.1 = q;
            (q, Some(ext), None)
        } else if let Some((q, l, align_label)) = dir_line.and_then(|(origin, dir)| align_with_line(origin, dir, false)) {
            inf.at = q;
            inf.guide.1 = q;
            (q, None, Some((l, align_label)))
        } else {
            (inf.at, None, None)
        };
        let mut state = SnapState::new(p);
        state.push_label(inf.label());
        state.push_curve(inf.curve.clone());
        crate::inference::set_pending(inf);
        if let Some(ext) = extra_ext {
            state.push_label(ext.label());
            state.push_curve(ext.curve.clone());
            crate::inference::add_pending(ext);
        }
        if let Some((l, align_label)) = extra_align {
            state.push_label(align_label);
            state.push_point(l.at);
            lined.push(l);
        }
        add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, p, &mut state, &mut lined);
        return finish(state, lined, arg);
    }

    if let Some(mut ext) = ext_cand {
        let (p, extra_align) = match ext_line.and_then(|(origin, dir)| align_with_line(origin, dir, true)) {
            Some((q, l, align_label)) => {
                ext.at = q;
                ext.guide.1 = q;
                (q, Some((l, align_label)))
            }
            None => (ext.at, None),
        };
        let arg = ext.arg.clone();
        let mut state = SnapState::new(p);
        state.push_label(ext.label());
        state.push_curve(ext.curve.clone());
        crate::inference::set_pending(ext);
        if let Some((l, align_label)) = extra_align {
            state.push_label(align_label);
            state.push_point(l.at);
            lined.push(l);
        }
        add_constraints_at_point(sk, prev, &targets, line_tool, mid_only, align_points, true, p, &mut state, &mut lined);
        return finish(state, lined, arg);
    }

    if (level.is_some() || plumb.is_some())
        && level.iter().all(|l| stays(Vec2::new(lp.x, l.at.y)))
        && plumb.iter().all(|pl| stays(Vec2::new(pl.at.x, lp.y)))
    {
        let at = Vec2::new(
            plumb.as_ref().map_or_else(|| g(lp.x, level.as_ref().map_or(lp.y, |l| l.at.y)), |pl| pl.at.x),
            level.as_ref().map_or_else(|| g(lp.y, plumb.as_ref().map_or(lp.x, |pl| pl.at.x)), |l| l.at.y),
        );
        let mut state = SnapState::new(at);
        if let Some(l) = level {
            state.push_label("H");
            state.push_point(l.at);
            lined.push(l);
        }
        if let Some(pl) = plumb {
            state.push_label("V");
            state.push_point(pl.at);
            lined.push(pl);
        }
        return finish(state, lined, None);
    }

    if along {
        return finish(SnapState::new(lp), lined, None);
    }

    // 3. A single horizontal or vertical guide that shows takes the cursor onto it (#25163); the
    // free coordinate follows the grid as above. Shift and Snap off leave the cursor where it is.
    if !mid_only
        && !sk.view.no_snap
        && app.viewport.tracking.meeting(sk, plane, proj, a).is_none()
        && let Some((from, horizontal)) = app.viewport.tracking.single_guide(sk, proj, lp, a, &|p: Vec2| proj.to_screen(plane.to_world(p)))
    {
        let at = if horizontal { Vec2::new(g(lp.x, from.y), from.y) } else { Vec2::new(from.x, g(lp.y, from.x)) };
        return finish(SnapState::new(at), lined, None);
    }

    SNAP.with(|s| *s.borrow_mut() = None);
    None
}

/// The constraints one glyph stands for. A point that is the midpoint of several lines (their
/// midpoints meet) shows a single MidPoint glyph, the first constraint's, for all of them;
/// any other constraint stands for itself.
pub fn glyph_group(sk: &solidcraft_engine::sketch::Sketch, id: &str) -> Vec<String> {
    use solidcraft_engine::sketch::ConstraintKind::Midpoint;
    match sk.constraints.iter().find(|c| c.id == id).map(|c| (c.kind.clone(), c.driven)) {
        Some((Midpoint { p, .. }, false)) => {
            sk.constraints.iter().filter(|c| !c.driven && matches!(c.kind, Midpoint { p: q, .. } if q == p)).map(|c| c.id.clone()).collect()
        }
        _ => vec![id.to_string()],
    }
}

/// What deleting glyph `id` removes: the constraints it stands for, and, for one MidPoint glyph
/// shared by several lines, their common point once nothing else holds it (it only tied the
/// midpoints together, so it would be left floating).
pub fn glyph_deletion(sk: &solidcraft_engine::sketch::Sketch, id: &str) -> Vec<solidcraft_engine::Sel> {
    use solidcraft_engine::{Sel, sketch::ConstraintKind::Midpoint};
    // A group's own constraints are not the user's to delete here.
    let held = crate::sketch_group_canvas::held_set(sk);
    let all = glyph_group(sk, id);
    let free: Vec<String> = all.iter().filter(|g| !held.contains(g.as_str())).cloned().collect();
    let group = if free.is_empty() { all } else { free };
    let shared = match sk.constraints.iter().find(|c| c.id == id).map(|c| &c.kind) {
        Some(Midpoint { p, .. }) if group.len() > 1 => Some(*p),
        _ => None,
    };
    let orphan = shared.filter(|&p| {
        !sk.curves.iter().any(|c| c.kind.uses(p))
            && !sk.constraints.iter().any(|c| !group.contains(&c.id) && c.kind.indices().0.contains(&p))
            && sk.points.get(p).is_some_and(|q| !q.fixed && q.link.is_none() && q.exprs.is_none())
    });
    let mut out: Vec<Sel> = group.into_iter().map(|id| Sel::SketchConstraint { id }).collect();
    if let Some(q) = orphan.and_then(|p| sk.points.get(p)) {
        out.push(Sel::SketchPoint { id: q.id.clone() });
    }
    out
}

/// [`glyph_deletion`] in the active sketch.
pub fn active_glyph_deletion(app: &SolveApp, id: &str) -> Vec<solidcraft_engine::Sel> {
    let st = crate::open_meshing::session_world(&app.session);
    match active_sketch(app).and_then(|s| st.sketch(s)) {
        Some(ss) => glyph_deletion(&ss.sketch, id),
        None => vec![solidcraft_engine::Sel::SketchConstraint { id: id.to_string() }],
    }
}

/// The screen boxes of the constraint and fixed glyphs drawn last frame, `glyph` pixels a side
/// with a 2-pixel rim: what a badge or a dimension value placed beside them keeps clear of.
pub(crate) fn glyph_rects(glyph: f32) -> Vec<egui::Rect> {
    let boxed = |list: &RefCell<Vec<(String, Pos2)>>| -> Vec<egui::Rect> {
        list.borrow().iter().map(|(_, c)| egui::Rect::from_center_size(*c, egui::vec2(glyph, glyph)).expand(2.0)).collect()
    };
    let mut rects = GLYPHS.with(boxed);
    rects.extend(FIXED_GLYPHS.with(boxed));
    rects
}

/// A view the glyphs were drawn in: its window and canvas.
pub(crate) type GlyphView = (egui::ViewportId, egui::Rect);

/// [`glyph_rects`] of the glyphs the view `view` drew last; none for a view that drew none.
pub(crate) fn glyph_rects_in(view: GlyphView, glyph: f32) -> Vec<egui::Rect> {
    GLYPHS_BY_VIEW.with(|v| {
        v.borrow()
            .iter()
            .find(|(k, _)| *k == view)
            .map(|(_, centres)| centres.iter().map(|c| egui::Rect::from_center_size(*c, egui::vec2(glyph, glyph)).expand(2.0)).collect())
            .unwrap_or_default()
    })
}

/// Keep the glyph centres `view` drew this frame for [`glyph_rects_in`].
fn keep_view_glyphs(view: GlyphView, centres: Vec<Pos2>) {
    const VIEWS: usize = 8;
    GLYPHS_BY_VIEW.with(|v| {
        let mut v = v.borrow_mut();
        v.retain(|(k, _)| *k != view);
        if v.len() >= VIEWS {
            v.remove(0);
        }
        v.push((view, centres));
    });
}

/// The side of the glyphs drawn this frame, in screen pixels.
pub(crate) fn glyph_px_now() -> f32 {
    GLYPH_PX.with(Cell::get)
}

/// The constraint glyph under a screen position (its constraint id).
pub fn glyph_at(pos: Pos2) -> Option<String> {
    let reach = GLYPH_PX.with(Cell::get) * 0.6;
    GLYPHS.with(|g| nearest_glyph(g.borrow().iter().map(|(id, c)| (id.as_str(), *c)), pos, reach).map(|(id, _)| id.to_owned()))
}

/// Constraint glyphs drawn last frame: (constraint id, screen centre).
pub fn glyph_positions() -> Vec<(String, Pos2)> {
    GLYPHS.with(|g| g.borrow().clone())
}

#[derive(Clone, Debug)]
struct DetachPreview {
    curve_id: String,
    point_id: String,
    point_rect: egui::Rect,
    glyph_rect: egui::Rect,
    distance_mm: f64,
}

/// Whether the simulated break-off glyph owns a right-click at `pos`.
pub fn detach_simulated_hit(app: &SolveApp, pos: Pos2) -> bool {
    active_sketch(app).is_some()
        && !app.ui.pick_off.iter().any(|x| x == "constraints")
        && DETACH_PREVIEW.with(|cell| cell.borrow().as_ref().is_some_and(|preview| preview.glyph_rect.expand(3.0).contains(pos)))
}

/// If `pos` is over the simulated coincident break-off glyph, detach that curve from the point.
pub fn detach_simulated_at(app: &mut SolveApp, pos: Pos2) -> bool {
    if active_sketch(app).is_none() || app.ui.pick_off.iter().any(|x| x == "constraints") {
        return false;
    }
    let hit = DETACH_PREVIEW.with(|cell| {
        let mut st = cell.borrow_mut();
        let preview = st.as_ref()?;
        if preview.glyph_rect.expand(3.0).contains(pos) {
            let out = (preview.curve_id.clone(), preview.point_id.clone(), preview.distance_mm);
            *st = None;
            Some(out)
        } else {
            None
        }
    });
    let Some((curve, point, distance)) = hit else { return false };
    let _ = app.run("sketch.detach_point", json!({ "curve": curve, "point": point, "distance": distance }));
    true
}

fn selected_detach_curve(app: &SolveApp, sid: u64, sk: &solidcraft_engine::sketch::Sketch) -> Option<(String, usize)> {
    if app.tool.is_some() || app.dialog.as_ref().is_some_and(|d| d.wants_picks()) {
        return None;
    }
    app.session.selection.iter().rev().find_map(|sel| match sel {
        solidcraft_engine::Sel::SketchCurve { id, sketch } if sketch.is_none_or(|s| s == sid) => {
            sk.curve_index(id).filter(|&ci| !sk.is_linked_curve(ci) && sk.group_refusal(id).is_none()).map(|ci| (id.clone(), ci))
        }
        solidcraft_engine::Sel::SketchMidpoint { id } => {
            sk.curve_index(id).filter(|&ci| !sk.is_linked_curve(ci) && sk.group_refusal(id).is_none()).map(|ci| (id.clone(), ci))
        }
        _ => None,
    })
}

pub(crate) fn point_is_detachable_for_curve(sk: &solidcraft_engine::sketch::Sketch, ci: usize, pi: usize) -> bool {
    if !sk.curves.get(ci).is_some_and(|c| c.kind.uses(pi)) {
        return false;
    }
    let users = sk.curves.iter().filter(|c| c.kind.uses(pi)).count();
    let has_coincident =
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Coincident { p, q } if p == pi || q == pi));
    users > 1 || has_coincident || pi == 0
}

fn resolve_detach_target(
    app: &SolveApp,
    sid: u64,
    sk: &solidcraft_engine::sketch::Sketch,
    hover: Option<Pos2>,
    scale: f32,
) -> Option<(String, usize, String)> {
    let (curve_id, ci) = selected_detach_curve(app, sid, sk)?;
    let curve = sk.curves.get(ci)?;
    if let Some(Hit::SketchPoint { sketch, id, .. }) = app.viewport.hover.as_ref()
        && *sketch == sid
        && let Some(hovered_pi) = sk.resolve_point(id)
        && curve.kind.uses(hovered_pi)
        && point_is_detachable_for_curve(sk, ci, hovered_pi)
        && let Some(pt) = sk.points.get(hovered_pi)
    {
        return Some((curve_id, hovered_pi, pt.id.clone()));
    }
    let h = hover?;
    DETACH_PREVIEW.with(|cell| {
        let st = cell.borrow();
        let prev = st.as_ref()?;
        if prev.curve_id != curve_id {
            return None;
        }
        let keep = prev.glyph_rect.expand(10.0 * scale).contains(h) || prev.point_rect.expand(8.0 * scale).contains(h);
        if !keep {
            return None;
        }
        let target_pi = sk.resolve_point(&prev.point_id)?;
        if point_is_detachable_for_curve(sk, ci, target_pi) { Some((curve_id, target_pi, prev.point_id.clone())) } else { None }
    })
}

/// Delete the selected constraint glyph (true when one was selected).
pub fn delete_glyph(app: &mut SolveApp) -> bool {
    let Some(id) = PICKED.with(|p| p.borrow_mut().take()) else { return false };
    let entities: Vec<String> = active_glyph_deletion(app, &id)
        .into_iter()
        .filter_map(|s| match s {
            solidcraft_engine::Sel::SketchConstraint { id } | solidcraft_engine::Sel::SketchPoint { id } => Some(id),
            _ => None,
        })
        .collect();
    let _ = app.run("sketch.delete", json!({ "entities": entities, "preserve_projection_link": true }));
    true
}

/// What the extra tools do with clicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Construction,
    /// Each click on model geometry runs the command with that reference.
    ModelRef,
    /// Click a curve of the active sketch where it should change.
    CurveAt,
    /// Click points; `n` complete the command (0: until right-click).
    Points(usize),
    /// Pick sketch entities; `n` run the command (0: until right-click).
    Entities(usize),
    /// Model faces / sketch curves in steps (see the command).
    Steps,
}

/// Whether a tool places points on the sketch plane (and so takes snap points, #11229).
pub fn places_points(t: &Tool) -> bool {
    match t.kind {
        Kind::Draw(_) => true,
        Kind::Ext => matches!(mode(t.cmd), Some(Mode::Points(_))),
        _ => false,
    }
}

/// Whether a click with tool `id` can take model geometry as such (a face to project, to
/// intersect or to draw on), not only points and curves of the sketch. A tool with no mode of
/// its own counts as one that can.
pub(crate) fn picks_model(id: &str) -> bool {
    matches!(mode(id), None | Some(Mode::ModelRef | Mode::Steps))
}

fn mode(id: &str) -> Option<Mode> {
    if solidcraft_engine::cmd::construction_line_mode(id).is_some() {
        return Some(Mode::Construction);
    }
    Some(match id {
        "sketch.project" | "sketch.intersect" | "sketch.include_3d" | "sketch.fit_curves_to_section" | "sketch.isoparametric_curve" => Mode::ModelRef,
        "sketch.repair_link" => Mode::ModelRef,
        "inspect.curvature_comb" | "canvas.insert" | "canvas.decal" => Mode::ModelRef,
        "inspect.minimum_radius" | "inspect.center_of_mass" | "inspect.isocurve" | "inspect.control_net" | "inspect.continuity" => Mode::ModelRef,
        "sketch.trim" | "sketch.extend" | "sketch.break" => Mode::CurveAt,
        "sketch.line.midpoint" => Mode::Points(2),
        "sketch.arc.tangent" => Mode::Points(2),
        "sketch.ellipse" | "sketch.conic" | "sketch.slot.center_point" => Mode::Points(3),
        "sketch.slot.arc_three_point" | "sketch.slot.arc_center" => Mode::Points(4),
        "sketch.spline.fit_point" | "sketch.spline.control_point" | "sketch.spline.control_point_5" => Mode::Points(0),
        "sketch.text" => Mode::Points(1),
        "sketch.edit_text" => Mode::Entities(1),
        "sketch.blend_curve" => Mode::Points(2),
        "sketch.constraint.curvature" | "sketch.circle.two_tangent" => Mode::Entities(2),
        "sketch.circle.three_tangent" => Mode::Entities(3),
        "sketch.constrainer" | "sketch.constraint.polygon" => Mode::Entities(0),
        "sketch.centerline" => Mode::Entities(1),
        "sketch.project_to_surface" | "sketch.intersection_curve" | "sketch.spun_profile" => Mode::Steps,
        _ => return None,
    })
}

/// Whether an extra sketch tool draws new geometry from clicks rather than picking existing entities.
pub fn is_drawing_tool(id: &str) -> bool {
    matches!(mode(id), Some(Mode::Points(_) | Mode::Construction))
}

/// A tool for one of the extra sketch commands.
pub fn tool_for(id: &str) -> Option<Tool> {
    mode(id)?;
    let spec = solidcraft_engine::find_command(id)?;
    Some(Tool {
        cmd: spec.id,
        kind: Kind::Ext,
        pts: Vec::new(),
        hover: None,
        picks: Vec::new(),
        surface: Default::default(),
        picks_dropped: false,
        point_picks: Vec::new(),
        dims: Vec::new(),
        dim_history: Vec::new(),
        dims_stage: usize::MAX,
        dims_focus: false,
        square: false,
        arc_turn: 0.0,
        lined: Vec::new(),
        chain: Default::default(),
        line_type: crate::sketch_construction::last_line_type(),
        classic: false,
        arc_modes: false,
        rotatable: crate::sketch_dims::last_rectangle_rotatable(),
        spline_degree: 3,
        preselected: false,
        finished: false,
        spline_handles: Vec::new(),
        brush: Default::default(),
        dimension_orientation: Default::default(),
        radial: None,
    })
}

/// A successful image placement consumes the selected file and ends its tool.
pub fn image_placement_finished(tool: &Tool) -> bool {
    matches!(tool.cmd, "canvas.insert" | "canvas.decal") && IMAGE.with(|image| image.borrow().is_none())
}

pub fn hint(id: &str) -> Option<String> {
    if solidcraft_engine::cmd::construction_line_mode(id).is_some() {
        return Some(crate::sketch_construction::hint(id));
    }
    Some(
        match id {
            "sketch.project" => tr!("sketch.hint.project"),
            "sketch.repair_link" => "Repair Link: click the edge, face, vertex or sketch curve the projection should follow now",
            "sketch.intersect" => tr!("sketch.hint.intersect"),
            "sketch.include_3d" => tr!("sketch.hint.include_3d"),
            "sketch.fit_curves_to_section" => tr!("sketch.hint.fit_curves_to_section"),
            "sketch.isoparametric_curve" => tr!("sketch.hint.isoparametric_curve"),
            "inspect.curvature_comb" => tr!("inspect.hint.curvature_comb"),
            "inspect.minimum_radius" => tr!("inspect.hint.minimum_radius"),
            "inspect.center_of_mass" => tr!("inspect.hint.center_of_mass"),
            "inspect.isocurve" => tr!("inspect.hint.isocurve"),
            "inspect.control_net" => tr!("inspect.hint.control_net"),
            "inspect.continuity" => tr!("inspect.hint.continuity"),
            "canvas.insert" => tr!("canvas.place_hint"),
            "canvas.decal" => tr!("canvas.decal_place_hint"),
            "sketch.trim" => tr!("sketch.hint.trim"),
            "sketch.extend" => tr!("sketch.hint.extend"),
            "sketch.break" => tr!("sketch.hint.break"),
            "sketch.line.midpoint" => tr!("sketch.hint.line.midpoint"),
            "sketch.arc.tangent" => tr!("sketch.hint.arc.tangent"),
            "sketch.ellipse" => tr!("sketch.hint.ellipse"),
            "sketch.conic" => tr!("sketch.hint.conic"),
            "sketch.slot.center_point" => tr!("sketch.hint.slot.center_point"),
            "sketch.slot.arc_three_point" => tr!("sketch.hint.slot.arc_three_point"),
            "sketch.slot.arc_center" => tr!("sketch.hint.slot.arc_center"),
            "sketch.spline.fit_point" => tr!("sketch.hint.spline.fit_point"),
            "sketch.spline.control_point" | "sketch.spline.control_point_5" => tr!("sketch.hint.spline.control_point"),
            "sketch.text" => tr!("sketch.hint.text_or_box"),
            "sketch.edit_text" => tr!("sketch.hint.edit_text"),
            "sketch.blend_curve" => tr!("sketch.hint.blend_curve"),
            "sketch.constraint.curvature" => tr!("sketch.hint.constraint.curvature"),
            "sketch.circle.two_tangent" => tr!("sketch.hint.circle.two_tangent"),
            "sketch.circle.three_tangent" => tr!("sketch.hint.circle.three_tangent"),
            "sketch.constrainer" => tr!("sketch.hint.constrainer"),
            "sketch.constraint.polygon" => tr!("sketch.hint.constraint.polygon"),
            "sketch.centerline" => tr!("sketch.hint.centerline"),
            "sketch.project_to_surface" => tr!("sketch.hint.project_to_surface"),
            "sketch.intersection_curve" => tr!("sketch.hint.intersection_curve"),
            "sketch.spun_profile" => tr!("sketch.hint.spun_profile"),
            _ => return None,
        }
        .to_string(),
    )
}

fn active_sketch(app: &SolveApp) -> Option<u64> {
    app.session.active_sketch
}

/// A click with Project. An edge, face, vertex or other sketch entity projects as itself.
/// The centre of a hole is none of those — the opening has no triangles — so the ray is
/// tested against hole openings and the rim's edges are projected. Anything else is said
/// out loud: a miss used to return without running the command, so the click did nothing.
fn project_click(app: &mut SolveApp, proj: &Proj, pos: Pos2, hits: &[Hit]) {
    let picked = hits.iter().find_map(|h| match h {
        Hit::Vertex { .. } | Hit::Edge { .. } | Hit::Face { .. } | Hit::SketchCurve { .. } | Hit::SketchPoint { .. } => model_ref(app, h),
        _ => None,
    });
    let refs = if let Some(r) = picked {
        vec![r]
    } else if let Some(rim) = hole_under_cursor(app, proj, pos) {
        rim
    } else if let Some(r) = hits.iter().find_map(|h| model_ref(app, h)) {
        vec![r]
    } else {
        app.set_status(tr!(app, "sketch.project.nothing_under_cursor").to_string(), true);
        return;
    };
    if refs.is_empty() {
        app.set_status(tr!(app, "sketch.project.nothing_under_cursor").to_string(), true);
        return;
    }
    // A command failure is already reported by `SolveApp::run`. A refusal that returns
    // before that (a file operation in progress) is not, so surface it here.
    if let Err(error) = app.run("sketch.project", json!({"refs": refs}))
        && !app.status.as_ref().is_some_and(|(_, _, is_error)| *is_error)
    {
        app.set_status(error, true);
    }
}

/// Edge references for the hole opening under the cursor, when the ray passes through one.
fn hole_under_cursor(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Vec<Value>> {
    let (origin, dir) = proj.ray(pos);
    let state = crate::open_meshing::shown_world(app);
    let rim = solidcraft_engine::doc::project::hole_rim_along_ray(&state, origin, dir, |name| {
        app.session.body_visible(name) && app.display_opacity(name) > 0.0
    })?;
    let refs: Vec<Value> = rim.edges.iter().filter(|p| p.is_finite()).map(|p| json!({"edge": [p.x, p.y, p.z], "body": rim.body})).collect();
    (!refs.is_empty()).then_some(refs)
}

/// A model reference for a hit (for Project and friends).
/// Did the last click end its tool (the job is done)? Reading it resets it.
pub(crate) fn take_ended() -> bool {
    ENDED.with(|e| e.replace(false))
}

/// Start Repair Link for `link` of the sketch being edited: the next model reference clicked
/// becomes its source.
pub(crate) fn start_repair(app: &mut SolveApp, link: &str) {
    REPAIR.with(|l| *l.borrow_mut() = Some(link.to_string()));
    app.start("sketch.repair_link");
}

/// Translate the projection workflow's defaults into explicit command inputs: strict
/// occurrence references and link-preserving deletes. Shared by dialog preview, deferred
/// requests and immediate commands; an explicit caller's choice is kept.
pub(crate) fn projection_policy(app: &SolveApp, command: &str, params: &mut Value) {
    if matches!(command, "sketch.project" | "sketch.intersect" | "sketch.include_3d") {
        if let Some(object) = params.as_object_mut() {
            object.entry("strict_occurrence_references").or_insert(json!(true));
        }
        if params.get("strict_occurrence_references").and_then(Value::as_bool) == Some(true) {
            projection_paths(app, params);
        }
    }
    if matches!(command, "sketch.delete" | "selection.delete")
        && let Some(object) = params.as_object_mut()
    {
        object.entry("preserve_projection_link").or_insert(json!(true));
    }
}

/// Put the placement actually displayed by the viewport into projection requests that take
/// the strict occurrence policy. Model bodies carry a world instance name; sketches are displayed at their first placement
/// that is placed now (`world_state`), so a repeated sketch pick must name that path rather than become ambiguous.
pub(crate) fn projection_paths(app: &SolveApp, params: &mut Value) {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let bodies = doc.body_frames_with_source(&state);
    let one = |value: &mut Value| {
        let Some(reference) = value.as_object_mut() else { return };
        if reference.contains_key("path") {
            return;
        }
        let path = if let Some(body) = reference.get("body").and_then(Value::as_str) {
            bodies.iter().find(|(world, ..)| world == body).map(|(_, _, _, path, _)| path.clone())
        } else if let Some(sketch) = reference.get("sketch") {
            let key = sketch.as_str().map(str::to_string).or_else(|| sketch.as_u64().map(|id| id.to_string()));
            key.and_then(|key| doc.find_feature(&key)).map(|feature| doc.first_placed_path(feature.component))
        } else {
            None
        };
        if let Some(path) = path {
            reference.insert("path".into(), json!(path));
        }
    };
    if let Some(refs) = params.get_mut("refs") {
        if let Some(refs) = refs.as_array_mut() {
            for reference in refs.iter_mut().take(1000) {
                one(reference);
            }
        } else {
            one(refs);
        }
    } else if let Some(reference) = params.get_mut("ref") {
        one(reference);
    }
}

pub(crate) fn model_ref(app: &SolveApp, h: &Hit) -> Option<Value> {
    let active = active_sketch(app);
    Some(match h {
        Hit::Vertex { body, point } => json!({"vertex": [point.x, point.y, point.z], "body": body}),
        Hit::Edge { body, mid, .. } => json!({"edge": [mid.x, mid.y, mid.z], "body": body}),
        Hit::Face { body, point, .. } => json!({"face": [point.x, point.y, point.z], "body": body}),
        Hit::SketchCurve { sketch, id, .. } if Some(*sketch) != active => json!({"sketch": sketch, "curve": id}),
        Hit::SketchPoint { sketch, id, .. } if Some(*sketch) != active => json!({"sketch": sketch, "point": id}),
        Hit::SketchPoint3d { sketch, id, .. } if Some(*sketch) != active => {
            let wire = id.strip_suffix(":0")?;
            let st = crate::open_meshing::session_world(&app.session);
            let ss = st.sketch(*sketch)?;
            ss.sketch.wire_index(wire).and_then(|i| ss.sketch.wires.get(i)).filter(|w| w.pts.len() == 1)?;
            json!({"sketch": sketch, "point": wire})
        }
        // A construction axis or plane by its id when the pick carries one: another can share its
        // name (#28984); an origin axis or plane by its name.
        Hit::Axis { name, feature } => json!({"axis": solidcraft_engine::Sel::pick_key(name, *feature)}),
        Hit::Plane { name, feature, .. } => json!({"plane": solidcraft_engine::Sel::pick_key(name, *feature)}),
        _ => return None,
    })
}

/// The active sketch's curve or point under the cursor.
fn sketch_entity(app: &SolveApp, hits: &[Hit]) -> Option<(String, bool)> {
    let active = active_sketch(app)?;
    hits.iter().find_map(|h| match h {
        Hit::SketchPoint { sketch, id, .. } if *sketch == active => Some((id.clone(), true)),
        Hit::SketchCurve { sketch, id, .. } if *sketch == active => Some((id.clone(), false)),
        _ => None,
    })
}

/// The two editable curves that meet at sketch point `pi`, in curve order, which is the order
/// the corner commands resolve them in from a `point` parameter. An ellipse's axis is never a
/// side (the engine refuses it), and construction curves are ignored when more than two meet.
/// Each side must be a line, or for a fillet (`curves_ok`) an arc, a conic or an open control
/// point spline (#9178).
pub(crate) fn corner_curves(sk: &solidcraft_engine::sketch::Sketch, pi: usize, curves_ok: bool) -> Option<(usize, usize)> {
    use solidcraft_engine::sketch::CurveKind;
    let candidates = sk
        .curves
        .iter()
        .enumerate()
        // The cheap end test first: the axis test scans the constraints.
        .filter(|(ci, c)| c.kind.ends().is_some_and(|(a, b)| a == pi || b == pi) && !sk.is_linked_curve(*ci) && !sk.is_ellipse_axis(*ci));
    let mut curves: Vec<_> = candidates.clone().take(3).collect();
    // Center rectangles have construction diagonals at their corners. Match the engine's
    // corner selection: when more than two curves meet, use the profile sides.
    if curves.len() > 2 {
        curves = candidates.filter(|(_, c)| !c.construction).take(3).collect();
    }
    let takes = |c: &solidcraft_engine::sketch::Curve| match c.kind {
        CurveKind::Line { .. } => true,
        CurveKind::Arc { .. } | CurveKind::Conic { .. } | CurveKind::Spline { periodic: false, control: true, .. } => curves_ok,
        _ => false,
    };
    if curves.iter().any(|(_, c)| !takes(c)) {
        return None;
    }
    match curves[..] {
        [(a, _), (b, _)] => Some((a, b)),
        _ => None,
    }
}

/// Corner tools accept endpoints shared by two editable curves. Pick among those endpoints
/// directly so the origin, a circle centre or an overlapping loose point cannot hide a corner.
pub(crate) fn corner_point(app: &SolveApp, proj: &Proj, pos: Pos2, curves_ok: bool) -> Option<(Vec2, String)> {
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(active_sketch(app)?)?;
    let sk = &ss.sketch;
    sk.points
        .iter()
        .enumerate()
        .filter_map(|(pi, point)| {
            let distance = proj.to_screen(ss.plane.to_world(point.pos))?.distance(pos);
            if distance >= 8.0 {
                return None;
            }
            corner_curves(sk, pi, curves_ok)?;
            Some((distance, point.pos, point.id.clone()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, at, id)| (at, id))
}

fn xy(p: Vec2) -> Value {
    json!([p.x, p.y])
}

fn arg(p: &(Vec2, Option<String>)) -> Value {
    match &p.1 {
        Some(id) => json!(id),
        None => xy(p.0),
    }
}

/// Length of a curve (for default sizes).
fn curve_len(app: &SolveApp, id: &str) -> f64 {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = active_sketch(app).and_then(|s| st.sketch(s)) else { return 10.0 };
    ss.sketch.curve_index(id).map(|c| ss.sketch.polyline(c).windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).unwrap_or(10.0)
}

fn round_nice(x: f64) -> f64 {
    if !(x.is_finite() && x > 0.0) {
        return 1.0;
    }
    let p = 10f64.det_powf(x.det_log10().floor());
    let m = x / p;
    let n = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    n * p
}

/// The radius offered after the two curves of a tangent circle have been picked.
pub(crate) fn two_tangent_default_radius(app: &SolveApp, tool: &Tool) -> f64 {
    match tool.picks.as_slice() {
        [a, b] => round_nice(curve_len(app, a).min(curve_len(app, b)) * 0.1),
        _ => 1.0,
    }
}

/// The fewest distinct points a spline closed into a loop takes: 3 for a fit spline, and degree +
/// 1 for a control spline (the engine's rule for a closed control spline), which closes only at
/// degree 3 to 9: Control Point Spline at degree 1 or 2 does not close (#12323).
fn closed_loop_min_points(tool: &Tool) -> Option<usize> {
    match tool.cmd {
        "sketch.spline.fit_point" => Some(3),
        "sketch.spline.control_point" if tool.spline_degree >= 3 => Some(usize::from(tool.spline_degree) + 1),
        "sketch.spline.control_point_5" => Some(6),
        _ => None,
    }
}

/// A click with an extra tool.
pub fn periodic_start_snap(app: &SolveApp, tool: &Tool, proj: &Proj, pos: Pos2) -> Option<Vec2> {
    let least = closed_loop_min_points(tool)?;
    if tool.pts.len() < least || crate::drag_snap::suppressed() {
        return None;
    }
    let first = tool.pts.first()?.0;
    let mut distinct = Vec::new();
    for p in &tool.pts {
        if !distinct.contains(&p.0) {
            distinct.push(p.0);
        }
        if distinct.len() == least {
            break;
        }
    }
    if distinct.len() < least {
        return None;
    }
    let state = crate::open_meshing::session_world(&app.session);
    let plane = &state.sketch(app.session.active_sketch?)?.plane;
    let screen = proj.to_screen(plane.to_world(first))?;
    (screen.distance(pos) <= 8.0).then_some(first)
}

/// A viewport click while a sketch tool is running: picks under `pos` and dispatches on the
/// tool's mode. Sketch Project goes through `project_click`.
pub fn on_click(app: &mut SolveApp, tool: &mut Tool, proj: &Proj, pos: Pos2) {
    let Some(m) = mode(tool.cmd) else { return };
    let hits =
        if tool.cmd == "sketch.project_to_surface" { crate::viewport::pick_with_tool(app, Some(tool), proj, pos) } else { pick(app, proj, pos) };
    let cmd = tool.cmd;
    let at = tool_point_at(app, proj, pos, Some(cmd));
    match m {
        Mode::Construction => crate::sketch_construction::on_click(app, tool, &hits, at),
        Mode::ModelRef if cmd == "inspect.curvature_comb" => {
            let params = hits.iter().find_map(|h| match h {
                Hit::SketchCurve { sketch, id, .. } => Some(json!({"sketch": sketch, "curves": [id]})),
                Hit::Edge { mid, .. } => Some(json!({"edges": [[mid.x, mid.y, mid.z]]})),
                _ => None,
            });
            if let Some(p) = params {
                comb(app, p);
            }
        }
        Mode::ModelRef if cmd == "inspect.isocurve" => {
            let face = hits.iter().find_map(|h| if let Hit::Face { point, .. } = h { Some(*point) } else { None });
            // The face's curves join those shown (the viewport draws them, `Session::isocurves`); a
            // failure says why on the status line.
            if let Some(at) = face {
                let _ = app.run(cmd, json!({"faces": [[at.x, at.y, at.z]], "add": true}));
            }
        }
        Mode::ModelRef if cmd == "inspect.control_net" => {
            let face = hits.iter().find_map(|h| if let Hit::Face { point, .. } = h { Some(*point) } else { None });
            // The face's net joins those shown (the viewport draws them, `Session::control_nets`);
            // a face with no control net says why on the status line.
            if let Some(at) = face {
                let _ = app.run(cmd, json!({"faces": [[at.x, at.y, at.z]], "add": true}));
            }
        }
        Mode::ModelRef if cmd == "inspect.continuity" => {
            // The edge measured again, added to the seams shown, and its numbers pinned there.
            let edge = hits
                .iter()
                .filter(|h| crate::pick_policy::tool_takes(app, cmd, h))
                .find_map(|h| if let Hit::Edge { mid, .. } = h { Some(*mid) } else { None });
            if let Some(mid) = edge
                && let Ok(v) = app.run(cmd, json!({"edges": [[mid.x, mid.y, mid.z]], "add": true}))
                && let Some(seam) = v["bodies"][0]["edges"].get(0)
            {
                let label = continuity_label(app, seam);
                MARKS.with(|m| m.borrow_mut().push((mid, label)));
            }
        }
        Mode::ModelRef if matches!(cmd, "inspect.minimum_radius" | "inspect.center_of_mass") => {
            let params = hits.iter().find_map(|h| match (cmd, h) {
                ("inspect.minimum_radius", Hit::SketchCurve { sketch, id, .. }) => Some(json!({"sketch": sketch, "curves": [id]})),
                ("inspect.minimum_radius", Hit::Edge { mid, .. }) => Some(json!({"edges": [[mid.x, mid.y, mid.z]]})),
                ("inspect.minimum_radius", Hit::Face { point, .. }) => Some(json!({"faces": [[point.x, point.y, point.z]]})),
                ("inspect.center_of_mass", Hit::Face { body, .. }) => Some(json!({"bodies": [body]})),
                _ => None,
            });
            if let Some(p) = params {
                analysis(app, cmd, p);
            }
        }
        Mode::ModelRef if matches!(cmd, "canvas.insert" | "canvas.decal") => {
            let decal = cmd == "canvas.decal";
            // A plane the view shows edge-on can't show the image: at the origin its square is
            // under the cursor too, and the image went onto it out of sight (#4717).
            let (_, ray) = proj.ray(pos);
            // The picked plane by its id when it carries one (#28984), else by name.
            let seen = |name: &str, feature: Option<u64>| {
                crate::dialogs::plane_of_pick(&app.session, name, feature).is_some_and(|pl| pl.normal().dot(ray).abs() > 0.2 * ray.len())
            };
            let target = hits.iter().find_map(|h| match h {
                // The picked body and face, as Create Sketch sends them: a point alone makes the
                // engine search every face of every body, which gives up on a large design.
                Hit::Face { body, index, point } => {
                    let face = solidcraft_engine::Sel::Face { body: body.clone(), index: *index, point: *point };
                    Some((
                        crate::sketch_attachment_ui::face_plane(app, &face).unwrap_or_else(|| json!({"face": [point.x, point.y, point.z]})),
                        *point,
                    ))
                }
                Hit::Plane { name, point, feature } if !decal && seen(name, *feature) => {
                    Some((json!(solidcraft_engine::Sel::pick_key(name, *feature)), *point))
                }
                _ => None,
            });
            // Empty space while sketching: the sketch plane.
            let target = target.or_else(|| {
                let st = crate::open_meshing::session_world(&app.session);
                let ss = st.sketch(app.session.active_sketch?)?;
                let (o, d) = proj.ray(pos);
                let w = ss.plane.intersect_ray(o, d)?;
                let pl = &ss.plane;
                Some((
                    json!({"origin": [pl.origin.x, pl.origin.y, pl.origin.z], "x_dir": [pl.x.x, pl.x.y, pl.x.z], "y_dir": [pl.y.x, pl.y.y, pl.y.z]}),
                    w,
                ))
            });
            let Some((plane, at)) = target else { return };
            place_image(app, cmd, plane, at);
        }
        Mode::ModelRef if cmd == "sketch.project" => project_click(app, proj, pos, &hits),
        Mode::ModelRef => {
            let r = hits.iter().find_map(|h| model_ref(app, h));
            let Some(r) = r else { return };
            match cmd {
                "sketch.fit_curves_to_section" => {
                    if let Some(b) = r.get("body").and_then(Value::as_str) {
                        let _ = app.run(cmd, json!({"body": b}));
                    }
                }
                "sketch.isoparametric_curve" => {
                    if r.get("face").is_some() {
                        let along = SHIFT.with(Cell::get);
                        let _ = app.run(cmd, json!({"face": r["face"], "body": r["body"], "direction": if along { "v" } else { "u" }}));
                    }
                }
                "sketch.repair_link" => {
                    let Some(link) = REPAIR.with(|l| l.borrow().clone()) else { return };
                    if app.run(cmd, json!({"link": link, "ref": r})).is_ok() {
                        REPAIR.with(|l| *l.borrow_mut() = None);
                        app.set_status(tr!("sketch.projection_repaired"), false);
                        ENDED.with(|e| e.set(true));
                    }
                }
                _ => {
                    let _ = app.run(cmd, json!({"refs": [r]}));
                }
            }
        }
        Mode::CurveAt => {
            let curve = active_sketch(app).and_then(|active| {
                hits.iter().find_map(|hit| match hit {
                    Hit::SketchCurve { sketch, id, point, .. } if *sketch == active => Some((active, id.clone(), *point)),
                    _ => None,
                })
            });
            if let Some((active, id, hit_point)) = curve {
                let is_wire = solved_sketch(app, active).is_some_and(|ss| ss.sketch.wire_index(&id).is_some());
                let at_val = if is_wire && matches!(cmd, "sketch.trim" | "sketch.extend") {
                    Some(json!([hit_point.x, hit_point.y, hit_point.z]))
                } else {
                    at.map(|(p, _)| {
                        let p = if cmd == "sketch.break" { picked_shared_end(app, &id, &hits).unwrap_or(p) } else { p };
                        xy(p)
                    })
                };
                if let Some(at_val) = at_val {
                    if cmd == "sketch.extend" && EXTEND_PAIR.with(Cell::get) {
                        // The pair chord picks the two curves to extend to where they meet: the first
                        // click remembers its curve and point (in point_picks, which nothing draws for
                        // Extend), the second runs the command with both, each growing from the end
                        // nearest the point clicked on it.
                        match tool.picks.first().cloned() {
                            None => {
                                tool.picks.push(id);
                                tool.point_picks.push(at_val);
                                app.set_tool_hint(tr!(app, "sketch.hint.extend.second"));
                            }
                            Some(first) if first != id => {
                                let first_pt = tool.point_picks.first().cloned();
                                tool.picks.clear();
                                tool.point_picks.clear();
                                let mut params = json!({"curves": [first, id]});
                                if let Some(first_pt) = first_pt {
                                    params["at"] = json!([first_pt, at_val]);
                                }
                                let _ = app.run(cmd, params);
                            }
                            Some(_) => {}
                        }
                    } else {
                        tool.picks.clear();
                        tool.point_picks.clear();
                        // A cut of a projected curve stays live: say so (#8979).
                        if let Ok(done) = app.run(cmd, json!({"curve": id, "at": at_val}))
                            && (done.pointer("/result/follows").or_else(|| done.get("follows"))).is_some_and(Value::is_string)
                        {
                            app.set_tool_hint(tr!(app, "sketch.hint.trim-follows").to_string());
                        }
                    }
                }
            }
        }
        Mode::Points(_) => {
            if periodic_start_snap(app, tool, proj, pos).is_some() {
                // Only this deliberate click selects periodic interpolation. A
                // right-click finish and all previously saved splines stay natural.
                // A stored click whose snap the Undo button took away goes as the place clicked.
                let points: Vec<_> = tool.pts.iter().map(|p| arg(&crate::tools::standing(app, p))).collect();
                let mut params = json!({"points": points, "periodic": true});
                if cmd == "sketch.spline.control_point" && tool.spline_degree != 3 {
                    params["degree"] = json!(tool.spline_degree);
                }
                if app.run(cmd, params).is_ok() {
                    tool.pts.clear();
                    crate::sketch_dims::reset(tool);
                }
                return;
            }
            let Some(p) = at else { return };
            place_point(app, tool, p);
        }
        Mode::Entities(n) => {
            if cmd == "sketch.edit_text" {
                let selection = hits.first().and_then(|hit| match hit {
                    Hit::SketchCurve { sketch, id, .. } if Some(*sketch) == active_sketch(app) => {
                        Some(solidcraft_engine::Sel::SketchCurve { id: id.clone(), sketch: None })
                    }
                    Hit::Profile { sketch, index } => Some(solidcraft_engine::Sel::Profile { sketch: *sketch, index: *index }),
                    _ => None,
                });
                if let Some(id) = selection.as_ref().and_then(|sel| crate::sketch_text::entity_for_selection(app, sel)) {
                    crate::sketch_text::open(app, &id);
                }
                return;
            }
            let Some((id, _)) = sketch_entity(app, &hits) else { return };
            if cmd == "sketch.centerline" {
                let _ = app.run(cmd, json!({"curves": [id]}));
                return;
            }
            // Once both tangent curves are picked, the Radius box owns the interaction until
            // Enter commits it or Escape cancels it. A click behind the box must not replace or
            // append another curve.
            if cmd == "sketch.circle.two_tangent" && tool.picks.len() >= 2 {
                return;
            }
            if !tool.picks.contains(&id) {
                // Every clicked pick gets its place, also when the click misses the sketch
                // plane (a view along it): the places then stay matched to the last picks.
                let place = at.map(|(p, _)| p).or_else(|| hit_place(app, &hits, &id));
                tool.picks.push(id);
                tool.picks_dropped = false;
                if let Some(p) = place {
                    tool.pts.push((p, None));
                }
            }
            if n > 0 && tool.picks.len() >= n && cmd != "sketch.circle.two_tangent" {
                let applied = run_entities(app, tool);
                if applied && tool.preselected {
                    tool.finished = true;
                }
                if !applied && tool.preselected {
                    tool.picks.pop();
                    if tool.pts.len() > tool.picks.len() {
                        tool.pts.pop();
                    }
                } else {
                    tool.picks.clear();
                    tool.pts.clear();
                }
            }
        }
        Mode::Steps => match cmd {
            "sketch.intersection_curve" => {
                // Either side is a face or a curve of another sketch (#11048).
                if let Some(r) = hits.iter().find_map(|h| model_ref(app, h)).filter(|r| r.get("face").is_some() || r.get("curve").is_some()) {
                    tool.picks.push(r.to_string());
                    if tool.picks.len() >= 2 {
                        let a: Value = serde_json::from_str(&tool.picks[0]).unwrap_or(Value::Null);
                        let b: Value = serde_json::from_str(&tool.picks[1]).unwrap_or(Value::Null);
                        // Done: the hint asks for the next pair again (a failure keeps its error).
                        if app.run(cmd, json!({"a": a, "b": b})).is_ok() {
                            app.set_tool_hint(crate::tools::hint(cmd));
                        }
                        tool.picks.clear();
                    } else {
                        app.set_tool_hint(tr!(app, "ui.intersection_curve_second_pick").to_string());
                    }
                }
            }
            "sketch.spun_profile" => {
                if tool.picks.is_empty() {
                    if let Some(b) =
                        hits.iter().find_map(|h| model_ref(app, h)).and_then(|r| r.get("body").and_then(Value::as_str).map(str::to_string))
                    {
                        tool.picks.push(b);
                    }
                } else if let Some((line, false)) = sketch_entity(app, &hits) {
                    let _ = app.run(cmd, json!({"body": tool.picks[0], "axis": line}));
                    tool.picks.clear();
                }
            }
            _ => project_to_surface_click(app, tool, &hits),
        },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SurfaceSource {
    #[default]
    Curve,
    Sketch,
    Profile,
    Edge,
    Face,
}

/// Individual curves remain in Tool::picks, which draws them on their own sketch plane.
/// Other picks use the shared selection identity, including the index of a face or edge.
#[derive(Clone, Debug, Default)]
pub(crate) struct SurfacePicks {
    pub source: SurfaceSource,
    pub picking_targets: bool,
    pub sources: Vec<Sel>,
    /// The faces to project onto: picked under Target faces, or with Shift or Ctrl held (#41886).
    pub targets: Vec<Sel>,
}

impl SurfacePicks {
    fn quick(&self) -> bool {
        self.source == SurfaceSource::Curve && self.sources.is_empty() && !self.picking_targets
    }
}

pub(crate) fn surface_source_count(tool: &Tool) -> usize {
    tool.surface.sources.len() + tool.picks.iter().filter(|id| *id != "|").count()
}

/// Hover and click take the same hit. In the original curve workflow a click on the face
/// applies at once. A right-click first gives that face priority over a curve in front of it.
/// With Shift or Ctrl held a face is a target whatever the source is.
pub(crate) fn surface_hit<'a>(app: &SolveApp, tool: &Tool, hits: &'a [Hit]) -> Option<&'a Hit> {
    let picks = &tool.surface;
    let adding = ADD_FACE.with(Cell::get);
    let face = hits.iter().find(|h| matches!(h, Hit::Face { .. }));
    if picks.picking_targets || (picks.quick() && face.is_some() && tool.picks.last().is_some_and(|x| x == "|")) {
        return face;
    }
    let source = hits.iter().find(|hit| match (picks.source, hit) {
        (SurfaceSource::Curve | SurfaceSource::Sketch, Hit::SketchCurve { sketch, .. })
        | (SurfaceSource::Profile | SurfaceSource::Sketch, Hit::Profile { sketch, .. }) => Some(*sketch) != active_sketch(app),
        (SurfaceSource::Edge, Hit::Edge { .. }) | (SurfaceSource::Face, Hit::Face { .. }) => true,
        _ => false,
    });
    if picks.quick() || adding { source.or(face) } else { source }
}

/// Put `item` into `items`, or take it out again.
fn toggle_pick(items: &mut Vec<Sel>, item: Sel) {
    if let Some(i) = items.iter().position(|x| crate::selection::same_item(x, &item)) {
        items.remove(i);
    } else {
        items.push(item);
    }
}

/// A click with Project to Surface. A curve of another sketch is picked (clicked again, it is
/// dropped); once curves are picked, a click on a face projects them onto it straight away. A
/// curve under the cursor comes before the face, unless the right-click that once had to come
/// between the curves and the face was given: then the face comes first, so a face can be
/// clicked where a curve of another sketch lies over it. A face clicked before any curve says
/// what to click first. With Shift or Ctrl held, a face is only picked (or dropped again), into the
/// same list as under Target faces, and
/// the next click on a face without them projects onto it and the picked ones in one step, so
/// curves can run over several faces (#41886). A projection that is
/// refused keeps the curves, so another face can be tried; one that left curves out (they miss
/// the faces) says which.
///
/// Under Target faces a click only picks faces, and with another source chosen it only picks that:
/// Apply projects them.
fn project_to_surface_click(app: &mut SolveApp, tool: &mut Tool, hits: &[Hit]) {
    let Some(hit) = surface_hit(app, tool, hits) else { return };
    let adding = ADD_FACE.with(Cell::get);
    if tool.surface.quick() && matches!(hit, Hit::Face { .. }) {
        let Some(clicked) = crate::viewport::hit_sel(hit) else { return };
        if surface_source_count(tool) == 0 && (!adding || tool.surface.targets.is_empty()) {
            tool.picks.clear();
            app.set_status(tr!(app, "sketch.hint.project_to_surface.curves_first").to_string(), true);
        } else if adding {
            // After a right-click the faces still come first, for the next one.
            toggle_pick(&mut tool.surface.targets, clicked);
            app.set_tool_hint(project_to_surface_hint(app, tool));
        } else {
            tool.picks.retain(|x| x != "|");
            project_to_surface_apply(app, tool, Some(clicked));
        }
        return;
    }
    tool.picks.retain(|x| x != "|");
    let target = matches!(hit, Hit::Face { .. }) && (adding || tool.surface.picking_targets);
    if target {
        let Some(face) = crate::viewport::hit_sel(hit) else { return };
        toggle_pick(&mut tool.surface.targets, face);
    } else if tool.surface.source == SurfaceSource::Curve {
        let Some(curve) = model_ref(app, hit) else { return };
        let key = curve.to_string();
        if let Some(i) = tool.picks.iter().position(|x| *x == key) {
            tool.picks.remove(i);
        } else {
            tool.picks.push(key);
        }
    } else {
        let item = match hit {
            Hit::SketchCurve { sketch, .. } | Hit::Profile { sketch, .. } if tool.surface.source == SurfaceSource::Sketch => {
                Sel::Feature { id: *sketch }
            }
            _ => {
                let Some(item) = crate::viewport::hit_sel(hit) else { return };
                item
            }
        };
        toggle_pick(&mut tool.surface.sources, item);
    }
    app.set_tool_hint(project_to_surface_hint(app, tool));
}

/// The two pick lists belong to the tool until a single command succeeds.
pub(crate) fn surface_options(app: &mut SolveApp, source: SurfaceSource, picking_targets: bool, apply: bool) {
    let Some(mut tool) = app.tool.take_if(|t| t.cmd == "sketch.project_to_surface") else { return };
    tool.picks.retain(|id| id != "|");
    tool.surface.source = source;
    tool.surface.picking_targets = picking_targets;
    if apply {
        project_to_surface_apply(app, &mut tool, None);
    } else {
        app.set_tool_hint(project_to_surface_hint(app, &tool));
    }
    app.tool = Some(tool);
}

fn surface_ref(item: &Sel) -> Value {
    match item {
        Sel::Feature { id } => json!({"sketch": id}),
        Sel::Profile { sketch, index } => json!({"sketch": sketch, "profile": index}),
        Sel::Edge { body, point, .. } => json!({"body": body, "edge": [point.x, point.y, point.z]}),
        Sel::Face { body, point, .. } => json!({"body": body, "face": [point.x, point.y, point.z]}),
        _ => Value::Null,
    }
}

/// Project the picks onto the picked faces, and onto `clicked` when it is not one of them.
fn project_to_surface_apply(app: &mut SolveApp, tool: &mut Tool, clicked: Option<Sel>) {
    let mut curves: Vec<Value> = tool.picks.iter().filter_map(|x| serde_json::from_str(x).ok()).collect();
    let mut faces = tool.surface.targets.clone();
    if let Some(clicked) = clicked
        && !faces.iter().any(|x| crate::selection::same_item(x, &clicked))
    {
        faces.push(clicked);
    }
    if faces.is_empty() || surface_source_count(tool) == 0 {
        app.set_status(tr!(app, "sketch.hint.project_to_surface.curves_first").to_string(), true);
        return;
    }
    let several = faces.len() > 1;
    let mut params = match faces.as_slice() {
        [one] => surface_ref(one),
        _ => json!({"faces": faces.iter().map(surface_ref).collect::<Vec<_>>()}),
    };
    // A sketch, profile or face boundary stands for several curves.
    let whole = !tool.surface.sources.is_empty();
    curves.extend(tool.surface.sources.iter().map(surface_ref));
    params[if whole { "sources" } else { "curves" }] = json!(curves);
    // A 3D sketch nobody chose a plane for has no normal of its own to project along.
    if surface_along_curves() || crate::sketch3d::no_plane_chosen(app) {
        params["direction"] = json!("curve");
    }
    // The option is shown off for picks it does not work with ([`surface_past_edge_refusal`]).
    if surface_past_edge() && surface_past_edge_refusal(app, tool).is_none() {
        params["past_edge"] = json!(true);
    }
    match app.run(tool.cmd, params) {
        Ok(v) => {
            tool.picks.clear();
            tool.surface.sources.clear();
            tool.surface.targets.clear();
            tool.surface.picking_targets = false;
            let left_out: Vec<&str> = v
                .get("skipped")
                .and_then(Value::as_array)
                .map(|s| s.iter().filter_map(|c| c.get("curve").and_then(Value::as_str)).collect())
                .unwrap_or_default();
            // A curve the face's surface could not be continued far enough for stops short of its
            // end: say so, unless curves were left out, which is said instead.
            let cut = v.get("cut_at_edge").and_then(Value::as_array).is_some_and(|cut| !cut.is_empty());
            if left_out.is_empty() && cut {
                let text = tr!(app, "ui.project_surface_cut_at_edge").to_string();
                app.set_status(text, false);
            } else if left_out.is_empty() {
                app.set_tool_hint(project_to_surface_hint(app, tool));
            } else {
                // On one face each source curve that lands makes one link.
                let links = || v.get("links").and_then(Value::as_array).map_or(0, Vec::len);
                let landed = if whole { links() } else { curves.len().saturating_sub(left_out.len()) };
                let landed = landed.to_string();
                let count = left_out.len().to_string();
                let names = left_out.join(", ");
                let text = if several && whole {
                    tr!(app, "sketch.surface.skipped", curves = &names).to_string()
                } else if several {
                    tr!(app, "sketch.hint.project_to_surface.left_out_faces", landed = &landed, count = &count, curves = &names).to_string()
                } else {
                    tr!(app, "sketch.hint.project_to_surface.left_out", landed = &landed, count = &count, curves = &names).to_string()
                };
                // Curve ids are names, so the text is shown as built.
                app.set_localized_status(text, true);
            }
        }
        Err(e) => app.set_status(e, true),
    }
}

/// What Project to Surface asks for next: curves; with curves picked, the face (or more, and that
/// Shift picks several faces); with faces picked too, the last face.
fn project_to_surface_hint(app: &SolveApp, tool: &Tool) -> String {
    if tool.surface.picking_targets {
        return tr!(app, "sketch.surface.pick_targets").to_string();
    }
    if !tool.surface.quick() {
        return tr!(app, "sketch.surface.pick_sources").to_string();
    }
    let faces = tool.surface.targets.len();
    let count = surface_source_count(tool);
    if count == 0 && faces == 0 {
        tr!(app, "sketch.hint.project_to_surface").to_string()
    } else if faces == 0 {
        let count = count.to_string();
        let face = tr!(app, "sketch.hint.project_to_surface.face", count = &count).to_string();
        format!("{face}. {}", tr!(app, "sketch.hint.project_to_surface.add_faces"))
    } else {
        tr!(app, "sketch.hint.project_to_surface.last_face", count = &count.to_string(), faces = &faces.to_string()).to_string()
    }
}

/// What the running tool has picked to project and to project onto, lit as selected items are
/// (#41886).
pub(crate) fn highlighted(app: &SolveApp) -> impl Iterator<Item = &Sel> {
    let tool = app.tool.as_ref().filter(|t| t.cmd == "sketch.project_to_surface");
    tool.into_iter().flat_map(|t| t.surface.sources.iter().chain(&t.surface.targets))
}

/// Put down the next point of a point tool, or confirm an extra tool's value box with Enter.
/// Typed values are checked first, so a rejected one stays in its box to be corrected rather
/// than reaching the command.
pub(crate) fn place_point(app: &mut SolveApp, tool: &mut Tool, p: (Vec2, Option<String>)) {
    if solidcraft_engine::cmd::construction_line_mode(tool.cmd).is_some() {
        crate::sketch_construction::place_point(app, tool, p);
        return;
    }
    if tool.cmd == "sketch.circle.two_tangent" && tool.picks.len() == 2 {
        if let Err(error) = crate::sketch_dims::validate(app, tool) {
            app.set_status(tr_engine_error(&error), true);
            return;
        }
        if run_entities(app, tool) {
            tool.picks.clear();
            tool.pts.clear();
            crate::sketch_dims::reset(tool);
        }
        return;
    }
    if crate::sketch_line_arc::in_arc_mode(tool) {
        crate::sketch_line_arc::place_arc(app, tool, &p);
        return;
    }
    let Some(Mode::Points(n)) = mode(tool.cmd) else { return };
    // Tangent Arc and Blend Curve take the sketch point itself, since the tangent comes from its
    // curve. When the Undo button took that point away after the click, the place clicked is no
    // answer, so the stored click goes and the tool says where to click to start over (#22766).
    if matches!(tool.cmd, "sketch.arc.tangent" | "sketch.blend_curve") && tool.pts.iter().any(|q| crate::tools::standing(app, q).1 != q.1) {
        tool.pts.clear();
        crate::sketch_dims::reset(tool);
        app.set_status(hint(tool.cmd).unwrap_or_default(), true);
        return;
    }
    if let Err(error) = crate::sketch_dims::validate(app, tool) {
        app.set_status(tr_engine_error(&error), true);
        return;
    }
    let p = crate::sketch_dims::placed(app, tool, &p);
    // Tangent Arc starts at the end of a line, arc or spline. A first click anywhere else (on a
    // line between its ends, in empty space) is refused now, saying where to click, instead of
    // failing at the second click on a point the command can't take (#10653).
    if tool.cmd == "sketch.arc.tangent" && tool.pts.is_empty() && !tangent_start(app, &p) {
        app.set_status(hint(tool.cmd).unwrap_or_default(), true);
        return;
    }
    // A spline's neighbouring points must differ: a second click on the same spot (an accidental
    // double click) is dropped, where it used to lose the whole spline on finishing (#26644).
    if matches!(tool.cmd, "sketch.spline.fit_point" | "sketch.spline.control_point" | "sketch.spline.control_point_5")
        && !crate::sketch3d::drawing(app)
        && tool.pts.last().is_some_and(|last| last.0.dist(p.0) < 1e-9)
    {
        return;
    }
    tool.pts.push(p);
    if n > 0 && tool.pts.len() >= n {
        if run_points(app, tool) {
            tool.pts.clear();
            crate::sketch_dims::reset(tool);
        } else {
            tool.pts.pop();
        }
    }
}

/// Whether a click picked a sketch point a tangent arc can start at.
fn tangent_start(app: &SolveApp, p: &(Vec2, Option<String>)) -> bool {
    let Some(id) = &p.1 else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    app.session.active_sketch.and_then(|sid| state.sketch(sid)).is_some_and(|ss| solidcraft_engine::cmd::tangent_arc_starts_at(&ss.sketch, id))
}

fn run_points(app: &mut SolveApp, t: &Tool) -> bool {
    // A stored click whose snap the Undo button took away goes as the place clicked, as
    // `run_shape` sends it, so the command does not refuse click after click (#22766).
    let pts: Vec<_> = t.pts.iter().map(|p| crate::tools::standing(app, p)).collect();
    let p = &pts;
    let width = |a: Vec2, b: Vec2, c: Vec2| -> f64 { 2.0 * (b - a).normalized().map(|d| d.cross(c - a).abs()).unwrap_or(1.0) };
    let slot_width = |fallback: f64| crate::sketch_dims::locked_value(app, t, "Width").unwrap_or_else(|| fallback.max(1e-3));
    let params = match (t.cmd, p.as_slice()) {
        ("sketch.line.midpoint", [m, e]) => json!({"mid": arg(m), "end": xy(e.0)}),
        ("sketch.arc.tangent", [s, e]) => json!({"start": arg(s), "end": xy(e.0)}),
        ("sketch.ellipse", [c, m, q]) => json!({"center": xy(c.0), "major": xy(m.0), "minor": xy(q.0), "axes": app.preferences.ellipse_axes}),
        ("sketch.conic", [a, b, x]) => {
            // The typed Rho box, or the parabola the command defaults to.
            let rho = crate::sketch_dims::locked_value(app, t, "Rho").unwrap_or(0.5);
            json!({"start": arg(a), "end": arg(b), "apex": arg(x), "rho": rho})
        }
        ("sketch.slot.center_point", [c, e, w]) => json!({"center": xy(c.0), "end": xy(e.0), "width": slot_width(width(c.0, e.0, w.0))}),
        ("sketch.slot.arc_three_point", [a, th, b, w]) => {
            json!({"start": xy(a.0), "through": xy(th.0), "end": xy(b.0), "width": slot_width(2.0 * w.0.dist(b.0))})
        }
        ("sketch.slot.arc_center", [c, a, b, w]) => {
            let r = c.0.dist(a.0);
            json!({"center": xy(c.0), "start": xy(a.0), "end": xy(b.0), "width": slot_width(2.0 * (w.0.dist(c.0) - r).abs())})
        }
        // A degree other than the cubic comes from the palette's Degree row (#12323).
        ("sketch.spline.control_point", pts) if pts.len() >= 2 && t.spline_degree != 3 => {
            json!({"points": pts.iter().map(arg).collect::<Vec<_>>(), "degree": t.spline_degree})
        }
        ("sketch.spline.fit_point" | "sketch.spline.control_point" | "sketch.spline.control_point_5", pts) if pts.len() >= 2 => {
            json!({"points": pts.iter().map(arg).collect::<Vec<_>>()})
        }
        // The palette's Continuity row; Tangent (G1), the command's default, is not sent.
        ("sketch.blend_curve", [a, b]) => match (&a.1, &b.1) {
            (Some(x), Some(y)) if app.ui.blend_curve_continuity > 1 => {
                json!({"a": x, "b": y, "continuity": crate::ui_kit::continuity::word(app.ui.blend_curve_continuity)})
            }
            (Some(x), Some(y)) => json!({"a": x, "b": y}),
            _ => return false,
        },
        ("sketch.text", [at]) => {
            crate::sketch_text::place(app, at.0, round_nice(app.cam.half_height() * 0.1));
            return true;
        }
        _ => return false,
    };
    crate::tools::draw(app, t, params).is_ok()
}

/// The Text tool's drag from `from` was let go at the tool's hover: the text goes in the box
/// between them. False: that is no box (see [`crate::sketch_text::place_box`]).
pub(crate) fn end_text_box(app: &mut SolveApp, from: Vec2) -> bool {
    let to = app.tool.as_ref().filter(|t| t.cmd == "sketch.text").and_then(|t| t.hover.as_ref()).map(|h| h.0);
    let height = round_nice(app.cam.half_height() * 0.1);
    to.is_some_and(|to| crate::sketch_text::place_box(app, from, to, height))
}

/// Drops the picks of a curve-picking tool that no longer name a curve or point of the active
/// sketch, with their click places, so the user picks again instead of the command refusing the
/// stale id on every try: the Undo button can take away a picked curve and leaves the tool on
/// (#23086). The constraint tools that pick entities (Parallel, Coincident, ...) drop theirs too, a
/// preselected pick included, and Horizontal and Vertical their first point (#23602). The
/// construction line tools drop a lost reference curve, and a segment's start with it (#23702).
/// The Dimension tool drops a lost pick and the line middles (`mid:<line>`) it snapped to on a lost
/// line; a `mid:<line>` pick stands while its line does (#23903). A node of a drawn 3D curve
/// (`<wire>.<index>`) stands for the tools that take one (#29210). An origin axis pick (`x`, `y` or
/// a JSON reference) is kept. Run on every frame before the value
/// boxes are decided, so 2-Tangent Circle's Radius box goes with the pair. After a drop the boxes
/// start over and true is returned, for the caller to show the hint.
pub(crate) fn drop_gone_picks(app: &SolveApp, t: &mut Tool) -> bool {
    let entities = matches!(mode(t.cmd), Some(Mode::Entities(_)));
    let construction = matches!(mode(t.cmd), Some(Mode::Construction));
    let aligns = t.kind == crate::tools::Kind::HorizontalVertical;
    let dimension = t.kind == crate::tools::Kind::Dimension;
    if !(entities || construction || aligns || dimension || matches!(t.kind, crate::tools::Kind::Pick(_)))
        || (t.picks.is_empty() && t.point_picks.is_empty())
    {
        return false;
    }
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = active_sketch(app).and_then(|s| st.sketch(s)) else { return false };
    // A dimension also picks a line's middle as `mid:<line>`, which stands while its line does.
    let stands = |id: &str| {
        ss.sketch.curve_index(id).is_some()
            || crate::tools::takes_drawn_3d_curve(t.cmd, Some(&ss.sketch), id)
            // A node of a drawn 3D curve, `<wire>.<index>`, for the tools that take one (#29210).
            || (ss.sketch.wire_point(id).is_some() && crate::tools::takes_drawn_3d_point(t.cmd))
            // A corner added with Include 3D Geometry, a one-point linked wire (#29215, #30208).
            || (crate::tools::takes_drawn_3d_point(t.cmd) && ss.sketch.wires.iter().any(|w| w.id == id && w.link.is_some() && w.pts.len() == 1))
            || ss.sketch.resolve_point(id).is_some()
            || id.strip_prefix("mid:").is_some_and(|line| ss.sketch.curve_index(line).is_some())
            || matches!(id, "x" | "y")
            || (crate::tools::takes_plane_pick(t.cmd)
                && (solidcraft_engine::sketch::OriginPlane::from_name(id).is_some()
                    || app.session.doc.features.iter().any(|f| {
                        matches!(f.kind, solidcraft_engine::doc::FeatureKind::ConstructionPlane { .. }) && f.name == id
                    })))
            || id.starts_with('{')
    };
    // Horizontal and Vertical keep their first point, a point's id or a line's middle, until
    // the second one is picked; a dimension keeps the middles it snapped to.
    let points_dropped = (aligns || dimension) && {
        let before = t.point_picks.len();
        t.point_picks.retain(|point| match point {
            Value::String(id) => stands(id),
            other => other.get("midpoint").and_then(Value::as_str).is_none_or(stands),
        });
        t.point_picks.len() != before
    };
    let keep: Vec<bool> = t.picks.iter().map(|id| stands(id)).collect();
    if keep.iter().all(|k| *k) {
        return points_dropped;
    }
    // Each click adds its pick and its place together, after any preselected picks, which have
    // no place: the places belong to the last picks.
    let offset = t.picks.len().saturating_sub(t.pts.len());
    let mut i = offset;
    t.pts.retain(|_| {
        let kept = keep.get(i).copied().unwrap_or(true);
        i = i.saturating_add(1);
        kept
    });
    let mut flags = keep.iter();
    t.picks.retain(|_| flags.next().copied().unwrap_or(true));
    // A dimension's first pick turns into its line's middle when a second entity joins; the middle
    // stays among the snapped points. With the second one gone, the pick is the line again, as a
    // first click on the middle leaves it.
    if dimension
        && let [only] = t.picks.as_mut_slice()
        && let Some(line) = only.strip_prefix("mid:").map(str::to_string)
    {
        *only = line;
    }
    crate::sketch_dims::reset(t);
    // A constraint tool ends on a right-click whatever it holds; only a tool that applies on one
    // keeps on for it, and a construction line tool, whose right-click clears its reference and
    // keeps on.
    t.picks_dropped = (entities || construction) && t.picks.is_empty();
    true
}

/// A right-click on the view while a tool runs: true when the Undo button just took every pick
/// of a curve-picking tool away, so the right-click that was meant to apply keeps the tool on for
/// the user to pick again, as a pick still standing would (#23086). Esc still ends the tool.
pub(crate) fn keep_on_right_click(app: &mut SolveApp) -> bool {
    app.tool.as_mut().is_some_and(|t| std::mem::take(&mut t.picks_dropped) && t.picks.is_empty())
}

/// Where on the active sketch the hit for entity `id` is, in sketch coordinates. A body's edge is
/// named by its reference ([`model_ref`]), and its place is the click's, seen square to the sketch.
pub(crate) fn hit_place(app: &SolveApp, hits: &[Hit], id: &str) -> Option<Vec2> {
    let sid = active_sketch(app)?;
    let st = crate::open_meshing::session_world(&app.session);
    let plane = st.sketch(sid)?.plane;
    hits.iter().find_map(|h| match h {
        Hit::SketchPoint { sketch, id: hit, at } if *sketch == sid && hit == id => Some(*at),
        Hit::SketchCurve { sketch, id: hit, point, .. } if *sketch == sid && hit == id => Some(plane.to_local(*point)),
        Hit::Edge { point, .. } if model_ref(app, h).map(|r| r.to_string()).as_deref() == Some(id) => Some(plane.to_local(*point)),
        _ => None,
    })
}

/// Where on the active sketch the click on another sketch's curve is, in sketch coordinates: that
/// curve is picked as its projection, which the hits do not name.
pub(crate) fn foreign_curve_place(app: &SolveApp, hits: &[Hit]) -> Option<Vec2> {
    let sid = active_sketch(app)?;
    let st = crate::open_meshing::session_world(&app.session);
    let plane = st.sketch(sid)?.plane;
    hits.iter().find_map(|h| match h {
        Hit::SketchCurve { sketch, point, .. } if *sketch != sid => Some(plane.to_local(*point)),
        _ => None,
    })
}

fn run_entities(app: &mut SolveApp, t: &Tool) -> bool {
    let k = &t.picks;
    let params = match t.cmd {
        "sketch.constraint.curvature" => json!({"a": k[0], "b": k[1]}),
        "sketch.circle.two_tangent" => {
            let r = crate::sketch_dims::locked_expression(t, "Radius")
                .map_or_else(|| json!(two_tangent_default_radius(app, t)), |expression| json!(crate::sketch_dims::sent_length(app, expression)));
            // Between the two clicks: each lies on its curve, so the circle in the corner they
            // span is the one nearest their midpoint (#3141).
            let near = xy(t.pts.iter().fold(Vec2::ZERO, |a, p| a + p.0) / t.pts.len().max(1) as f64);
            json!({"curves": k, "radius": r, "near": near})
        }
        "sketch.circle.three_tangent" => {
            // Start inside the three picks.
            let c = t.pts.iter().fold(Vec2::ZERO, |a, p| a + p.0) / t.pts.len().max(1) as f64;
            json!({"curves": k, "near": xy(c)})
        }
        "sketch.constrainer" => json!({"entities": k}),
        "sketch.constraint.polygon" => json!({"lines": k}),
        _ => return false,
    };
    app.run(t.cmd, params).is_ok()
}

/// Finish Sketch with a spline still being placed: add the spline to the sketch before the
/// drawing tool goes away, as a right-click does (#7958). False when the command refused the
/// points: the tool and its points stay, so the sketch stays open and the error can be
/// corrected. A spline with fewer than two points makes no curve and is left as it was.
/// Cancel Sketch never comes here.
pub(crate) fn commit_pending_spline(app: &mut SolveApp) -> bool {
    let Some(mut tool) =
        app.tool.take_if(|tool| matches!(tool.cmd, "sketch.spline.fit_point" | "sketch.spline.control_point" | "sketch.spline.control_point_5"))
    else {
        return true;
    };
    if tool.pts.len() < 2 {
        app.tool = Some(tool);
        return true;
    }
    let added = run_points(app, &tool);
    if added {
        tool.pts.clear();
        crate::sketch_dims::reset(&mut tool);
    }
    app.tool = Some(tool);
    added
}

/// Right-click with an extra tool: finish a chain or move to the next stage. Returns false
/// when the tool should be dropped.
pub fn finish(app: &mut SolveApp, tool: &mut Tool) -> bool {
    // Esc or a right click ends the comb tool and turns its analysis off.
    if tool.cmd == "inspect.curvature_comb" {
        let _ = app.run(tool.cmd, json!({"clear": true}));
        return false;
    }
    let Some(m) = mode(tool.cmd) else { return false };
    match m {
        Mode::Points(0) if tool.pts.len() >= 2 => {
            run_points(app, tool);
            tool.pts.clear();
            true
        }
        Mode::Entities(0) if !tool.picks.is_empty() => {
            let applied = run_entities(app, tool);
            tool.picks.clear();
            tool.pts.clear();
            !(applied && tool.preselected)
        }
        Mode::Steps if tool.cmd == "sketch.project_to_surface" && !tool.surface.quick() => {
            if tool.surface.picking_targets || surface_source_count(tool) == 0 {
                return false;
            }
            tool.surface.picking_targets = true;
            app.set_tool_hint(project_to_surface_hint(app, tool));
            true
        }
        // Intersection Curve: the right-click starts the picks over (#11048).
        Mode::Steps if tool.cmd == "sketch.intersection_curve" && !tool.picks.is_empty() => {
            tool.picks.clear();
            app.set_tool_hint(crate::tools::hint(tool.cmd));
            true
        }
        // Project to Surface with faces picked: they are dropped, the curves stay (#41886).
        Mode::Steps if tool.cmd == "sketch.project_to_surface" && tool.surface.quick() && !tool.surface.targets.is_empty() => {
            tool.surface.targets.clear();
            app.set_tool_hint(project_to_surface_hint(app, tool));
            true
        }
        Mode::Steps if !tool.picks.is_empty() && tool.picks.last().is_some_and(|x| x != "|") => {
            tool.picks.push("|".into());
            true
        }
        _ if !tool.pts.is_empty() || !tool.picks.is_empty() => {
            tool.pts.clear();
            tool.picks.clear();
            true
        }
        _ => false,
    }
}

type SolvedSketchRef = std::sync::Arc<solidcraft_engine::doc::SolvedSketch>;

/// The shown state's solve of `sketch`, shared.
fn solved_sketch(app: &SolveApp, sketch: u64) -> Option<SolvedSketchRef> {
    crate::open_meshing::session_world(&app.session).sketches.iter().find(|s| s.feature == sketch).cloned()
}

/// Which sketch state a hover cache was made from: the design revision and the solve itself,
/// held weakly so its place is not reused while the cache remembers it (a live drag swaps in a
/// new solve without a new revision).
struct SketchStateKey {
    revision: u64,
    solve: std::sync::Weak<solidcraft_engine::doc::SolvedSketch>,
    curve: String,
}

impl SketchStateKey {
    fn new(app: &SolveApp, solve: &SolvedSketchRef, curve: &str) -> SketchStateKey {
        SketchStateKey { revision: app.session.revision, solve: std::sync::Arc::downgrade(solve), curve: curve.to_string() }
    }
    fn matches(&self, app: &SolveApp, solve: &SolvedSketchRef, curve: &str) -> bool {
        self.revision == app.session.revision && std::ptr::eq(self.solve.as_ptr(), std::sync::Arc::as_ptr(solve)) && self.curve == curve
    }
}

/// Trim's hover over one curve: the cuts on it, made once per sketch state (they intersect the
/// curve with every other one), and the last piece the cursor chose (the viewport's hover and the
/// preview both ask for it each frame).
struct TrimHoverCache {
    key: SketchStateKey,
    hover: Option<solidcraft_engine::cmd::TrimHover>,
    piece: Option<([u64; 2], Option<Vec<Vec2>>)>,
}

/// Extend's preview of one curve, per sketch state and growing end (it depends on the cursor
/// only through the end, [`solidcraft_engine::cmd::extend_end_at`]).
struct ExtendPreviewCache {
    key: SketchStateKey,
    at_b: bool,
    piece: Option<Vec<Vec2>>,
}

thread_local! {
    static TRIM_HOVER: RefCell<Option<TrimHoverCache>> = const { RefCell::new(None) };
    static EXTEND_PREVIEW: RefCell<Option<ExtendPreviewCache>> = const { RefCell::new(None) };
}

/// With Trim active and the cursor over curve `id` of `sketch` (the active sketch): the piece a
/// click takes away (#3052), which the hover shows in place of the whole curve. `None` with
/// another tool, or for a curve trim cuts otherwise (`solidcraft_engine::cmd::trim_piece`).
pub(crate) fn trim_hover_piece(app: &SolveApp, sketch: u64, id: &str) -> Option<Vec<Vec2>> {
    let tool = app.tool.as_ref().filter(|t| t.cmd == "sketch.trim")?;
    let (at, _) = tool.hover.as_ref()?;
    if active_sketch(app) != Some(sketch) {
        return None;
    }
    let solve = solved_sketch(app, sketch)?;
    let cursor = [at.x.to_bits(), at.y.to_bits()];
    TRIM_HOVER.with(|c| {
        let mut c = c.borrow_mut();
        let cache = match c.take() {
            Some(cache) if cache.key.matches(app, &solve, id) => c.insert(cache),
            _ => c.insert(TrimHoverCache {
                key: SketchStateKey::new(app, &solve, id),
                hover: solidcraft_engine::cmd::trim_hover(&solve.sketch, id),
                piece: None,
            }),
        };
        if let Some((k, piece)) = &cache.piece
            && *k == cursor
        {
            return piece.clone();
        }
        let piece = cache.hover.as_ref().and_then(|h| h.piece(*at));
        cache.piece = Some((cursor, piece.clone()));
        piece
    })
}

/// Extend preview: the geometry that would be added, based on the hover position over curve `id`
/// of `sketch`. Returns None when extend is not active or the geometry does not support a
/// preview. An arc grows along its own circle, in either direction, as a new arc.
fn extend_preview_piece(app: &SolveApp, sketch: u64, id: &str) -> Option<Vec<Vec2>> {
    // A pending pair pick (the first curve of the two-curve form) hides the single-curve preview.
    let tool = app.tool.as_ref().filter(|t| t.cmd == "sketch.extend" && t.picks.is_empty())?;
    let hover = tool.hover.as_ref()?;
    if active_sketch(app) != Some(sketch) {
        return None;
    }
    let solve = solved_sketch(app, sketch)?;
    let sk = &solve.sketch;
    let ci = sk.curve_index(id)?;
    // An infinite line in the way is cut short about the cursor, so the preview then follows it.
    let at_b = solidcraft_engine::cmd::extend_end_at(sk, ci, hover.0).filter(|_| !sk.curves.iter().any(|c| c.infinite));
    let Some(at_b) = at_b else { return extend_preview_uncached(sk, ci, hover.0) };
    EXTEND_PREVIEW.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(cache) = c.as_ref()
            && cache.at_b == at_b
            && cache.key.matches(app, &solve, id)
        {
            return cache.piece.clone();
        }
        let piece = extend_preview_uncached(sk, ci, hover.0);
        *c = Some(ExtendPreviewCache { key: SketchStateKey::new(app, &solve, id), at_b, piece: piece.clone() });
        piece
    })
}

/// [`extend_preview_piece`] worked out afresh.
fn extend_preview_uncached(sk: &solidcraft_engine::sketch::Sketch, ci: usize, hover_pos: Vec2) -> Option<Vec<Vec2>> {
    let kind = sk.curves.get(ci)?.kind.clone();
    // Arcs extend along their circle either way round, up to the first geometry in the way.
    if let solidcraft_engine::sketch::CurveKind::Arc { .. } = kind {
        return solidcraft_engine::cmd::extend_arc_preview(sk, ci, hover_pos);
    }
    // Open splines carry their end span on, up to the first geometry in the way.
    if let solidcraft_engine::sketch::CurveKind::Spline { periodic: false, .. } = kind {
        return solidcraft_engine::cmd::extend_spline_preview(sk, ci, hover_pos);
    }
    // Conics carry on along the conic itself.
    if let solidcraft_engine::sketch::CurveKind::Conic { .. } = kind {
        return solidcraft_engine::cmd::extend_conic_preview(sk, ci, hover_pos);
    }
    let solidcraft_engine::sketch::CurveKind::Line { a, b } = kind else { return None };
    let at_b = hover_pos.dist(sk.point(b)?) <= hover_pos.dist(sk.point(a)?);
    let end = sk.point(if at_b { b } else { a })?;
    let hit = solidcraft_engine::cmd::extend_preview(sk, ci, hover_pos)?;
    Some(vec![end, hit])
}

/// 3D world polyline of the piece Trim would remove from drawn 3D wire `id`, when Trim is active.
pub(crate) fn trim_hover_piece_3d(app: &SolveApp, sketch: u64, id: &str, hit_point: Vec3) -> Option<Vec<Vec3>> {
    app.tool.as_ref().filter(|t| t.cmd == "sketch.trim")?;
    if active_sketch(app) != Some(sketch) {
        return None;
    }
    solidcraft_engine::cmd::trim_wire_piece(&app.session, sketch, id, solidcraft_engine::sketch::WirePick::World(hit_point))
}

/// 3D world polyline Extend would add to drawn 3D wire `id`, when single-curve Extend is active.
fn extend_preview_piece_3d(app: &SolveApp, sketch: u64, id: &str, hit_point: Vec3) -> Option<Vec<Vec3>> {
    app.tool.as_ref().filter(|t| t.cmd == "sketch.extend" && t.picks.is_empty())?;
    if active_sketch(app) != Some(sketch) {
        return None;
    }
    solidcraft_engine::cmd::extend_wire_preview(&app.session, sketch, id, solidcraft_engine::sketch::WirePick::World(hit_point))
}

/// Rubber band for point tools and pick markers.
pub fn preview(app: &SolveApp, t: &Tool, painter: &egui::Painter, proj: &Proj) {
    if solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some() {
        crate::sketch_construction::preview(app, t, painter, proj);
        return;
    }
    let Some(sid) = active_sketch(app) else { return };
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = st.sketch(sid) else { return };
    let to = |p: Vec2| proj.to_screen(ss.plane.to_world(p));
    let tk = solidcraft_theme::Tokens::get();
    if let Some(crate::viewport::Hit::SketchCurve { sketch, id, point, .. }) = &app.viewport.hover {
        let trim_world = trim_hover_piece(app, *sketch, id)
            .map(|piece| piece.iter().map(|p| ss.plane.to_world(*p)).collect::<Vec<_>>())
            .or_else(|| trim_hover_piece_3d(app, *sketch, id, *point));
        if let Some(world) = trim_world {
            // In the error colour, thicker than a hover: it is what the click deletes.
            crate::tools::paint_sketch_path(
                &world,
                0,
                0.0,
                painter,
                proj,
                Stroke::new(crate::prefs::sketch_highlight_width(&app.preferences, 4.5), tk.error),
            );
        }
        // Extend preview: the line or arc that would be added (or the end that would move).
        let extend_world = extend_preview_piece(app, *sketch, id)
            .map(|preview_line| preview_line.iter().map(|p| ss.plane.to_world(*p)).collect::<Vec<_>>())
            .or_else(|| extend_preview_piece_3d(app, *sketch, id, *point));
        if let Some(world) = extend_world {
            // Draw the preview extension line using preview_new color (same as fillet/chamfer preview)
            crate::tools::paint_sketch_path(
                &world,
                0,
                0.0,
                painter,
                proj,
                Stroke::new(crate::prefs::sketch_line_width(&app.preferences, 2.0), tk.preview_new.gamma_multiply(0.9)),
            );
        }
    }
    let stroke = Stroke::new(1.5, tk.sketch_accent);
    // What is being drawn is as thick as the sketch's curves (#12374).
    let drawn = Stroke::new(crate::prefs::sketch_line_width(&app.preferences, 1.5), tk.sketch_accent);
    // A Trim drag: the pieces it will remove, then the path drawn so far.
    if t.cmd == "sketch.trim" && !t.pts.is_empty() {
        TRIM_REMOVED.with(|r| {
            for piece in r.borrow().iter() {
                let line: Vec<Pos2> = piece.iter().filter_map(|p| to(*p)).collect();
                painter.add(egui::Shape::line(line, Stroke::new(4.0, tk.error.gamma_multiply(0.8))));
            }
        });
        let path: Vec<Pos2> = t.pts.iter().filter_map(|p| to(p.0)).collect();
        painter.add(egui::Shape::line(path, stroke));
        return;
    }
    if !crate::tools::is_constraint_pick_tool(t)
        && let Some((hp, snap)) = &t.hover
        && let Some(sp) = to(*hp)
    {
        painter.circle_stroke(sp, if snap.is_some() { 6.0 } else { 3.0 }, stroke);
    }
    let faint = Stroke::new(1.0, tk.sketch_accent.gamma_multiply(0.6));
    let mode = crate::sketch_palette::mode(app);
    for w in t.pts.windows(2) {
        crate::tools::paint_sketch_path(&[ss.plane.to_world(w[0].0), ss.plane.to_world(w[1].0)], mode, 0.0, painter, proj, faint);
    }
    // Placing a conic's apex: the curve is the preview, and the two tangent legs it is built
    // from are a faint guide. A full-strength cursor rubber band here read as a straight line
    // being drawn rather than as a curve being shaped.
    let legs = t.cmd == "sketch.conic" && t.pts.len() == 2;
    if let (Some(last), Some((h, _))) = (t.pts.last(), t.hover.as_ref()) {
        let hw = ss.plane.to_world(*h);
        if legs {
            if let Some(first) = t.pts.first() {
                crate::tools::paint_sketch_path(&[ss.plane.to_world(first.0), hw], mode, 0.0, painter, proj, faint);
            }
            crate::tools::paint_sketch_path(&[ss.plane.to_world(last.0), hw], mode, 0.0, painter, proj, faint);
        } else if crate::sketch_line_arc::in_arc_mode(t) {
            // The Line tool switched to tangent arcs: the arc a click makes, or (straight ahead,
            // where there is none) only a faint guide.
            match crate::sketch_line_arc::preview_arc(&ss.sketch, t, *h) {
                Some(arc) => crate::tools::paint_preview_curve(arc, &ss.plane, painter, proj, drawn, mode),
                None => crate::tools::paint_sketch_path(&[ss.plane.to_world(last.0), hw], mode, 0.0, painter, proj, faint),
            }
        } else {
            crate::tools::paint_sketch_path(&[ss.plane.to_world(last.0), hw], mode, 0.0, painter, proj, drawn);
        }
    }
    if let Some(hover) = t.hover.as_ref()
        && let Some(curve) = crate::tools::preview_curve(
            t,
            crate::sketch_dims::shown(app, t, hover),
            None,
            crate::sketch_dims::locked_value(app, t, "Rho"),
            crate::sketch_dims::locked_value(app, t, "Width"),
        )
    {
        crate::tools::paint_preview_curve(curve, &ss.plane, painter, proj, drawn, crate::sketch_palette::mode(app));
    }
    // Picked curves and points highlighted with normal selection styling.
    let mut display_budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
    for id in t.picks.iter().filter(|x| *x != "|") {
        if let Some(ci) = ss.sketch.curve_index(id) {
            crate::tools::highlight_curve(app, &ss.sketch, ci, &ss.plane, painter, proj, &mut display_budget);
        } else if let Some(w) = ss.sketch.wire_index(id).and_then(|wi| ss.sketch.wires.get(wi)) {
            let sel = Stroke::new(crate::prefs::sketch_highlight_width(&app.preferences, 3.5), solidcraft_theme::Tokens::view().sel_edge);
            crate::tools::paint_sketch_path(&w.pts, 0, 0.0, painter, proj, sel);
        } else if let Some(sp) = ss.sketch.wire_point(id).and_then(|p| ss.sketch.wire_point_at(&p)).and_then(|p| proj.to_screen(p)) {
            crate::tools::highlight_point(painter, sp);
        } else if let Some(sp) = ss.sketch.resolve_point(id).and_then(|pi| ss.sketch.point(pi)).and_then(to) {
            crate::tools::highlight_point(painter, sp);
        } else if crate::tools::is_constraint_pick_tool(t)
            && let Some(sp) = serde_json::from_str(id).ok().and_then(|pick| crate::tools::external_pick_screen_pos(app, &pick, proj))
        {
            // A body's edge selected before Curvature started, lit where the other constraints light it.
            crate::tools::highlight_point(painter, sp);
        } else if let Ok(pick) = serde_json::from_str::<Value>(id)
            && let Some(ext) = pick.get("sketch").and_then(Value::as_u64).and_then(|s| st.sketch(s))
            && let Some(curve) = pick.get("curve").and_then(Value::as_str)
        {
            // A curve of another sketch (Project to Surface, Intersection Curve) is lit in that
            // sketch's own plane (#15083).
            if let Some(ci) = ext.sketch.curve_index(curve) {
                crate::tools::highlight_curve(app, &ext.sketch, ci, &ext.plane, painter, proj, &mut display_budget);
            } else if let Some(w) = ext.sketch.wire_index(curve).and_then(|wi| ext.sketch.wires.get(wi)) {
                let sel = Stroke::new(crate::prefs::sketch_highlight_width(&app.preferences, 3.5), solidcraft_theme::Tokens::view().sel_edge);
                crate::tools::paint_sketch_path(&w.pts, 0, 0.0, painter, proj, sel);
            }
        }
    }
}

/// Constraint glyphs of the active sketch: a small badge per constraint at its anchor
/// (failing ones in `sketch_conflict`).
/// Glyph size and spacing (screen pixels) at the default `constraint_glyph_scale` of 1.
const GLYPH: f32 = 15.0;

/// The `constraint_glyph_scale` values Preferences › Sketch offers and the glyphs honour (#10794).
pub const GLYPH_SCALES: std::ops::RangeInclusive<f32> = 1.0..=3.0;

/// The side of a constraint glyph on screen for the `constraint_glyph_scale` preference. A value
/// outside [`GLYPH_SCALES`] (a hand-edited settings file) is brought into it; one that is not a
/// number gives the default size.
pub fn glyph_px(scale: f32) -> f32 {
    let scale = if scale.is_finite() { scale.clamp(*GLYPH_SCALES.start(), *GLYPH_SCALES.end()) } else { 1.0 };
    GLYPH * scale
}

/// How far below and to the right of the pointer's hot spot a cursor can reach (screen pixels):
/// an arrow or a hand hangs down and to the right of the point it marks.
const CURSOR_REACH: f32 = 32.0;

/// The widest the hovered glyph's label text may be in `bounds`: the view less the label's
/// 3-pixel padding on each side (#10794).
pub(crate) fn glyph_label_wrap_width(bounds: egui::Rect) -> f32 {
    (bounds.width() - 6.0).max(1.0)
}

/// Where the hovered glyph's label goes (its background, `size` included): above the glyph and the
/// pointer, where no cursor reaches, so the cursor never hides it (#10794). Without room above in
/// `bounds`, it goes to the left of both; without room there either, below them, past the cursor,
/// or to the right of the cursor. When none of those fits (a wrapped label in a short view), it is
/// cut to whichever of those sides of the view has the most room, still clear of the cursor; only
/// when no side has any room is it kept inside `bounds` regardless, cut to the view's height.
pub fn glyph_label_rect(pointer: Pos2, glyph: egui::Rect, size: egui::Vec2, bounds: egui::Rect) -> egui::Rect {
    const GAP: f32 = 6.0;
    let fit_x = |left: f32| left.min(bounds.right() - size.x).max(bounds.left());
    let fit_y = |top: f32| top.min(bounds.bottom() - size.y).max(bounds.top());
    let above = pointer.y.min(glyph.top()) - GAP - size.y;
    if above >= bounds.top() {
        return egui::Rect::from_min_size(egui::pos2(fit_x(glyph.left()), above), size);
    }
    let left = pointer.x.min(glyph.left()) - GAP - size.x;
    if left >= bounds.left() && size.y <= bounds.height() {
        let top = fit_y(glyph.center().y - size.y * 0.5);
        return egui::Rect::from_min_size(egui::pos2(left, top), size);
    }
    let below = (pointer.y + CURSOR_REACH).max(glyph.bottom()) + GAP;
    if below + size.y <= bounds.bottom() {
        return egui::Rect::from_min_size(egui::pos2(fit_x(glyph.left()), below), size);
    }
    let right = (pointer.x + CURSOR_REACH).max(glyph.right()) + GAP;
    if right + size.x <= bounds.right() && size.y <= bounds.height() {
        return egui::Rect::from_min_size(egui::pos2(right, fit_y(glyph.center().y - size.y * 0.5)), size);
    }
    // No side holds the whole label: cut it to the cursor-free side of the view with the most
    // room, so it never covers the pointer or the cursor.
    let beside = glyph.center().y - size.y * 0.5;
    let sides = [
        (egui::Rect::from_min_max(bounds.min, egui::pos2(bounds.right(), above + size.y)), egui::pos2(glyph.left(), above)),
        (egui::Rect::from_min_max(bounds.min, egui::pos2(left + size.x, bounds.bottom())), egui::pos2(left, beside)),
        (egui::Rect::from_min_max(egui::pos2(bounds.left(), below), bounds.max), egui::pos2(glyph.left(), below)),
        (egui::Rect::from_min_max(egui::pos2(right, bounds.top()), bounds.max), egui::pos2(right, beside)),
    ];
    let room = |side: &egui::Rect| side.width().clamp(0.0, size.x) * side.height().clamp(0.0, size.y);
    let mut best: Option<(egui::Rect, egui::Pos2)> = None;
    for (side, at) in sides {
        if room(&side) > best.map_or(0.0, |(b, _)| room(&b)) {
            best = Some((side, at));
        }
    }
    if let Some((side, at)) = best {
        let x = at.x.min(side.right() - size.x).max(side.left());
        let y = at.y.min(side.bottom() - size.y).max(side.top());
        return egui::Rect::from_min_size(egui::pos2(x, y), size).intersect(side);
    }
    let fitted = egui::Rect::from_min_size(egui::pos2(fit_x(glyph.left()), fit_y(below)), size);
    egui::Rect::from_min_max(fitted.min, egui::pos2(fitted.max.x, fitted.max.y.min(bounds.bottom())))
}

/// Screen pixels per millimetre of the sketch plane below which constraint glyphs hide when the
/// `hide_constraint_glyphs_zoomed_out` preference is on (#8980). About two pixels per millimetre:
/// a 10 mm feature is then smaller than a glyph.
pub const MIN_GLYPH_PX_PER_MM: f32 = 2.0;

/// Below `MIN_GLYPH_PX_PER_MM`, glyphs still draw while the sketch's points and curves span at
/// least this many screen pixels (the larger side of their bounds), twenty glyphs across (#10518):
/// a large sketch that still fills the view keeps its glyphs; a small one far away loses them, as
/// before.
pub const MIN_GLYPH_SPAN_PX: f32 = 20.0 * GLYPH;

/// Whether constraint glyphs should draw at this sketch-plane scale (#8980), given how large the
/// sketch is on screen (`span_px`, only measured when zoomed out, #10518).
pub fn constraint_glyphs_visible_at_scale(px_per_mm: f32, hide_when_zoomed_out: bool, span_px: impl FnOnce() -> f32) -> bool {
    !hide_when_zoomed_out || px_per_mm >= MIN_GLYPH_PX_PER_MM || span_px() >= MIN_GLYPH_SPAN_PX
}

/// The larger side, in screen pixels, of the bounds of planar geometry and 3D wire fit points. It
/// stops measuring once that reaches `MIN_GLYPH_SPAN_PX`, so a large sketch costs no more.
fn sketch_span_px(ss: &solidcraft_engine::doc::SolvedSketch, proj: &Proj) -> f32 {
    let sk = &ss.sketch;
    let at = sk.points.iter().map(|p| p.pos).chain((0..sk.curves.len()).flat_map(|c| sk.polyline(c)));
    let mut r = egui::Rect::NOTHING;
    let world = at.map(|q| ss.plane.to_world(q)).chain(sk.wires.iter().flat_map(|w| w.fit.iter().copied()));
    for q in world {
        if let Some(p) = proj.to_screen(q) {
            r.extend_with(p);
            if r.width().max(r.height()) >= MIN_GLYPH_SPAN_PX {
                return r.width().max(r.height());
            }
        }
    }
    if r.min.x <= r.max.x { r.width().max(r.height()) } else { 0.0 }
}

/// The constraints that draw a glyph: no dimensions, one MidPoint glyph where lines' midpoints
/// meet, and a pattern's constraints once, on its first instance.
fn glyph_constraints(sk: &solidcraft_engine::sketch::Sketch) -> impl Iterator<Item = &solidcraft_engine::sketch::Constraint> {
    let mut midpoints = std::collections::HashSet::new();
    sk.constraints.iter().filter(move |c| {
        if c.kind.is_dimension() {
            return false;
        }
        if let solidcraft_engine::sketch::ConstraintKind::Midpoint { p, .. } = c.kind
            && !c.driven
            && !midpoints.insert(p)
        {
            return false;
        }
        !(matches!(
            c.kind,
            solidcraft_engine::sketch::ConstraintKind::PatternPoint { .. } | solidcraft_engine::sketch::ConstraintKind::PatternRadius { .. }
        ) && !sk.patterns.iter().any(|p| p.instances.first().and_then(|i| i.constraints.first()) == Some(&c.id)))
    })
}

/// Whether a constraint refers to the selected point or curve. Selecting a point also
/// exposes constraints on curves that use that point, so clicking a tangent endpoint can
/// reveal its line/circle constraint without turning on every other badge (#18817).
fn constraint_matches_selection(
    sk: &solidcraft_engine::sketch::Sketch,
    kind: &solidcraft_engine::sketch::ConstraintKind,
    selected: &[solidcraft_engine::Sel],
) -> bool {
    let (curves, points) = constraint_entities(kind);
    selected.iter().any(|item| match item {
        solidcraft_engine::Sel::SketchCurve { id, .. } => curves.iter().any(|&index| sk.curves.get(index).is_some_and(|curve| curve.id == *id)),
        solidcraft_engine::Sel::SketchPoint { id } => {
            points.iter().any(|&index| sk.points.get(index).is_some_and(|point| point.id == *id))
                || curves.iter().any(|&index| {
                    sk.curves
                        .get(index)
                        .is_some_and(|curve| curve.kind.point_ids().into_iter().any(|p| sk.points.get(p).is_some_and(|point| point.id == *id)))
                })
        }
        _ => false,
    })
}

/// A shared glyph is visible when any constraint represented by it qualifies. In
/// particular, a failing or selected second Midpoint constraint must not disappear
/// because glyph_constraints() chose the first as the displayed representative.
fn glyph_group_visible_when_selected(
    sk: &solidcraft_engine::sketch::Sketch,
    id: &str,
    selected: &[solidcraft_engine::Sel],
    picked: Option<&str>,
    is_failing: impl Fn(&String) -> bool,
) -> bool {
    let group = glyph_group(sk, id);
    sk.constraints.iter().filter(|c| group.contains(&c.id)).any(|c| {
        is_failing(&c.id)
            || picked == Some(c.id.as_str())
            || selected.iter().any(|sel| matches!(sel, solidcraft_engine::Sel::SketchConstraint { id } if id == &c.id))
            || constraint_matches_selection(sk, &c.kind, selected)
    })
}

/// Pixels on screen for one millimetre along the sketch plane's U axis, near the plane origin.
pub(crate) fn sketch_px_per_mm(plane: &Plane, proj: &Proj) -> Option<f32> {
    let a = proj.to_screen(plane.to_world(Vec2::ZERO))?;
    let b = proj.to_screen(plane.to_world(Vec2::new(1.0, 0.0)))?;
    Some(a.distance(b))
}

/// The constraint kind's name in the interface language, used by the glyph hover label.
/// `ConstraintKind::name()` is the stable English key the glyph icons also use, so the match
/// keeps that spelling and only changes what the reader sees.
fn constraint_name(app: &SolveApp, kind: &solidcraft_engine::sketch::ConstraintKind) -> String {
    match kind.name() {
        "Pattern" => tr!(app, "ui.sketch_constraint_name.pattern").to_string(),
        "Coincident" => tr!(app, "ui.sketch_constraint_name.coincident").to_string(),
        "PointAlong" => tr!(app, "ui.sketch_constraint_name.point_along").to_string(),
        "Horizontal" => tr!(app, "ui.sketch_constraint_name.horizontal").to_string(),
        "Vertical" => tr!(app, "ui.sketch_constraint_name.vertical").to_string(),
        "Parallel" => tr!(app, "ui.sketch_constraint_name.parallel").to_string(),
        "Perpendicular" => tr!(app, "ui.sketch_constraint_name.perpendicular").to_string(),
        "Collinear" => tr!(app, "ui.sketch_constraint_name.collinear").to_string(),
        "Tangent" => tr!(app, "ui.sketch_constraint_name.tangent").to_string(),
        "Equal" => tr!(app, "ui.sketch_constraint_name.equal").to_string(),
        "Concentric" => tr!(app, "ui.sketch_constraint_name.concentric").to_string(),
        "MidPoint" => tr!(app, "ui.sketch_constraint_name.midpoint").to_string(),
        "Symmetry" => tr!(app, "ui.sketch_constraint_name.symmetry").to_string(),
        "Fix" => tr!(app, "ui.sketch_constraint_name.fix").to_string(),
        "Pierce" => tr!(app, "ui.sketch_constraint_name.pierce").to_string(),
        "LinearDimension" => tr!(app, "ui.sketch_constraint_name.linear_dimension").to_string(),
        "RadialDimension" => tr!(app, "ui.sketch_constraint_name.radial_dimension").to_string(),
        "DiameterDimension" => tr!(app, "ui.sketch_constraint_name.diameter_dimension").to_string(),
        "AngularDimension" => tr!(app, "ui.sketch_constraint_name.angular_dimension").to_string(),
        "Smooth" => tr!(app, "ui.sketch_constraint_name.smooth").to_string(),
        "ArcLengthDimension" => tr!(app, "ui.sketch_constraint_name.arc_length_dimension").to_string(),
        "LinearDiameterDimension" => tr!(app, "ui.sketch_constraint_name.linear_diameter_dimension").to_string(),
        "OffsetDimension" => tr!(app, "ui.sketch_constraint_name.offset_dimension").to_string(),
        other => other.to_string(),
    }
}

/// The glyphs placed so far, by screen cell, so that a new one is compared with its neighbours
/// only: comparing with every glyph before it, every frame, made a sketch of a thousand or so
/// constraints slow to edit.
struct GlyphCells {
    side: f32,
    cells: std::collections::HashMap<(i32, i32), Vec<Pos2>>,
}

impl GlyphCells {
    /// Cells for [`GlyphCells::near`] with a reach up to `side`.
    fn new(side: f32) -> GlyphCells {
        GlyphCells { side: side.max(1.0), cells: Default::default() }
    }

    fn cell(&self, p: Pos2) -> (i32, i32) {
        ((p.x / self.side).floor() as i32, (p.y / self.side).floor() as i32)
    }

    fn add(&mut self, p: Pos2) {
        self.cells.entry(self.cell(p)).or_default().push(p);
    }

    /// The glyphs of the cells around `p`: every one within a cell's side of it, and some
    /// farther.
    fn near(&self, p: Pos2) -> impl Iterator<Item = Pos2> + '_ {
        let (x, y) = self.cell(p);
        let around = (-1..=1).flat_map(move |i| (-1..=1).map(move |j| (x.saturating_add(i), y.saturating_add(j))));
        around.filter_map(|cell| self.cells.get(&cell)).flatten().copied()
    }
}

fn glyphs(app: &SolveApp, painter: &egui::Painter, proj: &Proj, hover: Option<Pos2>) {
    let Some(sid) = active_sketch(app) else {
        crate::sketch_group_canvas::clear();
        DETACH_PREVIEW.with(|c| *c.borrow_mut() = None);
        return;
    };
    // While a dimension's value is typed, the glyphs sit where that value puts their geometry.
    let st = crate::dim_view::preview_world(app).unwrap_or_else(|| crate::open_meshing::session_world(&app.session));
    let Some(ss) = st.sketch(sid) else {
        crate::sketch_group_canvas::clear();
        DETACH_PREVIEW.with(|c| *c.borrow_mut() = None);
        return;
    };
    // The badge's side, from Preferences › Sketch (#10794); 15 px at the default.
    let glyph = glyph_px(app.preferences.constraint_glyph_scale);
    let scale = glyph / GLYPH;
    GLYPH_PX.with(|g| g.set(glyph));
    let view = (painter.ctx().viewport_id(), proj.rect);
    if ss.sketch.view.hide_constraints {
        clear_glyphs(view);
        crate::sketch_group_canvas::clear();
        DETACH_PREVIEW.with(|c| *c.borrow_mut() = None);
        return;
    }
    // Zoomed out far enough: fixed-size glyphs would dominate the sketch (#8980), unless the
    // sketch still spreads them across the view (#10518).
    let px_per_mm = sketch_px_per_mm(&ss.plane, proj);
    if let Some(scale) = px_per_mm
        && !constraint_glyphs_visible_at_scale(scale, app.preferences.hide_constraint_glyphs_zoomed_out, || sketch_span_px(ss, proj))
    {
        clear_glyphs(view);
        crate::sketch_group_canvas::clear();
        DETACH_PREVIEW.with(|c| *c.borrow_mut() = None);
        return;
    }
    let tk = solidcraft_theme::Tokens::get();
    let picked = PICKED.with(|p| p.borrow().clone());
    // Where each glyph goes: beside its entity (to its left, away from the line), every entity
    // of a two-entity constraint getting one; glyphs that would overlap step along. A glyph
    // that would sit on a dimension's value goes to the other side of its line.
    // The value being placed too: drawn this frame before the glyphs, where automatic placement
    // put it against last frame's glyphs, so no glyph steps onto it (#29994 review).
    let dim_texts: Vec<egui::Rect> =
        crate::dim_view::text_rects().into_iter().map(|(_, r)| r).chain(crate::dim_view::draft_obstacle()).map(|r| r.expand(2.0)).collect();
    let on_dim = |p: Pos2| {
        let r = egui::Rect::from_center_size(p, egui::vec2(glyph, glyph));
        dim_texts.iter().any(|d| d.intersects(r))
    };
    let hidden = crate::sketch_group_canvas::hidden_set(&ss.sketch);
    // A glyph a group hides; only a MidPoint glyph stands for a group of constraints.
    let hides = |c: &solidcraft_engine::sketch::Constraint| match c.kind {
        _ if hidden.is_empty() => false,
        solidcraft_engine::sketch::ConstraintKind::Midpoint { .. } => crate::sketch_group_canvas::held(&hidden, &glyph_group(&ss.sketch, &c.id)),
        _ => hidden.contains(c.id.as_str()),
    };
    let mut anchors: Vec<(String, Option<Fixed>, Vec3, Option<Vec3>)> = Vec::new();
    let round_starts = ss.sketch.lead_in_starts();
    for c in glyph_constraints(&ss.sketch).filter(|c| !hides(c)) {
        if app.ui.constraint_glyphs_selected_only
            && !glyph_group_visible_when_selected(&ss.sketch, &c.id, &app.session.selection, picked.as_deref(), |id| ss.report.failing.contains(id))
        {
            continue;
        }
        // What holds a curvature-continuous round on its lines shows where they run into it, not at
        // the hidden corner.
        if let solidcraft_engine::sketch::ConstraintKind::PointOnCurve { p, c: on } = c.kind
            && let Some(at) = round_starts.get(&(p, on))
        {
            anchors.push((c.id.clone(), None, ss.plane.to_world(*at), None));
            continue;
        }
        anchors.extend(
            glyph_anchors(&ss.sketch, &c.kind)
                .into_iter()
                .map(|(at, dir)| (c.id.clone(), None, ss.plane.to_world(at), dir.map(|d| ss.plane.dir_to_world(d)))),
        );
    }
    // Geometry fixed by its own flag rather than a Fix constraint shows the Fix glyph too.
    for (id, fixed, at, dir) in fixed_anchors(&ss.sketch) {
        if app.ui.constraint_glyphs_selected_only && !fixed_matches_selection(&ss.sketch, fixed, &app.session.selection) {
            continue;
        }
        anchors.push((id, Some(fixed), ss.plane.to_world(at), dir.map(|d| ss.plane.dir_to_world(d))));
    }
    for c in &ss.sketch.wire_constraints {
        if wire_glyph_kind(&c.kind).is_none() {
            continue;
        }
        if app.ui.constraint_glyphs_selected_only
            && !constraint_is_failing(&ss.report, &c.id)
            && picked.as_deref() != Some(c.id.as_str())
            && !app.session.selection.iter().any(|s| match s {
                solidcraft_engine::Sel::SketchConstraint { id } => id == &c.id,
                solidcraft_engine::Sel::SketchCurve { id, .. } => c.kind.wires().contains(&id.as_str()),
                solidcraft_engine::Sel::SketchPoint { id } => selected_wire_point(&ss.sketch, sid, id).is_some_and(|p| c.kind.points().contains(&p)),
                _ => false,
            })
        {
            continue;
        }
        anchors.extend(wire_glyph_anchors(&ss.sketch, &c.kind).into_iter().map(|at| (c.id.clone(), None, at, None)));
    }
    let mut placed: Vec<(String, Pos2, Pos2, Option<Fixed>)> = Vec::new();
    // As wide as the farthest any glyph is kept from another (the break-off glyph below).
    let mut taken_cells = GlyphCells::new(glyph + 2.0);
    for (id, fixed, at, dir) in anchors {
        let Some(base) = proj.to_screen(at) else { continue };
        // The entity's direction on screen, and its side.
        let side = match dir.and_then(|d| proj.to_screen(at + d)) {
            Some(q) => {
                let t = (q - base).normalized();
                if t.length() > 0.5 { egui::vec2(-t.y, t.x) } else { egui::vec2(0.7, -0.7) }
            }
            None => egui::vec2(0.7, -0.7),
        };
        let step = if dir.is_some() { egui::vec2(side.y, -side.x) } else { egui::vec2(1.0, 0.0) };
        let free = |sp: Pos2| !taken_cells.near(sp).any(|q| q.distance(sp) < glyph + 1.0);
        let start = |s: egui::Vec2| base + s * (glyph * 0.9);
        let side = if on_dim(start(side)) && !on_dim(start(-side)) { -side } else { side };
        // Step along until clear of other glyphs, preferring a spot clear of dimension
        // values too.
        let settle = |avoid_dims: bool| {
            let mut sp = start(side);
            for _ in 0..12 {
                if free(sp) && !(avoid_dims && on_dim(sp)) {
                    return Some(sp);
                }
                sp += step * (glyph + 2.0);
            }
            None
        };
        let sp = settle(true).or_else(|| settle(false)).unwrap_or_else(|| start(side) + step * (12.0 * (glyph + 2.0)));
        taken_cells.add(sp);
        placed.push((id, sp, base, fixed));
    }
    // The hovered glyph instance (a Parallel draws one per entity, all with the same id).
    let hovered_at = hover
        .and_then(|h| nearest_glyph(placed.iter().map(|(id, q, _, fixed)| ((id.as_str(), *fixed), *q)), h, glyph * 0.6))
        .map(|((id, fixed), q)| (id.to_owned(), fixed, q));
    let hovered = hovered_at.as_ref().filter(|(_, fixed, _)| fixed.is_none()).map(|(id, _, _)| id.clone());
    let hovered_fixed = hovered_at.as_ref().and_then(|(_, fixed, _)| *fixed);
    let mut display_budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
    let lit = Stroke::new(crate::prefs::sketch_highlight_width(&app.preferences, 3.0), tk.accent.gamma_multiply(0.7));
    // A hovered Fix glyph of fixed geometry lights that geometry up.
    match hovered_fixed {
        Some(Fixed::Curve(ci)) => {
            crate::tools::paint_curve(&ss.sketch, ci, &ss.plane, painter, proj, lit, &mut display_budget);
        }
        Some(Fixed::Point(pi)) => {
            if let Some(q) = ss.sketch.point(pi).and_then(|q| proj.to_screen(ss.plane.to_world(q))) {
                painter.circle_filled(q, 4.5, tk.accent);
            }
        }
        None => {}
    }
    // The hovered (or selected) constraint's entities lit up.
    if let Some(id) = hovered.as_ref().or(if hovered_fixed.is_some() { None } else { picked.as_ref() }) {
        if let Some(c) = ss.sketch.wire_constraints.iter().find(|c| &c.id == id) {
            for wire in c.kind.wires() {
                if let Some(w) = ss.sketch.wire_index(wire).and_then(|i| ss.sketch.wires.get(i)) {
                    crate::tools::paint_sketch_path(&w.pts, 0, 0.0, painter, proj, lit);
                }
            }
        }
        let group = glyph_group(&ss.sketch, id);
        let (cs, ps) = ss.sketch.constraints.iter().filter(|c| group.contains(&c.id)).map(|c| constraint_entities(&c.kind)).fold(
            (Vec::new(), Vec::new()),
            |(mut cs, mut ps), (c, p)| {
                cs.extend(c);
                ps.extend(p);
                (cs, ps)
            },
        );
        for ci in cs {
            crate::tools::paint_curve(&ss.sketch, ci, &ss.plane, painter, proj, lit, &mut display_budget);
        }
        for pi in ps {
            if let Some(q) = ss.sketch.point(pi).and_then(|q| proj.to_screen(ss.plane.to_world(q))) {
                painter.circle_filled(q, 4.5, tk.accent);
            }
        }
    }
    let held = crate::sketch_group_canvas::held_set(&ss.sketch);
    let mut drawn: Vec<(String, Pos2)> = Vec::new();
    let mut drawn_fixed: Vec<(String, Pos2)> = Vec::new();
    // Each constraint by its id, the first of one id as a search finds it: a search per glyph
    // grows with the square of the sketch's constraints.
    let by_id: std::collections::HashMap<&str, &solidcraft_engine::sketch::Constraint> =
        ss.sketch.constraints.iter().rev().map(|c| (c.id.as_str(), c)).collect();
    let redundant_ids: std::collections::HashSet<&str> = ss.report.redundant.iter().map(String::as_str).collect();
    for (id, sp, base, fixed) in &placed {
        if let Some(fixed) = fixed {
            let lit = hovered_fixed == Some(*fixed);
            let col = if lit { tk.accent } else { tk.glyph_text };
            if sp.distance(*base) > glyph * 1.6 {
                painter.line_segment([*base, *sp], Stroke::new(0.8, tk.text_dim.gamma_multiply(0.6)));
            }
            let r = egui::Rect::from_center_size(*sp, egui::vec2(glyph, glyph));
            painter.rect_filled(r, tk.radius_sm.saturating_sub(1), if lit { tk.accent_soft } else { tk.glyph_bg });
            painter.rect_stroke(r, tk.radius_sm.saturating_sub(1), Stroke::new(1.0, if lit { col } else { tk.glyph_edge }), egui::StrokeKind::Inside);
            crate::icons::paint_icon(painter, r.shrink(2.0 * scale), "c_fix", f32::from(col.a()) / 255.0);
            drawn_fixed.push((id.clone(), *sp));
            continue;
        }
        let own = by_id.get(id.as_str());
        let kind =
            own.map(|c| c.kind.clone()).or_else(|| ss.sketch.wire_constraints.iter().find(|c| &c.id == id).and_then(|c| wire_glyph_kind(&c.kind)));
        let Some(kind) = kind else { continue };
        // Only a MidPoint glyph stands for more constraints than its own.
        let group = match own.map(|c| &c.kind) {
            Some(solidcraft_engine::sketch::ConstraintKind::Midpoint { .. }) => glyph_group(&ss.sketch, id),
            _ => vec![id.clone()],
        };
        let failing = group.iter().any(|g| constraint_is_failing(&ss.report, g));
        // Redundant (already implied by the others, but holding): dimmed, not an error.
        let redundant = !failing && group.iter().all(|g| redundant_ids.contains(g.as_str()));
        let selected = picked.as_deref() == Some(id.as_str())
            || app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::SketchConstraint { id: x } if group.contains(x)));
        let lit = selected || hovered.as_deref() == Some(id.as_str());
        let col = if failing {
            crate::viewport::Conflict::glyph_colour(app, &tk)
        } else if lit {
            tk.accent
        } else if redundant {
            tk.glyph_text.gamma_multiply(0.45)
        } else if crate::sketch_group_canvas::held(&held, &group) {
            tk.glyph_text.gamma_multiply(crate::sketch_group_canvas::HELD_FADE)
        } else {
            tk.glyph_text
        };
        // A faint leader back to the entity when the glyph was pushed away from it.
        if sp.distance(*base) > glyph * 1.6 {
            painter.line_segment([*base, *sp], Stroke::new(0.8, tk.text_dim.gamma_multiply(0.6)));
        }
        let r = egui::Rect::from_center_size(*sp, egui::vec2(glyph, glyph));
        painter.rect_filled(r, tk.radius_sm.saturating_sub(1), if lit { tk.accent_soft } else { tk.glyph_bg });
        painter.rect_stroke(
            r,
            tk.radius_sm.saturating_sub(1),
            Stroke::new(1.0, if failing || lit { col } else { tk.glyph_edge }),
            egui::StrokeKind::Inside,
        );
        let pattern_icon = ss.sketch.patterns.iter().find(|p| p.instances.first().and_then(|i| i.constraints.first()) == Some(id)).map(|p| {
            if matches!(p.kind, solidcraft_engine::sketch::SketchPatternKind::Circular { .. }) {
                "sketch_circ_pattern"
            } else {
                "sketch_rect_pattern"
            }
        });
        if let Some(icon) = pattern_icon.or_else(|| glyph_icon(kind.name())) {
            crate::icons::paint_icon(painter, r.shrink(2.0 * scale), icon, f32::from(col.a()) / 255.0);
        }
        drawn.push((id.clone(), *sp));
    }
    let taken: Vec<Pos2> = drawn.iter().chain(&drawn_fixed).map(|(_, p)| *p).collect();
    let group_label = crate::sketch_group_canvas::paint(app, ss, painter, proj, glyph, hover, &taken);
    // Simulated coincident break-off glyph (selected curve + hovered shared endpoint).
    let mut detach_tooltip: Option<(egui::Rect, String)> = None;
    let next_detach = resolve_detach_target(app, sid, &ss.sketch, hover, scale).and_then(|(curve_id, pi, point_id)| {
        let base = proj.to_screen(ss.plane.to_world(ss.sketch.point(pi)?))?;
        let point_rect = egui::Rect::from_center_size(base, egui::vec2(6.0 * scale, 6.0 * scale));
        let reused = DETACH_PREVIEW.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|p| p.curve_id == curve_id && p.point_id == point_id && p.point_rect.center().distance(base) < 2.0)
                .map(|p| p.glyph_rect)
        });
        let glyph_rect = reused.unwrap_or_else(|| {
            let dirs = [
                egui::vec2(0.7, -0.7),
                egui::vec2(-0.7, -0.7),
                egui::vec2(0.7, 0.7),
                egui::vec2(-0.7, 0.7),
                egui::vec2(1.0, 0.0),
                egui::vec2(-1.0, 0.0),
                egui::vec2(0.0, -1.0),
                egui::vec2(0.0, 1.0),
            ];
            let free = |sp: Pos2| !taken_cells.near(sp).any(|q| q.distance(sp) < glyph + 2.0) && !on_dim(sp);
            let center = dirs.iter().map(|d| base + *d * (glyph * 1.15)).find(|&sp| free(sp)).unwrap_or(base + dirs[0] * (glyph * 1.15));
            egui::Rect::from_center_size(center, egui::vec2(glyph, glyph))
        });
        let lit = hover.is_some_and(|h| glyph_rect.expand(2.0).contains(h));
        painter.line_segment([base, glyph_rect.center()], Stroke::new(1.0, tk.accent.gamma_multiply(0.8)));
        let rounding = tk.radius_sm.saturating_sub(1);
        painter.rect_filled(glyph_rect, rounding, if lit { tk.accent_soft } else { tk.glyph_bg });
        painter.rect_stroke(glyph_rect, rounding, Stroke::new(1.2, tk.accent), egui::StrokeKind::Inside);
        crate::icons::paint_icon(painter, glyph_rect.shrink(2.0 * scale), "c_coincident", 1.0);
        if lit {
            detach_tooltip = Some((glyph_rect, tr!(app, "ui.sketch_detach_tooltip", curve_id = &curve_id)));
        }
        let distance_mm = 10.0 / px_per_mm.unwrap_or(1.0).max(1e-3) as f64;
        Some(DetachPreview { curve_id, point_id, point_rect, glyph_rect, distance_mm })
    });
    DETACH_PREVIEW.with(|c| *c.borrow_mut() = next_detach);

    let constraint_label = hovered_at.and_then(|(id, fixed, at_glyph)| {
        let label = match fixed {
            // Fixed by its own flag: the glyph names the geometry it holds.
            Some(_) => {
                let name = tr!(app, "ui.sketch_constraint_name.fix").to_string();
                tr!(app, "ui.sketch_constraint_label", name = &name, ids = &id)
            }
            None => {
                let kind = ss
                    .sketch
                    .constraints
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.kind.clone())
                    .or_else(|| ss.sketch.wire_constraints.iter().find(|c| c.id == id).and_then(|c| wire_glyph_kind(&c.kind)))?;
                let ids = glyph_group(&ss.sketch, &id).join(", ");
                let name = constraint_name(app, &kind);
                if ss.report.redundant.contains(&id) {
                    tr!(app, "ui.sketch_constraint_label_redundant", name = &name, ids = &ids)
                } else {
                    tr!(app, "ui.sketch_constraint_label", name = &name, ids = &ids)
                }
            }
        };
        Some((label, at_glyph))
    });
    let detach_label = detach_tooltip.map(|(rect, label)| (label, rect.center()));
    if let (Some((label, at_glyph)), Some(h)) = (detach_label.or(constraint_label).or(group_label), hover) {
        // Wrapped to the view's width so a narrow view never clips it (#10794).
        let g =
            painter.layout(label, egui::FontId::proportional(solidcraft_theme::Tokens::get().font_small), tk.text, glyph_label_wrap_width(proj.rect));
        // Clear of the cursor, which hangs below and right of the pointer, and next to the
        // glyph instance under it (#10794).
        let chip = glyph_label_rect(h, egui::Rect::from_center_size(at_glyph, egui::vec2(glyph, glyph)), g.size() + egui::vec2(6.0, 6.0), proj.rect);
        crate::scenario::publish_rect("sketch:glyph_label", chip);
        painter.rect_filled(chip, tk.radius_sm.saturating_sub(1), tk.panel);
        // A label cut to fit beside the cursor shows only what fits in its chip.
        painter.with_clip_rect(chip.intersect(painter.clip_rect())).galley(chip.min + egui::vec2(3.0, 3.0), g, tk.text);
    }
    keep_view_glyphs(view, drawn.iter().chain(drawn_fixed.iter()).map(|(_, c)| *c).collect());
    GLYPHS.with(|g| *g.borrow_mut() = drawn);
    FIXED_GLYPHS.with(|g| *g.borrow_mut() = drawn_fixed);
}

/// The curves and points a constraint ties together.
fn constraint_entities(k: &solidcraft_engine::sketch::ConstraintKind) -> (Vec<usize>, Vec<usize>) {
    use solidcraft_engine::sketch::ConstraintKind::*;
    match *k {
        Coincident { p, q } | HorizontalPoints { p, q } | VerticalPoints { p, q } => (vec![], vec![p, q]),
        PatternPoint { p, q, center, directions, .. } => {
            (directions.into_iter().flatten().map(|(l, _)| l).collect(), vec![p, q].into_iter().chain(center).collect())
        }
        PatternRadius { a, b } => (vec![a, b], vec![]),
        Fix { p } => (vec![], vec![p]),
        Midpoint { p, l } => (vec![l], vec![p]),
        PointOnCurve { p, c } | PointAlong { p, c, .. } => (vec![c], vec![p]),
        Symmetric { p, q, l } => (vec![l], vec![p, q]),
        SymmetricLines { a, b, l } => (vec![a, b, l], vec![]),
        Horizontal { l } | Vertical { l } => (vec![l], vec![]),
        Parallel { a, b }
        | Perpendicular { a, b }
        | Collinear { a, b }
        | Equal { a, b }
        | EqualLineArc { a, b }
        | Concentric { a, b }
        | Tangent { a, b }
        | Smooth { a, b } => (vec![a, b], vec![]),
        _ => (vec![], vec![]),
    }
}

/// Geometry fixed by its own flag rather than by a Fix constraint (a curve's index, or a
/// point's), whose Fix glyph stands for no constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fixed {
    Curve(usize),
    Point(usize),
}

/// Whether `rect` is clear of the constraint and Fix glyphs drawn this frame.
pub(crate) fn clear_of_glyphs(rect: egui::Rect) -> bool {
    let side = GLYPH_PX.with(Cell::get);
    let covers = |(_, c): &(String, Pos2)| egui::Rect::from_center_size(*c, egui::vec2(side, side)).intersects(rect);
    !GLYPHS.with(|g| g.borrow().iter().any(covers)) && !FIXED_GLYPHS.with(|f| f.borrow().iter().any(covers))
}

/// The middle of curve `ci`: where a one-curve constraint's glyph goes, and where a constraint
/// tool numbers the curve as a pick (#28169).
pub(crate) fn curve_middle(sk: &solidcraft_engine::sketch::Sketch, ci: usize) -> Option<Vec2> {
    glyph_anchors(sk, &solidcraft_engine::sketch::ConstraintKind::Horizontal { l: ci }).first().map(|&(at, _)| at)
}

/// Where the Fix glyphs of geometry fixed by its own flag go: every fixed curve (a line, arc,
/// circle, spline…) at its middle, and every fixed point (one placed by parameters, say) that no
/// locked curve already shows as fixed. The origin and projected geometry are always fixed
/// and draw none; neither do an equation curve's fit points or an offset's points, which their
/// formulas or source curves place.
fn fixed_anchors(sk: &solidcraft_engine::sketch::Sketch) -> Vec<(String, Fixed, Vec2, Option<Vec2>)> {
    let mut out = Vec::new();
    for (ci, cu) in sk.curves.iter().enumerate() {
        if cu.fixed
            && cu.link.is_none()
            // At the middle of the curve, where a one-curve constraint's glyph goes.
            && let Some(&(at, dir)) = glyph_anchors(sk, &solidcraft_engine::sketch::ConstraintKind::Horizontal { l: ci }).first()
        {
            out.push((cu.id.clone(), Fixed::Curve(ci), at, dir));
        }
    }
    // The points of locked and equation curves, found in one pass over the curves.
    let mut shown_by_curve = vec![false; sk.points.len()];
    for (ci, cu) in sk.curves.iter().enumerate() {
        if sk.curve_locked(ci) || sk.equations.iter().any(|e| e.curve == cu.id) {
            for pi in cu.kind.point_ids() {
                if let Some(shown) = shown_by_curve.get_mut(pi) {
                    *shown = true;
                }
            }
        }
    }
    let mut offset_pinned = vec![false; sk.points.len()];
    sk.mark_offset_pinned_points(&mut offset_pinned);
    for (pi, pt) in sk.points.iter().enumerate() {
        if pi != 0
            && pt.fixed
            && pt.link.is_none()
            && !shown_by_curve.get(pi).copied().unwrap_or(false)
            && (pt.exprs.is_some() || !offset_pinned.get(pi).copied().unwrap_or(false))
        {
            out.push((pt.id.clone(), Fixed::Point(pi), pt.pos, None));
        }
    }
    out
}

/// Whether fixed geometry is selected (a fixed curve, or one of its points), so its Fix glyph
/// shows with "selected constraints only".
fn fixed_matches_selection(sk: &solidcraft_engine::sketch::Sketch, fixed: Fixed, selected: &[solidcraft_engine::Sel]) -> bool {
    let point_id = |pi: usize| sk.points.get(pi).map(|p| p.id.as_str());
    selected.iter().any(|item| match (item, fixed) {
        (solidcraft_engine::Sel::SketchCurve { id, .. }, Fixed::Curve(ci)) => sk.curves.get(ci).is_some_and(|c| &c.id == id),
        (solidcraft_engine::Sel::SketchPoint { id }, Fixed::Curve(ci)) => {
            sk.curves.get(ci).is_some_and(|c| c.kind.point_ids().into_iter().any(|p| point_id(p) == Some(id.as_str())))
        }
        (solidcraft_engine::Sel::SketchPoint { id }, Fixed::Point(pi)) => point_id(pi) == Some(id.as_str()),
        _ => false,
    })
}

/// Forget the glyphs drawn, when none draw this frame: `view` then shows none, and Automatic
/// placement no longer keeps clear of the ones it drew before (#29997 review). Other views keep
/// theirs.
fn clear_glyphs(view: GlyphView) {
    keep_view_glyphs(view, Vec::new());
    GLYPHS.with(|g| g.borrow_mut().clear());
    FIXED_GLYPHS.with(|g| g.borrow_mut().clear());
}

/// Fix glyphs of geometry fixed by its own flag drawn last frame: (curve or point id, screen
/// centre).
pub fn fixed_glyph_positions() -> Vec<(String, Pos2)> {
    FIXED_GLYPHS.with(|g| g.borrow().clone())
}

/// The planar constraint whose marker icon and name a 3D constraint shares, if it has a marker.
/// The indices in it are placeholders.
fn wire_glyph_kind(k: &solidcraft_engine::sketch::WireConstraintKind) -> Option<solidcraft_engine::sketch::ConstraintKind> {
    use solidcraft_engine::sketch::{ConstraintKind as C, WireConstraintKind as W};
    Some(match k {
        W::Coincident { .. } => C::Coincident { p: 0, q: 0 },
        W::Fix { .. } => C::Fix { p: 0 },
        W::Parallel { .. } | W::ParallelToPlane { .. } => C::Parallel { a: 0, b: 0 },
        W::Perpendicular { .. } | W::PerpendicularToPlane { .. } => C::Perpendicular { a: 0, b: 0 },
        W::Collinear { .. } => C::Collinear { a: 0, b: 0 },
        W::Equal { .. } => C::Equal { a: 0, b: 0 },
        W::Tangent { .. } => C::Tangent { a: 0, b: 0 },
        W::PointOnLine { .. } | W::PointOnCurve { .. } | W::OnPlane { .. } => C::Coincident { p: 0, q: 0 },
        W::AlongAxis { .. } => C::Parallel { a: 0, b: 0 },
        W::Symmetric { .. } => C::Symmetric { p: 0, q: 0, l: 0 },
        _ => return None,
    })
}

/// Both solvers retain failing constraints in their own reports.
fn constraint_is_failing(report: &solidcraft_engine::sketch::SolveReport, id: &str) -> bool {
    report.failing.iter().any(|g| g == id) || report.wires.as_ref().is_some_and(|r| r.failing.iter().any(|g| g == id))
}

/// Resolve a wire endpoint selection, checking the owner of a scoped viewport pick.
pub(crate) fn selected_wire_point(sk: &solidcraft_engine::sketch::Sketch, sid: u64, id: &str) -> Option<solidcraft_engine::sketch::WirePoint> {
    if let Some((owner, point)) = id.split_once(':') {
        if owner.parse::<u64>().ok()? != sid {
            return None;
        }
        let (wire, index) = point.rsplit_once(':')?;
        return sk.wire_point(&format!("{wire}@{index}"));
    }
    sk.wire_point(id)
}

/// Where a 3D constraint's markers go, in the world: its point, or the middle of each line.
fn wire_glyph_anchors(sk: &solidcraft_engine::sketch::Sketch, k: &solidcraft_engine::sketch::WireConstraintKind) -> Vec<Vec3> {
    use solidcraft_engine::sketch::WireConstraintKind as W;
    match k {
        W::Coincident { a, .. } => sk.wire_point_at(a).into_iter().collect(),
        W::Symmetric { a, b, .. } => [a, b].into_iter().filter_map(|p| sk.point_operand_at(p)).collect(),
        W::Fix { p, .. } | W::PointOnLine { p, .. } | W::PointOnCurve { p, .. } | W::OnPlane { p, .. } => sk.wire_point_at(p).into_iter().collect(),
        _ => k
            .wires()
            .into_iter()
            .filter_map(|id| {
                let w = sk.wires.get(sk.wire_index(id)?)?;
                // Drawn line endpoints are exact world geometry, independent of its display mesh.
                Some(w.fit.first()?.lerp(*w.fit.last()?, 0.5))
            })
            .collect(),
    }
}

/// Where a constraint's glyphs go: one per entity (the middle of a curve, with its direction
/// there; a point, without).
fn glyph_anchors(sk: &solidcraft_engine::sketch::Sketch, k: &solidcraft_engine::sketch::ConstraintKind) -> Vec<(Vec2, Option<Vec2>)> {
    use solidcraft_engine::sketch::ConstraintKind::*;
    // Half way along the curve, and the direction there.
    let mid = |c: usize| -> Option<(Vec2, Option<Vec2>)> {
        let poly = sk.polyline(c);
        let total: f64 = poly.windows(2).map(|w| w[0].dist(w[1])).sum();
        let mut acc = 0.0;
        for w in poly.windows(2) {
            let l = w[0].dist(w[1]);
            if acc + l >= total * 0.5 && l > 0.0 {
                return Some((w[0].lerp(w[1], (total * 0.5 - acc) / l), (w[1] - w[0]).normalized()));
            }
            acc += l;
        }
        poly.first().map(|p| (*p, None))
    };
    let pt = |p: usize| sk.point(p).map(|q| (q, None));
    match *k {
        Coincident { p, .. } | Fix { p } | Midpoint { p, .. } | PointOnCurve { p, .. } | PointAlong { p, .. } => pt(p).into_iter().collect(),
        PatternPoint { p, center, .. } => pt(center.unwrap_or(p)).into_iter().collect(),
        PatternRadius { .. } => Vec::new(),
        HorizontalPoints { p, q } | VerticalPoints { p, q } | Symmetric { p, q, .. } => {
            sk.point(p).zip(sk.point(q)).map(|(a, b)| ((a + b) * 0.5, None)).into_iter().collect()
        }
        Horizontal { l } | Vertical { l } => mid(l).into_iter().collect(),
        SymmetricLines { a, b, .. } => [mid(a), mid(b)].into_iter().flatten().collect(),
        Parallel { a, b }
        | Perpendicular { a, b }
        | Collinear { a, b }
        | Equal { a, b }
        | EqualLineArc { a, b }
        | Concentric { a, b }
        | Tangent { a, b }
        | Smooth { a, b } => [mid(a), mid(b)].into_iter().flatten().collect(),
        _ => Vec::new(),
    }
}

/// Active snap/constraint labels at the cursor (in display order).
pub(crate) fn current_snap_labels() -> Vec<&'static str> {
    SNAP.with(|s| s.borrow().as_ref().map(|snap| snap.labels.clone()).unwrap_or_default())
}

/// Place a snap/constraint preview badge row near `sp` without overlapping placed constraint glyphs
/// or the tool-cursor badge.
fn clear_snap_badge_rect(app: &SolveApp, painter: &egui::Painter, view_rect: egui::Rect, sp: egui::Pos2, size: egui::Vec2, glyph: f32) -> egui::Rect {
    let default_rect = crate::tool_cursor::clear_of_badge(app, painter, view_rect, egui::Rect::from_min_size(sp + egui::vec2(12.0, -24.0), size));
    let glyph_rects = glyph_rects(glyph);
    let clear_of_glyphs = |cand: egui::Rect| !glyph_rects.iter().any(|g| g.intersects(cand));
    if clear_of_glyphs(default_rect) {
        return default_rect;
    }
    let step = glyph + 4.0;
    let mut mins = Vec::with_capacity(28);
    for k in 1..=4 {
        let d = step * k as f32;
        mins.push(default_rect.min + egui::vec2(0.0, -d));
        mins.push(default_rect.min + egui::vec2(d, 0.0));
    }
    mins.push(egui::pos2(sp.x - 12.0 - size.x, sp.y - 24.0));
    mins.push(egui::pos2(sp.x - 12.0 - size.x, sp.y + 10.0));
    mins.push(egui::pos2(sp.x + 12.0, sp.y + 32.0));
    for k in 1..=3 {
        let d = step * k as f32;
        mins.push(egui::pos2(sp.x - 12.0 - size.x, sp.y - 24.0 - d));
        mins.push(egui::pos2(sp.x - 12.0 - size.x - d, sp.y - 24.0));
        mins.push(egui::pos2(sp.x - 12.0 - size.x, sp.y + 10.0 + d));
        mins.push(egui::pos2(sp.x + 12.0, sp.y + 32.0 + d));
    }
    for require_in_view in [true, false] {
        for min in &mins {
            let cand = crate::tool_cursor::clear_of_badge(app, painter, view_rect, egui::Rect::from_min_size(*min, size));
            if clear_of_glyphs(cand) && (!require_in_view || view_rect.contains_rect(cand)) {
                return cand;
            }
        }
    }
    default_rect
}

/// Paint one or more snap/constraint preview badges next to `sp`, scaled with `constraint_glyph_scale`.
pub(crate) fn paint_snap_badges(
    app: &SolveApp,
    painter: &egui::Painter,
    view_rect: egui::Rect,
    sp: egui::Pos2,
    labels: &[&'static str],
    publish_hint: bool,
) {
    let items: Vec<(&'static str, Option<&'static str>)> = labels.iter().map(|&label| (label, snap_icon(label))).collect();
    paint_badge_row(app, painter, view_rect, sp, &items, if publish_hint { "viewport:snap_hint" } else { "viewport:drag_snap_badge" });
}

/// Paint the active constraint/dimension operator icon beside the cursor using the exact same
/// style and glyph-scale sizing as line placement's constraint previews.
pub(crate) fn paint_constraint_cursor(app: &SolveApp, painter: &egui::Painter, proj: &Proj, at: Option<egui::Pos2>, shift: bool) {
    let (Some(at), Some(tool)) = (at, app.tool.as_ref()) else { return };
    let Some(icon) = crate::tools::constraint_cursor_icon(app, tool, proj, at, shift) else { return };
    paint_badge_row(app, painter, proj.rect, at, &[("", Some(icon))], "viewport:constraint_cursor");
}

fn paint_badge_row(
    app: &SolveApp,
    painter: &egui::Painter,
    view_rect: egui::Rect,
    sp: egui::Pos2,
    items: &[(&'static str, Option<&'static str>)],
    target: &'static str,
) {
    if items.is_empty() {
        return;
    }
    let tk = solidcraft_theme::Tokens::get();
    let glyph = glyph_px(app.preferences.constraint_glyph_scale);
    let scale = glyph / GLYPH;
    let gap = (3.0 * scale).round();
    let font = egui::FontId::proportional(tk.font_micro * scale);
    let badges: Vec<(String, Option<&'static str>, f32)> = items
        .iter()
        .map(|&(label, icon)| {
            if icon.is_some() {
                return (String::new(), icon, glyph);
            }
            // A word on a badge is said in the app's language; a symbol ("+") is not a word.
            let text = if label == CLOUD_SNAP_BADGE { tr!(app, "sketch.cloud_snap_badge").to_string() } else { label.to_string() };
            let text_w = painter.layout_no_wrap(text.clone(), font.clone(), tk.accent).size().x + 6.0 * scale;
            let w = (24.0 * scale).max(glyph).max(text_w);
            (text, icon, w)
        })
        .collect();
    let total_w: f32 = badges.iter().map(|(_, _, w)| *w).sum::<f32>() + gap * badges.len().saturating_sub(1) as f32;
    let r = clear_snap_badge_rect(app, painter, view_rect, sp, egui::vec2(total_w, glyph), glyph);
    crate::scenario::publish_rect(target, r);
    let rounding = tk.radius_sm.saturating_sub(1);
    let mut x = r.left();
    for (label, icon, w) in badges {
        let badge = egui::Rect::from_min_size(egui::pos2(x, r.top()), egui::vec2(w, glyph));
        painter.rect_filled(badge, rounding, tk.glyph_bg);
        painter.rect_stroke(badge, rounding, Stroke::new(1.0, tk.accent), egui::StrokeKind::Inside);
        match icon {
            Some(icon) => crate::icons::paint_accented(painter, badge.shrink(2.0 * scale), icon, None, 1.0),
            None => {
                painter.text(badge.center(), egui::Align2::CENTER_CENTER, label, font.clone(), tk.accent);
            }
        }
        x += w + gap;
    }
}

/// The inference badge(s) next to the snapped cursor (while a drawing tool is active), plus
/// highlights on every affected curve or point.
fn snap_hint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if app.tool.as_ref().is_none_or(crate::tools::is_constraint_pick_tool) {
        return;
    }
    let Some(snap) = SNAP.with(|s| s.borrow().clone()) else { return };
    if snap.labels.is_empty() {
        return;
    }
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = active_sketch(app).and_then(|s| st.sketch(s)) else { return };
    let Some(sp) = proj.to_screen(ss.plane.to_world(snap.at)) else { return };
    // Avoid double-stroking curves already highlighted by `inference::show` (which runs on `sketch.line`).
    let inf_curves: Vec<String> = (app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line"))
        .then(crate::inference::all)
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.curve)
        .collect();
    let mut display_budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
    for target in &snap.targets {
        match target {
            SnapTarget::Curve(id) if !inf_curves.iter().any(|c| c == id) => {
                if let Some(ci) = ss.sketch.curve_index(id) {
                    crate::tools::highlight_curve(app, &ss.sketch, ci, &ss.plane, painter, proj, &mut display_budget);
                }
            }
            SnapTarget::Point(pt) => {
                if let Some(pt_sp) = proj.to_screen(ss.plane.to_world(*pt)) {
                    if snap.reference && *pt == snap.at {
                        let t = solidcraft_theme::Tokens::view();
                        painter.circle_filled(pt_sp, 4.0, t.sketch_projected);
                        painter.circle_stroke(pt_sp, 6.0, Stroke::new(2.0, t.sketch_projected));
                    } else {
                        crate::tools::highlight_point(painter, pt_sp);
                    }
                }
            }
            SnapTarget::Curve(_) => {}
        }
    }
    let tk = solidcraft_theme::Tokens::get();
    // A dotted guide from each point the snap lined the cursor up with (#7828).
    let guides = LINED.with(|l| l.borrow().as_ref().filter(|(at, _)| at.dist(snap.at) < 1e-9).map(|(_, lined)| lined.clone()).unwrap_or_default());
    for from in guides.iter().filter_map(|l| proj.to_screen(ss.plane.to_world(l.at))) {
        painter.add(egui::Shape::dashed_line(&[from, sp], Stroke::new(1.0, tk.rubber_band), 5.0, 4.0));
    }
    crate::scenario::publish_count("sketch_align_guides", guides.len() as f64);
    if let Some(cloud) = cloud_snap().filter(|c| snap.labels.contains(&CLOUD_SNAP_BADGE) && c.local.dist(snap.at) < 1e-9) {
        paint_cloud_snap(app, painter, proj, sp, &cloud);
    }
    paint_snap_badges(app, painter, proj.rect, sp, &snap.labels, true);
}

/// The point-cloud snap's feedback (#14352): the measured sample in 3D, a dashed line from it
/// straight down to where the sketch point goes (`at`, on screen), and how far off the plane the
/// sample lies, so the projection is never read as a measurement on the plane.
fn paint_cloud_snap(
    app: &SolveApp,
    painter: &egui::Painter,
    proj: &Proj,
    at: egui::Pos2,
    cloud: &solidcraft_engine::point_cloud_pick::SketchProjection,
) {
    let Some(sample) = proj.to_screen(cloud.sample) else { return };
    let view = solidcraft_theme::Tokens::view();
    let tk = solidcraft_theme::Tokens::get();
    // The sample: a ring, so it reads apart from the filled point the sketch will get.
    painter.circle_stroke(sample, 5.0, Stroke::new(2.0, view.sketch_projected));
    // Where the sample lies on the plane's normal through the point, the line has no length and
    // draws nothing. Only the part inside the view is dashed: in a grazing view the projection
    // can lie far off screen, and every dash is a shape.
    painter.extend(crate::ui_kit::dashed_line(&[sample, at], proj.rect, Stroke::new(1.0, view.sketch_projected), 4.0, 3.0));
    crate::tools::highlight_point(painter, at);
    let label = cloud_snap_label(app, cloud.off_plane);
    let font = egui::FontId::proportional(tk.font_micro);
    let anchor = sample + egui::vec2(9.0, -9.0);
    let galley = painter.layout_no_wrap(label, font, tk.text);
    // Kept inside the view, so the offset still reads with the sample by an edge or corner.
    let rect = keep_inside(egui::Align2::LEFT_BOTTOM.anchor_size(anchor, galley.size()), proj.rect.shrink(3.0));
    // In a view from straight above the sample is at the pointer, where the tool's badge is.
    let rect = crate::tool_cursor::clear_of_badge(app, painter, proj.rect, rect);
    painter.rect_filled(rect.expand(3.0), tk.radius_sm.saturating_sub(1), tk.panel.gamma_multiply(0.85));
    painter.galley(rect.min, galley, tk.text);
    crate::scenario::publish_rect("viewport:cloud_snap_offset", rect);
    crate::scenario::publish_count("sketch_cloud_snap_off_plane_mm", cloud.off_plane);
}

/// How far the snapped sample lies off the sketch plane, as the view says it. It is a reading, so
/// it is rounded to the Length decimals preference as other lengths in the view are.
pub(crate) fn cloud_snap_label(app: &SolveApp, off_plane_mm: f64) -> String {
    let distance = crate::prefs::format_length(off_plane_mm.abs(), &app.session.doc.units, app.preferences.length_decimals);
    tr!(app, "sketch.cloud_snap_off_plane", distance = &distance).to_string()
}

/// `rect` moved the least that puts it inside `within` (its top left corner when it is larger).
fn keep_inside(rect: egui::Rect, within: egui::Rect) -> egui::Rect {
    let dx = (within.right() - rect.right()).min(0.0) + (within.left() - rect.left()).max(0.0);
    let dy = (within.bottom() - rect.bottom()).min(0.0) + (within.top() - rect.top()).max(0.0);
    let moved = rect.translate(egui::vec2(dx, dy));
    moved.translate(egui::vec2((within.left() - moved.left()).max(0.0), (within.top() - moved.top()).max(0.0)))
}

/// Per frame, after the viewport is drawn: constraint glyphs, snap hints and analysis marks.
pub fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    // IsoCurveAlternate (Shift default) for sketch.isoparametric_curve - via resolve, not raw shift.
    let held = crate::tool_modifiers::Held::from_modifiers(ui.input(|i| i.modifiers));
    let iso = crate::tool_modifiers::resolve(&[], crate::tool_modifiers::descriptor("sketch.isoparametric_curve"), held, Trigger::Press);
    SHIFT.with(|c| c.set(iso.contains(ModAction::IsoCurveAlternate)));
    let pair = crate::tool_modifiers::resolve(&[], crate::tool_modifiers::descriptor("sketch.extend"), held, Trigger::Press);
    EXTEND_PAIR.with(|c| c.set(pair.contains(ModAction::ExtendPair)));
    let faces = crate::tool_modifiers::resolve(&[], crate::tool_modifiers::descriptor("sketch.project_to_surface"), held, Trigger::Press);
    ADD_FACE.with(|c| c.set(faces.contains(ModAction::SelectAdd) || faces.contains(ModAction::SelectToggle)));
    glyphs(
        app,
        painter,
        proj,
        ui.input(|i| i.pointer.hover_pos()).filter(|_| !crate::viewport::sketch_dragging(app) && ui.rect_contains_pointer(proj.rect)),
    );
    snap_hint(app, painter, proj);
    combs(app, painter, proj);
    comb_options_card(app, ui.ctx(), proj);
    if DEFERRED.with(|d| d.replace(false)) {
        analysis(app, "inspect.center_of_mass", json!({}));
    }
    marks(app, painter, proj);
}

#[cfg(test)]
mod glyph_view_tests {
    /// #29997 review: the glyphs each view drew are kept for that view only. With two Model
    /// windows, Automatic placement in one avoided the glyphs the other drew last, at that
    /// window's camera, so a free spot could be refused for a glyph not shown there.
    #[test]
    fn glyph_rects_are_kept_per_view() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let (a, b) = ((egui::ViewportId::ROOT, rect), (egui::ViewportId::from_hash_of("second window"), rect));
        super::keep_view_glyphs(a, vec![egui::pos2(50.0, 50.0)]);
        super::keep_view_glyphs(b, vec![egui::pos2(200.0, 100.0), egui::pos2(220.0, 100.0)]);
        let in_a = super::glyph_rects_in(a, 15.0);
        assert_eq!(in_a.len(), 1);
        assert!(in_a[0].contains(egui::pos2(50.0, 50.0)) && !in_a[0].contains(egui::pos2(200.0, 100.0)));
        assert_eq!(super::glyph_rects_in(b, 15.0).len(), 2);
        let other = (egui::ViewportId::ROOT, egui::Rect::from_min_size(egui::pos2(400.0, 0.0), egui::vec2(400.0, 300.0)));
        assert!(super::glyph_rects_in(other, 15.0).is_empty(), "a view that drew none has none");
    }
}

#[cfg(test)]
mod glyph_cell_tests {
    use super::GlyphCells;
    use egui::{Pos2, pos2};

    #[test]
    fn glyphs_are_as_clear_by_cell_as_against_every_glyph() {
        let side = 17.0;
        let mut cells = GlyphCells::new(side);
        let mut all: Vec<Pos2> = Vec::new();
        // Glyphs crowded, negative, on cell borders, far off and unusable.
        let odd = [pos2(0.0, 0.0), pos2(side, -side), pos2(f32::NAN, 3.0), pos2(f32::INFINITY, 0.0), pos2(1e30, -1e30)];
        let spread = (0..600).map(|i| pos2((i * 37 % 211) as f32 - 100.0, (i * 53 % 197) as f32 * 0.9 - 80.0));
        for p in odd.into_iter().chain(spread) {
            for reach in [side - 1.0, side] {
                for at in [p, p + egui::vec2(reach, 0.0), p + egui::vec2(-9.0, 11.0)] {
                    let close = |q: &Pos2| q.distance(at) < reach;
                    assert_eq!(cells.near(at).any(|q| close(&q)), all.iter().any(close), "{at:?} within {reach}");
                }
            }
            cells.add(p);
            all.push(p);
        }
    }
}

#[cfg(test)]
mod glyph_zoom_tests {
    use super::{
        CURSOR_REACH, GLYPH, MIN_GLYPH_PX_PER_MM, MIN_GLYPH_SPAN_PX, constraint_glyphs_visible_at_scale, glyph_label_rect, glyph_label_wrap_width,
        glyph_px, nearest_glyph,
    };

    #[test]
    fn wire_glyph_span_and_scoped_endpoint_selection() {
        let mut h = crate::scenario::Harness::new();
        let sid = h.app.run("sketch.create", serde_json::json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.options", serde_json::json!({"sketch_3d":true})).unwrap();
        let id = h.app.run("sketch.line3d", serde_json::json!({"points":[[0,0,0],[400,0,0]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
        let state = crate::open_meshing::session_world(&h.app.session);
        let ss = state.sketch(sid).unwrap();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let proj = crate::viewport::projection(&h.app, rect);
        let a = proj.to_screen(cad_values::Vec3::ZERO).unwrap();
        let b = proj.to_screen(cad_values::Vec3::new(400.0, 0.0, 0.0)).unwrap();
        // A single straight wire's projected bounds are exactly its two endpoints' bounds.
        let expected = (a.x - b.x).abs().max((a.y - b.y).abs());
        assert!(expected > 0.0);
        assert_eq!(super::sketch_span_px(ss, &proj), expected);
        let endpoint = super::selected_wire_point(&ss.sketch, sid, &format!("{sid}:{id}:0")).unwrap();
        assert_eq!(endpoint, ss.sketch.wire_point(&format!("{id}@0")).unwrap());
        assert!(super::selected_wire_point(&ss.sketch, sid + 1, &format!("{sid}:{id}:0")).is_none());
        assert!(super::selected_wire_point(&ss.sketch, sid, &format!("{sid}:{id}:99")).is_none());
        let mut report = ss.report.clone();
        report.failing.clear();
        report.wires.get_or_insert_with(Default::default).failing = vec!["wire-failure".into()];
        assert!(super::constraint_is_failing(&report, "wire-failure"));
        assert!(!super::constraint_is_failing(&report, "other"));
        report.wires = None;
        report.failing.push("planar-failure".into());
        assert!(super::constraint_is_failing(&report, "planar-failure"));
    }

    /// A sketch that is small on screen.
    fn small() -> f32 {
        40.0
    }

    #[test]
    fn constraint_glyph_names_read_in_the_interface_language() {
        use solidcraft_engine::sketch::ConstraintKind;

        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        app.preferences.language = "zh".into();
        let _scope = solidcraft_ui_text::scope("zh");
        assert_eq!(super::constraint_name(&app, &ConstraintKind::Collinear { a: 0, b: 1 }), "共线");
        assert_eq!(super::constraint_name(&app, &ConstraintKind::Midpoint { p: 0, l: 1 }), "中点");
        assert_eq!(super::constraint_name(&app, &ConstraintKind::Fix { p: 0 }), "固定");
        assert_eq!(tr!(app, "ui.sketch_constraint_label", name = "共线", ids = "k22"), "共线（k22）");
        assert_eq!(tr!(app, "ui.sketch_constraint_label_redundant", name = "共线", ids = "k22"), "共线（k22），冗余：已由其它约束隐含");
        assert_eq!(tr!(app, "ui.sketch_detach_tooltip", curve_id = "l3"), "与 l3 重合（右键可解除）");

        // The same labels use plain parentheses when the interface is English.
        app.preferences.language = "en".into();
        let _en_scope = solidcraft_ui_text::scope("en");
        assert_eq!(tr!(app, "ui.sketch_constraint_label", name = "Fix", ids = "k7"), "Fix (k7)");
        assert_eq!(super::constraint_name(&app, &ConstraintKind::Collinear { a: 0, b: 1 }), "Collinear");
    }

    #[test]
    fn glyphs_stay_visible_when_zoomed_in() {
        assert!(constraint_glyphs_visible_at_scale(MIN_GLYPH_PX_PER_MM, true, small));
        assert!(constraint_glyphs_visible_at_scale(10.0, true, small));
    }

    #[test]
    fn glyphs_hide_below_the_zoom_threshold() {
        assert!(!constraint_glyphs_visible_at_scale(MIN_GLYPH_PX_PER_MM - f32::EPSILON, true, small));
        assert!(!constraint_glyphs_visible_at_scale(0.5, true, small));
        assert!(!constraint_glyphs_visible_at_scale(0.5, true, || MIN_GLYPH_SPAN_PX - 1.0));
    }

    #[test]
    fn preference_off_keeps_glyphs_at_every_zoom() {
        assert!(constraint_glyphs_visible_at_scale(0.1, false, small));
        assert!(constraint_glyphs_visible_at_scale(MIN_GLYPH_PX_PER_MM - 1.0, false, small));
    }

    /// A 500 mm sketch zoomed to fit is below two pixels a millimetre yet fills the view: its
    /// glyphs stay (#10518).
    #[test]
    fn glyphs_stay_while_a_large_sketch_fills_the_view() {
        assert!(constraint_glyphs_visible_at_scale(1.5, true, || 500.0 * 1.5));
        assert!(constraint_glyphs_visible_at_scale(0.05, true, || MIN_GLYPH_SPAN_PX));
    }

    #[test]
    fn equal_line_arc_marks_and_highlights_both_curves() {
        use super::Vec2;
        use solidcraft_engine::sketch::{ConstraintKind, Sketch};

        let mut sk = Sketch::new();
        let a = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, None).unwrap();
        let b = sk.add_arc(Vec2::new(25.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(20.0, 0.0), [None; 3], None).unwrap();
        let k = ConstraintKind::EqualLineArc { a, b };
        assert_eq!(super::constraint_entities(&k), (vec![a, b], vec![]));
        assert_eq!(super::glyph_anchors(&sk, &k).len(), 2);
        assert_eq!(crate::icons::markers::glyph_icon(k.name()), Some("c_equal"));
    }

    /// A Divide Curve point's constraint has a glyph on its point, an icon, and lights its point
    /// and curve, as a point-on-curve constraint does (#8969).
    #[test]
    fn a_point_along_constraint_has_a_glyph_on_its_point() {
        use solidcraft_engine::sketch::{ConstraintKind, CurveKind, Sketch};
        let mut sk = Sketch::new();
        let (Ok(a), Ok(b), Ok(q)) = (
            sk.add_point(super::Vec2::new(0.0, 0.0), None),
            sk.add_point(super::Vec2::new(10.0, 0.0), None),
            sk.add_point(super::Vec2::new(2.5, 0.0), None),
        ) else {
            panic!("points");
        };
        let Ok(l) = sk.add_curve(CurveKind::Line { a, b }, None) else { panic!("line") };
        let k = ConstraintKind::PointAlong { p: q, c: l, at: 0.25 };
        assert_eq!(super::constraint_entities(&k), (vec![l], vec![q]));
        let anchors = super::glyph_anchors(&sk, &k);
        assert_eq!(anchors.len(), 1);
        assert!(anchors.first().is_some_and(|(at, dir)| (at.x - 2.5).abs() < 1e-9 && at.y.abs() < 1e-9 && dir.is_none()));
        assert_eq!(crate::icons::markers::glyph_icon(k.name()), Some("c_midpoint"));
    }

    /// Opt-in filtering ties visible glyphs to selected curves and points, including a
    /// curve's endpoints. Without a selection the normal glyph list is untouched (#18817).
    #[test]
    fn selected_geometry_can_reveal_its_constraint_glyphs() {
        use solidcraft_engine::Sel;
        use solidcraft_engine::sketch::{ConstraintKind, CurveKind, Sketch};
        let mut sk = Sketch::new();
        let a = sk.add_point(super::Vec2::new(0.0, 0.0), None).unwrap();
        let b = sk.add_point(super::Vec2::new(20.0, 0.0), None).unwrap();
        let other = sk.add_point(super::Vec2::new(0.0, 20.0), None).unwrap();
        let line = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
        let horizontal = ConstraintKind::Horizontal { l: line };
        let curve = Sel::SketchCurve { id: sk.curves[line].id.clone(), sketch: None };
        assert!(super::constraint_matches_selection(&sk, &horizontal, &[curve]));
        assert!(super::constraint_matches_selection(&sk, &horizontal, &[Sel::SketchPoint { id: sk.points[a].id.clone() }]));
        assert!(super::constraint_matches_selection(&sk, &horizontal, &[Sel::SketchPoint { id: sk.points[b].id.clone() }]));
        assert!(!super::constraint_matches_selection(&sk, &horizontal, &[]), "unselected geometry has no filtered glyph");
        assert!(
            !super::constraint_matches_selection(&sk, &horizontal, &[Sel::SketchPoint { id: sk.points[other].id.clone() }]),
            "unrelated points do not reveal every constraint"
        );
        let point_constraint = ConstraintKind::Fix { p: other };
        assert!(super::constraint_matches_selection(&sk, &point_constraint, &[Sel::SketchPoint { id: sk.points[other].id.clone() }]));
        assert!(!super::constraint_matches_selection(&sk, &point_constraint, &[Sel::SketchPoint { id: sk.points[a].id.clone() }]));
        assert!(!crate::UiState::default().constraint_glyphs_selected_only, "the old display remains the default");
    }

    /// A shared midpoint badge must remain visible if any represented constraint fails or
    /// belongs to the selection, even when the first constraint is not the relevant one.
    #[test]
    fn grouped_midpoint_glyph_respects_all_members() {
        use solidcraft_engine::Sel;
        use solidcraft_engine::sketch::{Constraint, ConstraintKind, CurveKind, Sketch};
        let mut sk = Sketch::new();
        let a = sk.add_point(super::Vec2::new(0.0, 0.0), None).unwrap();
        let b = sk.add_point(super::Vec2::new(10.0, 0.0), None).unwrap();
        let c = sk.add_point(super::Vec2::new(5.0, -5.0), None).unwrap();
        let d = sk.add_point(super::Vec2::new(5.0, 5.0), None).unwrap();
        let mid = sk.add_point(super::Vec2::new(5.0, 0.0), None).unwrap();
        let other = sk.add_point(super::Vec2::new(20.0, 20.0), None).unwrap();
        let line1 = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
        let line2 = sk.add_curve(CurveKind::Line { a: c, b: d }, None).unwrap();
        for (id, line) in [("first", line1), ("second", line2)] {
            sk.constraints.push(Constraint {
                id: id.into(),
                kind: ConstraintKind::Midpoint { p: mid, l: line },
                param: None,
                driven: false,
                driven_param: None,
                text: None,
                tolerance: None,
                role: Default::default(),
                count: None,
            });
        }
        assert_eq!(super::glyph_constraints(&sk).count(), 1, "both constraints share a glyph");
        assert_eq!(super::glyph_group(&sk, "first").len(), 2);
        let show = |selected: &[Sel], picked: Option<&str>, failing: &str| {
            super::glyph_group_visible_when_selected(&sk, "first", selected, picked, |id| id.as_str() == failing)
        };
        assert!(!show(&[], None, ""), "no matching selection hides the grouped badge");
        assert!(show(&[], None, "second"), "a failure in the second constraint shows the shared error glyph");
        assert!(show(&[], Some("second"), ""), "picking the second constraint reveals the group");
        assert!(show(&[Sel::SketchConstraint { id: "second".into() }], None, ""), "explicitly selecting the second constraint reveals the group");
        assert!(show(&[Sel::SketchCurve { id: sk.curves[line2].id.clone(), sketch: None }], None, ""), "selecting the second line reveals the group");
        assert!(!show(&[Sel::SketchPoint { id: sk.points[other].id.clone() }], None, ""), "unrelated geometry does not reveal the group");
    }

    #[test]
    fn glyph_size_follows_the_preference_and_defaults_to_the_old_size() {
        assert_eq!(glyph_px(crate::prefs::Prefs::default().constraint_glyph_scale), GLYPH);
        assert_eq!(GLYPH, 15.0, "the default badge keeps its size (#10794)");
        assert_eq!(glyph_px(2.0), 30.0);
        // A hand-edited settings file can hold anything: it never gives a glyph out of range.
        for hostile in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -4.0, 0.0, 1e9] {
            let px = glyph_px(hostile);
            assert!((GLYPH..=GLYPH * 3.0).contains(&px), "{hostile} gives {px}");
        }
    }

    /// The hovered glyph's label never sits where the cursor hangs, below and right of the
    /// pointer, wherever in the view the glyph is (#10794).
    #[test]
    fn glyph_label_stays_clear_of_the_cursor() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let size = egui::vec2(140.0, 20.0);
        for glyph_px in [GLYPH, GLYPH * 3.0] {
            for x in [0.0, 5.0, 60.0, 400.0, 790.0, 800.0] {
                for y in [0.0, 5.0, 30.0, 300.0, 590.0, 600.0] {
                    let glyph = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(glyph_px, glyph_px));
                    for pointer in [glyph.center(), glyph.left_top(), glyph.right_bottom(), glyph.center_top()] {
                        let cursor = egui::Rect::from_min_size(pointer, egui::vec2(CURSOR_REACH, CURSOR_REACH));
                        let label = glyph_label_rect(pointer, glyph, size, view);
                        assert!(!label.intersects(cursor), "label {label:?} under the cursor at {pointer:?}");
                        assert!(!label.contains(pointer), "label {label:?} on the pointer {pointer:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn glyph_label_goes_above_and_stays_in_the_view() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let size = egui::vec2(140.0, 20.0);
        let glyph = egui::Rect::from_center_size(egui::pos2(400.0, 300.0), egui::vec2(GLYPH, GLYPH));
        let label = glyph_label_rect(glyph.center(), glyph, size, view);
        assert!(label.bottom() < glyph.top(), "above the glyph: {label:?}");
        // At the right edge it moves left to stay readable.
        let glyph = egui::Rect::from_center_size(egui::pos2(795.0, 300.0), egui::vec2(GLYPH, GLYPH));
        assert!(view.contains_rect(glyph_label_rect(glyph.center(), glyph, size, view)));
    }

    /// At 300% the hit regions of neighbouring glyphs overlap: the pointer picks the glyph it is
    /// nearest, not whichever was placed first (#10794).
    #[test]
    fn overlapping_glyphs_pick_the_nearest() {
        let reach = glyph_px(3.0) * 0.6;
        let glyphs = [("c1", egui::pos2(100.0, 100.0)), ("c2", egui::pos2(147.0, 100.0))];
        let pointer = egui::pos2(125.0, 100.0);
        assert!(glyphs.iter().all(|(_, c)| c.distance(pointer) <= reach), "the test needs overlapping reach");
        assert_eq!(nearest_glyph(glyphs, pointer, reach).map(|(id, _)| id), Some("c2"));
        assert_eq!(nearest_glyph(glyphs, egui::pos2(110.0, 100.0), reach).map(|(id, _)| id), Some("c1"));
        assert_eq!(nearest_glyph(glyphs, egui::pos2(400.0, 400.0), reach), None);
    }

    /// A Parallel draws a glyph per entity under one id: the hovered instance is the one the
    /// label goes next to, not the first one drawn (#10794).
    #[test]
    fn hovered_instance_of_a_shared_glyph_is_the_one_under_the_pointer() {
        let far = egui::pos2(500.0, 400.0);
        let glyphs = [("parallel", egui::pos2(100.0, 100.0)), ("parallel", far)];
        let (_, at) = nearest_glyph(glyphs, far + egui::vec2(3.0, 2.0), GLYPH * 0.6).unwrap_or(("", egui::Pos2::ZERO));
        assert_eq!(at, far);
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let glyph = egui::Rect::from_center_size(at, egui::vec2(GLYPH, GLYPH));
        let label = glyph_label_rect(far, glyph, egui::vec2(140.0, 20.0), view);
        assert!(label.center().distance(far) < 100.0, "label {label:?} beside the hovered glyph");
    }

    /// A label wrapped to the view's width fits a view narrower than its one-line text.
    #[test]
    fn glyph_label_fits_a_narrow_view() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(120.0, 600.0));
        let size = egui::vec2(glyph_label_wrap_width(view) + 6.0, 40.0);
        for x in [0.0, 60.0, 120.0] {
            let glyph = egui::Rect::from_center_size(egui::pos2(x, 300.0), egui::vec2(GLYPH, GLYPH));
            let label = glyph_label_rect(glyph.center(), glyph, size, view);
            assert!(label.left() >= view.left() && label.right() <= view.right(), "label {label:?} in {view:?}");
        }
    }

    /// A wrapped label in a short view stays inside it wherever the glyph is, and one taller than
    /// the view is cut to the view's height (#10794).
    #[test]
    fn glyph_label_stays_inside_a_short_view() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 120.0));
        for size in [egui::vec2(140.0, 80.0), egui::vec2(294.0, 80.0), egui::vec2(140.0, 200.0)] {
            for x in [0.0, 150.0, 300.0] {
                for y in [0.0, 10.0, 60.0, 110.0, 120.0] {
                    let glyph = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(GLYPH, GLYPH));
                    for pointer in [glyph.center(), glyph.left_top(), glyph.right_bottom()] {
                        let label = glyph_label_rect(pointer, glyph, size, view);
                        assert!(view.contains_rect(label), "label {label:?} of {size:?} outside {view:?}");
                        assert!(label.width() > 0.0 && label.height() > 0.0, "label {label:?} vanished");
                    }
                }
            }
        }
    }

    /// A label that fits on no side of a short view (above, left, below, right) is cut to a side
    /// with room rather than laid over the pointer and the cursor (#10794).
    #[test]
    fn glyph_label_too_big_for_a_short_view_stays_clear_of_the_cursor() {
        let view = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 120.0));
        for size in [egui::vec2(140.0, 80.0), egui::vec2(294.0, 80.0), egui::vec2(140.0, 200.0)] {
            for x in [0.0, 5.0, 150.0, 290.0, 300.0] {
                for y in [0.0, 5.0, 60.0, 110.0, 120.0] {
                    let glyph = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(GLYPH, GLYPH));
                    for pointer in [glyph.center(), glyph.left_top(), glyph.right_bottom()] {
                        let cursor = egui::Rect::from_min_size(pointer, egui::vec2(CURSOR_REACH, CURSOR_REACH));
                        let label = glyph_label_rect(pointer, glyph, size, view);
                        assert!(view.contains_rect(label), "label {label:?} of {size:?} outside {view:?}");
                        assert!(!label.intersects(cursor), "label {label:?} of {size:?} under the cursor at {pointer:?}");
                        assert!(label.width() > 0.0 && label.height() > 0.0, "label {label:?} vanished");
                    }
                }
            }
        }
    }

    #[test]
    fn constraint_glyph_and_snap_icons_cover_every_kind_without_placeholders() {
        for name in [
            "Coincident",
            "Collinear",
            "Concentric",
            "Equal",
            "Fix",
            "Horizontal",
            "MidPoint",
            "Parallel",
            "Perpendicular",
            "Pierce",
            "PointAlong",
            "Smooth",
            "Symmetry",
            "Tangent",
            "Vertical",
        ] {
            let icon = crate::icons::markers::glyph_icon(name).unwrap_or_else(|| panic!("missing icon for {name}"));
            assert!(!crate::icon_svg::resolve(icon).placeholder, "{name} -> {icon} fell back to placeholder");
        }
        for (snap, expected) in [
            ("//", Some("c_parallel")),
            ("\u{22a5}", Some("c_perpendicular")),
            ("T", Some("c_tangent")),
            ("Col", Some("c_collinear")),
            ("Mid", Some("c_midpoint")),
            ("H", Some("c_horizontal")),
            ("V", Some("c_vertical")),
            ("H+V", Some("c_hv")),
            ("On", Some("c_coincident")),
            ("End", Some("c_coincident")),
            ("Pt", Some("c_coincident")),
            ("X", None),
            ("+", None),
            ("Ext", None),
            ("Ctr", None),
            ("Scan", None),
        ] {
            assert_eq!(crate::icons::markers::snap_icon(snap), expected, "snap label {snap}");
            if let Some(icon) = expected {
                assert!(!crate::icon_svg::resolve(icon).placeholder, "{snap} -> {icon} fell back to placeholder");
            }
        }
    }

    #[test]
    fn is_constraint_pick_tool_matches_pick_hv_and_entity_constraint_tools() {
        solidcraft_engine_app::install();
        for cmd in [
            "sketch.constraint.parallel",
            "sketch.constraint.coincident",
            "sketch.constraint.horizontal",
            "sketch.constraint.vertical",
            "sketch.constraint.horizontal_vertical",
            "sketch.constraint.curvature",
            "sketch.constrainer",
            "sketch.constraint.polygon",
            "sketch.dimension",
        ] {
            let t = crate::tools::Tool::for_command(cmd).unwrap_or_else(|| panic!("tool for {cmd}"));
            assert!(crate::tools::is_constraint_pick_tool(&t), "{cmd} should be classified as a constraint pick tool");
        }
        for cmd in ["sketch.line", "sketch.circle.center", "sketch.trim"] {
            let t = crate::tools::Tool::for_command(cmd).unwrap_or_else(|| panic!("tool for {cmd}"));
            assert!(!crate::tools::is_constraint_pick_tool(&t), "{cmd} should not be classified as a constraint pick tool");
        }
    }

    #[test]
    fn snap_hint_scales_with_constraint_glyph_scale_preference() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"click": {"sketch": [0.0, 0.0]}})).unwrap();
        h.app.preferences.constraint_glyph_scale = 1.0;
        h.step(&json!({"move": {"sketch": [20.0, 0.2]}})).unwrap();
        h.frames(2);
        let small = crate::scenario::rect_of("viewport:snap_hint").expect("snap_hint at 1x");
        assert!((small.height() - glyph_px(1.0)).abs() < 0.01, "expected {}, got {}", glyph_px(1.0), small.height());
        h.app.preferences.constraint_glyph_scale = 2.0;
        h.frames(2);
        let large = crate::scenario::rect_of("viewport:snap_hint").expect("snap_hint at 2x");
        assert!((large.height() - glyph_px(2.0)).abs() < 0.01, "expected {}, got {}", glyph_px(2.0), large.height());
        h.step(&json!({"key": "Escape"})).unwrap();
    }

    #[test]
    fn multi_constraint_snap_shows_both_badges_and_applies_both_constraints() {
        use serde_json::json;
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 10], [20, 20]], "infer": false})).unwrap();
        h.app.run("sketch.line", json!({"points": [[30, -10], [30, 30]], "infer": false})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();

        // Start a line at origin and move near [30, 15]: simultaneously Parallel to l1 and On l2.
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"click": {"sketch": [0.0, 0.0]}})).unwrap();
        h.step(&json!({"move": {"sketch": [30.1, 15.1]}})).unwrap();
        h.frames(2);
        assert_eq!(super::current_snap_labels(), vec!["//", "On"]);
        let hint = crate::scenario::rect_of("viewport:snap_hint").expect("multi snap_hint");
        assert!(hint.width() > 2.0 * glyph_px(1.0), "expected two side-by-side badges, got {hint:?}");
        h.step(&json!({"click": {"sketch": [30.1, 15.1]}})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();

        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { .. })), "Parallel missing");
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { .. })), "PointOnCurve missing");
    }

    /// #14368: a segment that ends on a slanted line at a right angle, or nearly so, lands on the foot
    /// and gets both constraints. Well away from the right angle it only ends on the line.
    #[test]
    fn a_line_that_ends_square_on_a_line_is_perpendicular_to_it() {
        use cad_values::Vec2;
        use serde_json::json;
        use solidcraft_engine::sketch::ConstraintKind;
        // The slanted line runs through (0, 0) and (40, 30); from (6, 42) the foot is (24, 18).
        for (to, labels, square) in [([24.2, 18.3], vec!["\u{22a5}", "On"], true), ([32.0, 24.1], vec!["On"], false)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            h.app.run("sketch.line", json!({"points": [[0, 0], [40, 30]], "infer": false})).unwrap();
            h.call("ui.view", json!({"view": "top"}));
            h.settle();
            h.step(&json!({"start": "sketch.line"})).unwrap();
            h.step(&json!({"click": {"sketch": [6.0, 42.0]}})).unwrap();
            h.step(&json!({"move": {"sketch": to}})).unwrap();
            h.frames(2);
            assert_eq!(super::current_snap_labels(), labels, "{to:?}");
            h.step(&json!({"click": {"sketch": to}})).unwrap();
            h.step(&json!({"key": "Escape"})).unwrap();

            let st = crate::open_meshing::session_world(&h.app.session);
            let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            let has = |f: fn(&ConstraintKind) -> bool| sk.constraints.iter().any(|c| f(&c.kind));
            assert!(has(|k| matches!(k, ConstraintKind::PointOnCurve { .. })), "{to:?}: the end is held on the line");
            assert_eq!(has(|k| matches!(k, ConstraintKind::Perpendicular { .. })), square, "{to:?}");
            if square {
                let off = |p: Vec2| (p.x - 24.0).abs().max((p.y - 18.0).abs());
                let nearest = (0..sk.points.len()).filter_map(|i| sk.point(i)).map(off).min_by(f64::total_cmp).unwrap();
                assert!(nearest < 1e-9, "the end is the foot, not {nearest} off it");
            }
        }
    }

    #[test]
    fn extension_coexists_with_horizontal_and_applies_both_constraints() {
        use serde_json::json;
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [10, 10]], "infer": false})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();

        // Start at [0, 20] and move near [20, 20]: Horizontal + Extension of [0,0]->[10,10].
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"click": {"sketch": [0.0, 20.0]}})).unwrap();
        h.step(&json!({"move": {"sketch": [20.1, 20.1]}})).unwrap();
        h.frames(2);
        assert_eq!(super::current_snap_labels(), vec!["H", "Ext"]);
        h.step(&json!({"click": {"sketch": [20.1, 20.1]}})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();

        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. })), "Horizontal missing");
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { .. })), "PointOnCurve missing");
    }

    #[test]
    fn extension_coexists_with_perpendicular_and_applies_both_constraints() {
        use serde_json::json;
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[20, 0], [30, 0]], "infer": false})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [10, 10]], "infer": false})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();

        // Start at [0, 10] and move near [10, 0]: Perpendicular to l2 + Extension of l1.
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"click": {"sketch": [0.0, 10.0]}})).unwrap();
        h.step(&json!({"move": {"sketch": [10.1, 0.1]}})).unwrap();
        h.frames(2);
        assert_eq!(super::current_snap_labels(), vec!["⊥", "Ext"]);
        h.step(&json!({"click": {"sketch": [10.1, 0.1]}})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();

        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Perpendicular { .. })), "Perpendicular missing");
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { .. })), "PointOnCurve missing");
    }

    /// #29997 review: a view that drew glyphs and then hides them records none, so Automatic
    /// placement no longer keeps clear of glyphs it does not show; another view keeps its own.
    /// On the old code the hidden view's last glyphs stayed in its entry.
    #[test]
    fn a_view_that_hides_its_glyphs_keeps_none_for_placement() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [30, 0]], "infer": true})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();
        h.frames(2);
        let drawn = super::GLYPHS_BY_VIEW.with(|v| v.borrow().iter().find(|(_, c)| !c.is_empty()).map(|(k, _)| *k));
        let view = drawn.expect("the view drew the Horizontal glyph");
        let other = (egui::ViewportId::from_hash_of("another window"), view.1);
        super::keep_view_glyphs(other, vec![egui::pos2(10.0, 10.0)]);
        h.app.run("sketch.options", json!({"show_constraints": false})).unwrap();
        h.settle();
        h.frames(2);
        assert!(super::glyph_rects_in(view, 15.0).is_empty(), "the hiding view keeps no glyphs");
        assert_eq!(super::glyph_rects_in(other, 15.0).len(), 1, "the other window keeps its own");
    }

    #[test]
    fn snap_badge_avoids_placed_constraint_glyphs() {
        use cad_values::Vec2;
        use serde_json::json;
        use solidcraft_engine::geom::prelude::*;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        // A horizontal line along y = 0 places its Horizontal glyph directly above the midpoint.
        h.app.run("sketch.line", json!({"points": [[0, 0], [30, 0]], "infer": true})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();
        h.frames(2);

        let glyph = glyph_px(h.app.preferences.constraint_glyph_scale);
        let placed = super::glyph_positions();
        assert!(!placed.is_empty(), "expected placed Horizontal glyph");
        let (_, glyph_center) = placed[0];

        // Start a vertical line ending on [15, 0] (the midpoint where the Horizontal glyph sits),
        // so its snap preview would naturally sit at sp + (12, -24) right over the placed glyph.
        let mut t = crate::tools::Tool::for_command("sketch.line").unwrap();
        t.pts.push((Vec2::new(15.0, -20.0), None));
        h.app.tool = Some(t);
        let view_rect = h.app.viewport.rect.unwrap();
        let proj = crate::viewport::projection(&h.app, view_rect);
        let target_world = {
            let st = crate::open_meshing::session_world(&h.app.session);
            let ss = st.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            ss.plane.to_world(Vec2::new(15.0, 0.0))
        };
        let sp = proj.to_screen(target_world).unwrap();
        // Put the obstacle glyph right on top of the default badge position sp + (12, -24).
        let default_center = sp + egui::vec2(12.0, -24.0) + egui::vec2(glyph * 0.5, glyph * 0.5);
        super::GLYPHS.with(|g| g.borrow_mut().push((placed[0].0.clone(), default_center)));
        let ctx = crate::fonts::test_context();
        ctx.run_ui(egui::RawInput { screen_rect: Some(view_rect), ..Default::default() }, |ui| {
            let painter = ui.ctx().layer_painter(egui::LayerId::background());
            super::paint_snap_badges(&h.app, &painter, view_rect, sp, &["V", "Mid"], true);
        })
        .drop_without_applying_deltas();
        let preview_rect = crate::scenario::rect_of("viewport:snap_hint").expect("snap_hint rect");
        let obstacle = egui::Rect::from_center_size(default_center, egui::vec2(glyph, glyph));
        assert!(!preview_rect.intersects(obstacle), "preview {preview_rect:?} overlaps obstacle glyph {obstacle:?} (orig {glyph_center:?})");
        h.app.tool = None;
    }

    #[test]
    fn fixed_geometry_shows_a_fix_glyph_until_it_is_released() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "Y", "expression": "30 mm"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[20, 0], [40, 10]], "infer": false, "ids": ["l"]})).unwrap();
        h.app.run("sketch.point", json!({"point": [30, "Y"], "id": "p", "connect": false})).unwrap();
        // An equation curve's fit points are fixed, placed by its formula: they show no glyph.
        h.app.run("sketch.equation_curve", json!({"x": "t", "y": "t * t - 30", "start": -2, "end": 2})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();
        h.frames(2);
        let shown = || super::fixed_glyph_positions().into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        // Only the point placed by an expression is fixed so far.
        assert_eq!(shown(), vec!["p".to_string()]);

        // A fixed circle and a fixed line each show the Fix glyph, as their own geometry, not
        // as a constraint a click would pick.
        h.app.run("sketch.constraint.fix", json!({"entities": ["c", "l"], "fixed": true})).unwrap();
        h.settle();
        h.frames(2);
        let mut got = shown();
        got.sort();
        assert_eq!(got, vec!["c".to_string(), "l".to_string(), "p".to_string()]);
        assert!(super::glyph_positions().iter().all(|(id, _)| !["c", "l", "p"].contains(&id.as_str())));
        let glyphs = super::fixed_glyph_positions();
        for (i, (a, p)) in glyphs.iter().enumerate() {
            assert!(glyphs.iter().skip(i + 1).all(|(_, q)| q.distance(*p) >= 14.0), "{a}'s Fix glyph overlaps another");
        }

        h.app.run("sketch.constraint.fix", json!({"entities": ["c", "l", "p"], "fixed": false})).unwrap();
        h.settle();
        h.frames(2);
        assert!(shown().is_empty(), "released geometry keeps a Fix glyph: {:?}", shown());
    }

    #[test]
    fn offset_endpoints_do_not_show_undeletable_fix_glyphs() {
        use serde_json::json;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "Y", "expression": "30 mm"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        // Analytic offset of a rectangle and convex offset of a rounded rectangle.
        h.app.run("sketch.rectangle.two_point", json!({"p0": [-20, -12], "p1": [20, 12]})).unwrap();
        h.app.run("sketch.offset", json!({"curves": ["l1"], "distance": 5, "side": [0, 25]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [50, -12], "p1": [80, 12]})).unwrap();
        h.app.run("sketch.fillet", json!({"points": ["l9.start", "l9.end", "l10.end", "l11.end"], "radius": "2 mm"})).unwrap();
        h.app.run("sketch.offset", json!({"curves": ["l9"], "distance": 1, "side": [65, 0]})).unwrap();
        // A point placed by an expression still shows its own Fix glyph.
        h.app.run("sketch.point", json!({"point": [0, "Y"], "id": "p_expr", "connect": false})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();
        h.frames(2);
        let shown: Vec<String> = super::fixed_glyph_positions().into_iter().map(|(id, _)| id).collect();
        assert_eq!(shown, vec!["p_expr".to_string()], "offset endpoints must not draw Fix glyphs: {shown:?}");
    }

    #[test]
    fn line_tangent_to_circle_previews_and_commits_both_tangent_and_coincident() {
        use cad_values::Vec2;
        use serde_json::json;
        use solidcraft_engine::sketch::ConstraintKind;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [20, 0], "radius": 10})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.settle();

        // Start a line at (0, 0): the upper tangent point on circle(center=(20,0), r=10) is
        // at (15, 5*sqrt(3)) = (15, 8.660254...).
        h.step(&json!({"start": "sketch.line"})).unwrap();
        h.step(&json!({"click": {"sketch": [0.0, 0.0]}})).unwrap();
        let tan = Vec2::new(15.0, 5.0 * 3.0_f64.sqrt());
        h.step(&json!({"move": {"sketch": [tan.x, tan.y]}})).unwrap();
        h.frames(2);

        let snap = super::SNAP.with(|s| s.borrow().clone()).expect("tangent snap active");
        assert!(snap.labels.contains(&"T"), "expected Tangent badge, got {:?}", snap.labels);
        assert!(snap.labels.contains(&"On"), "expected Coincident/On badge alongside Tangent, got {:?}", snap.labels);

        h.step(&json!({"click": {"sketch": [tan.x, tan.y]}})).unwrap();
        h.frames(2);
        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Tangent { .. })), "Tangent constraint missing: {:?}", sk.constraints);
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { .. })),
            "PointOnCurve/Coincident constraint missing: {:?}",
            sk.constraints
        );
        h.step(&json!({"key": "Escape"})).unwrap();
    }
}

#[cfg(test)]
#[path = "sketch_corner_ui_tests.rs"]
mod corner_ui_tests;

#[cfg(test)]
#[path = "sketch_continuity_tests.rs"]
mod continuity_tests;

#[cfg(test)]
#[path = "sketch_hint_tests.rs"]
mod hint_tests;

#[cfg(test)]
#[path = "sketch_trim_drag_ui_tests.rs"]
mod trim_drag_ui_tests;

#[cfg(test)]
mod project_surface_tests {
    use cad_geom::det::DetMath;
    use serde_json::json;

    fn two_target_faces() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        for (x, body) in [(-36, "Left"), (4, "Right")] {
            h.app.run("solid.box", json!({"corner":[x,-18,0],"length":32,"width":36,"height":10,"operation":"new","body_name":body})).unwrap();
        }
        h.app.run("sketch.create", json!({"plane":"XY","offset":25})).unwrap();
        for x in [-20, 20] {
            h.app.run("sketch.circle.center", json!({"center":[x,0],"radius":8})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","offset":30})).unwrap();
        super::set_surface_along_curves(false);
        h.step(&json!({"start":"sketch.project_to_surface"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.settle();
        h
    }

    #[test]
    fn whole_sketch_on_two_picked_faces_applies_once() {
        let mut h = two_target_faces();
        let history = h.app.session.undo.len();
        h.run(&json!([
            {"click":{"handle":"sketch_palette:project_surface:source"}},
            {"click":{"handle":"dialog:Source:Whole sketch"}},
            {"click":{"world":[-20,8,25]}},
            {"click":{"handle":"sketch_palette:project_surface:targets"}},
            {"click":{"world":[-20,12,10]}},
            {"click":{"world":[20,12,10]}}
        ]))
        .unwrap();
        let tool = h.app.tool.as_ref().unwrap();
        assert!(matches!(tool.surface.sources.as_slice(), [super::Sel::Feature { .. }]));
        assert_eq!(tool.surface.targets.len(), 2);
        assert_eq!(h.app.session.undo.len(), history);
        // Toggle a face off from a different point on that face, then put it back.
        h.step(&json!({"click":{"world":[-20,-12,10]}})).unwrap();
        assert_eq!(h.app.tool.as_ref().unwrap().surface.targets.len(), 1);
        h.step(&json!({"click":{"world":[-20,12,10]}})).unwrap();
        h.step(&json!({"click":{"handle":"sketch_palette:project_surface:apply"}})).unwrap();
        h.settle();
        assert_eq!(h.app.session.undo.len(), history + 1, "{:?}", h.app.status);
        let id = h.app.session.active_sketch.unwrap();
        {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sk = &state.sketch(id).unwrap().sketch;
            assert_eq!(sk.links.len(), 2);
            for x in [-20.0, 20.0] {
                assert!(sk.wires.iter().any(
                    |w| !w.pts.is_empty() && w.pts.iter().all(|p| { (p.z - 10.0).abs() < 1e-6 && ((p.x - x).det_hypot(p.y) - 8.0).abs() < 1e-3 })
                ));
            }
        }
        let tool = h.app.tool.as_ref().unwrap();
        assert_eq!(super::surface_source_count(tool), 0);
        assert!(tool.surface.targets.is_empty());
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(crate::open_meshing::session_world(&h.app.session).sketch(id).unwrap().sketch.wires.is_empty());
    }

    /// Continue past the face's edge works with whole sketch curves, on several faces too. With a
    /// model edge picked it is shown off with the reason and a click does not turn it. The mode
    /// itself stays on for picks that take it.
    #[test]
    fn continue_past_the_edge_is_off_for_picks_it_does_not_work_with() {
        let toggle = "sketch_palette:toggle:project_surface_past_edge";
        let mut h = two_target_faces();
        super::set_surface_past_edge(true);
        let refusal = |h: &crate::scenario::Harness| super::surface_past_edge_refusal(&h.app, h.app.tool.as_ref().unwrap()).map(str::to_owned);
        h.run(&json!([
            {"click":{"handle":"sketch_palette:project_surface:source"}},
            {"click":{"handle":"dialog:Source:Whole sketch"}},
            {"click":{"world":[-20,8,25]}},
            {"click":{"handle":"sketch_palette:project_surface:targets"}},
            {"click":{"world":[-20,12,10]}},
            {"click":{"world":[20,12,10]}}
        ]))
        .unwrap();
        assert_eq!(refusal(&h), None, "several faces take it");
        h.step(&json!({"click":{"handle":"sketch_palette:project_surface:apply"}})).unwrap();
        h.settle();
        {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            assert_eq!(sk.links.len(), 2, "{:?}", h.app.status);
            for link in &sk.links {
                assert!(matches!(link.source, solidcraft_engine::sketch::LinkSource::OnSurface { past_edge: true, .. }), "{:?}", link.source);
            }
        }
        assert_eq!(refusal(&h), None);
        for step in [
            json!({"click":{"handle":"sketch_palette:project_surface:source"}}),
            json!({"click":{"handle":"dialog:Source:Edge"}}),
            json!({"click":{"world":[-20,18,10]}}),
        ] {
            h.step(&step).unwrap();
        }
        assert_eq!(refusal(&h).as_deref(), Some("Works with whole sketch curves only"));
        h.frames(2);
        h.step(&json!({"click":{"handle":toggle}})).unwrap();
        assert!(super::surface_past_edge(), "the click on the greyed option changes nothing");
        super::set_surface_past_edge(false);
        h.step(&json!({"key":"Escape"})).unwrap();
    }

    /// Shift+click fills the list Target faces shows, whatever the source is, and Apply takes it.
    #[test]
    fn shift_click_and_target_faces_fill_one_list() {
        let mut h = two_target_faces();
        h.run(&json!([
            {"click":{"handle":"sketch_palette:project_surface:source"}},
            {"click":{"handle":"dialog:Source:Whole sketch"}},
            {"click":{"world":[-20,8,25]}},
            {"click":{"world":[-20,12,10]},"shift":true},
            {"click":{"handle":"sketch_palette:project_surface:targets"}},
            {"click":{"world":[20,12,10]}}
        ]))
        .unwrap();
        let tool = h.app.tool.as_ref().unwrap();
        assert_eq!((super::surface_source_count(tool), tool.surface.targets.len()), (1, 2), "{:?}", tool.surface);
        h.step(&json!({"click":{"handle":"sketch_palette:project_surface:apply"}})).unwrap();
        h.settle();
        let state = crate::open_meshing::session_world(&h.app.session);
        assert_eq!(state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.links.len(), 2, "{:?}", h.app.status);
    }

    #[test]
    fn source_filter_distinguishes_profile_edge_and_face_from_the_target() {
        use solidcraft_engine::Sel;
        let mut h = two_target_faces();
        let history = h.app.session.undo.len();
        for (label, point) in [("Profile", [-20, 2, 25]), ("Edge", [-20, 18, 10]), ("Face boundary", [-20, 2, 10])] {
            h.step(&json!({"click":{"handle":"sketch_palette:project_surface:source"}})).unwrap();
            h.step(&json!({"click":{"handle":format!("dialog:Source:{label}")}})).unwrap();
            h.step(&json!({"click":{"world":point}})).unwrap();
        }
        let picks = &h.app.tool.as_ref().unwrap().surface;
        assert!(matches!(picks.sources.as_slice(), [Sel::Profile { .. }, Sel::Edge { .. }, Sel::Face { .. }]), "{:?}", picks.sources);
        assert!(picks.targets.is_empty());
        h.step(&json!({"click":{"handle":"sketch_palette:project_surface:targets"}})).unwrap();
        h.step(&json!({"click":{"world":[20,2,10]}})).unwrap();
        let picks = &h.app.tool.as_ref().unwrap().surface;
        assert!(matches!(picks.targets.as_slice(), [Sel::Face { body, .. }] if body == "Right"));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.tool.is_none());
        assert_eq!(h.app.session.undo.len(), history);
    }

    /// Project to Surface's Direction choice (#6994): with a top sketch open, a rectangle drawn on a
    /// front plane meets a vertical cylinder only along its own sketch's normal. Choosing Source
    /// sketch in the tool's options and picking as a user does puts its four sides on the
    /// cylinder; the choice stays for the next use and This sketch sets it back.
    #[test]
    fn the_direction_choice_projects_along_the_curves_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "diameter": 40})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 50})).unwrap();
        // On XZ the sketch's y runs along world -Z: the rectangle is x -8..8, z 10..30, at y = 40.
        let src = h.app.run("sketch.create", json!({"plane": "XZ", "offset": 40})).unwrap()["sketch"].as_u64().unwrap();
        h.app
            .run("sketch.line", json!({"points": [[-8, -10], [8, -10], [8, -30], [-8, -30]], "closed": true, "ids": ["l0", "l1", "l2", "l3"]}))
            .unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        super::set_surface_along_curves(false);
        h.step(&json!({"start": "sketch.project_to_surface"})).unwrap();
        h.settle();
        h.frames(2);
        let at = crate::scenario::handle_at("sketch_palette:project_surface:along_curves").expect("the tool's options offer Source sketch");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
        assert!(super::surface_along_curves());

        // The picks the tool takes: four curves of the other sketch, a right-click, the face.
        for curve in ["l0", "l1", "l2", "l3"] {
            let pick = json!({"sketch": src, "curve": curve}).to_string();
            h.app.tool.as_mut().unwrap().picks.push(pick);
        }
        h.app.tool.as_mut().unwrap().picks.push("|".into());
        h.step(&json!({"click": {"world": [0, -20, 20]}})).unwrap();
        h.settle();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sketch.wires.len(), 4, "the four sides on the cylinder");
        for w in &sketch.wires {
            assert!(w.pts.iter().all(|p| (p.x.det_hypot(p.y) - 20.0).abs() < 1e-3 && p.z > 10.0 - 1e-3 && p.z < 30.0 + 1e-3), "{}", w.id);
        }
        drop(state);

        let at = crate::scenario::handle_at("sketch_palette:project_surface:along_sketch").expect("the tool's options offer This sketch");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
        assert!(!super::surface_along_curves());
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("sketch_palette:project_surface:along_sketch").is_none(), "the choice goes with the tool");
    }

    /// In a 3D sketch nobody chose a plane for, the palette names no current plane, and Project to
    /// Surface follows the curves' own sketch while its direction is still set to This sketch:
    /// along the XY plane such a sketch rests on, the line (x -8..8, z = 20, 40 from the axis) would
    /// miss the wall. The line lands on the cylinder of radius 20 at z = 20, and the direction kept for other sketches stays. A 3D sketch on a chosen plane still names it.
    #[test]
    fn a_3d_sketch_without_a_chosen_plane_names_none_and_projects_along_the_curves_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"radius": 20, "height": 50})).unwrap();
        // On XZ the sketch's y runs along world -Z.
        let src = h.app.run("sketch.create", json!({"plane": "XZ", "offset": 40})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points": [[-8, -20], [8, -20]], "ids": ["l"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();

        h.app.run("sketch.create3d", json!({})).unwrap();
        super::set_surface_along_curves(false);
        h.step(&json!({"start": "sketch.project_to_surface"})).unwrap();
        h.settle();
        h.frames(2);
        assert!(crate::scenario::rect_of("sketch_palette:plane").is_none(), "no plane was chosen, so none is named");

        h.app.tool.as_mut().unwrap().picks.push(json!({"sketch": src, "curve": "l"}).to_string());
        h.app.tool.as_mut().unwrap().picks.push("|".into());
        h.step(&json!({"click": {"world": [0, -20, 20]}})).unwrap();
        h.settle();
        {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            assert_eq!(sketch.wires.len(), 1, "the line on the cylinder");
            for p in &sketch.wires[0].pts {
                assert!((p.x.det_hypot(p.y) - 20.0).abs() < 1e-3 && (p.z - 20.0).abs() < 1e-3, "{p:?}");
            }
        }
        assert!(!super::surface_along_curves(), "the choice for other sketches is kept");
        h.app.run("sketch.finish", json!({})).unwrap();

        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("sketch_palette:plane").is_some(), "a chosen plane is still named");
    }

    /// Project to Surface's Continue past the face's edge (#34823): a line at x = 0, y = 40 from
    /// z = 40 up to z = 60 over a cylinder of radius 20 up to z = 50. Ticked in the tool's options
    /// and picked as a user does, it lands on the wall at y = 20 and goes on past the top edge to
    /// z = 60; the tick stays for the next use, and a second click clears it.
    #[test]
    fn continue_past_the_edge_projects_beyond_the_face() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 20})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 50})).unwrap();
        // On XZ the sketch's y runs along world -Z: the line is x = 0, z 40..60, at y = 40.
        let src = h.app.run("sketch.create", json!({"plane": "XZ", "offset": 40})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points": [[0, -40], [0, -60]], "ids": ["l"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XZ", "offset": 60})).unwrap();
        super::set_surface_past_edge(false);
        h.step(&json!({"start": "sketch.project_to_surface"})).unwrap();
        h.settle();
        h.frames(2);
        let at = crate::scenario::handle_at("sketch_palette:toggle:project_surface_past_edge")
            .expect("the tool's options offer Continue past the face's edge");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
        assert!(super::surface_past_edge());

        let pick = json!({"sketch": src, "curve": "l"}).to_string();
        h.app.tool.as_mut().unwrap().picks.push(pick);
        h.app.tool.as_mut().unwrap().picks.push("|".into());
        h.step(&json!({"click": {"world": [0, 20, 20]}})).unwrap();
        h.settle();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert_eq!(sketch.wires.len(), 1, "the near wall's line");
        let w = &sketch.wires[0];
        assert!(w.pts.iter().all(|p| p.x.abs() < 1e-3 && (p.y - 20.0).abs() < 1e-3), "{:?}", w.pts);
        let top = w.pts.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - 60.0).abs() < 1e-3, "past the top edge to the line's end: {top}");
        drop(state);

        let at = crate::scenario::handle_at("sketch_palette:toggle:project_surface_past_edge").expect("still offered");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(2);
        assert!(!super::surface_past_edge());
        h.step(&json!({"key": "Escape"})).unwrap();
    }

    /// Project to Surface without the right-click: with curves of another sketch picked, a click
    /// on the face projects them at once. A rectangle wider than the cylinder lands its two level
    /// sides; its upright sides miss the wall, and the status line names them. A face clicked
    /// before any curve projects nothing and says to pick curves first.
    #[test]
    fn a_click_on_the_face_projects_the_picked_curves_and_names_those_that_miss() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 0], "diameter": 40})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 50})).unwrap();
        // On XZ the sketch's y runs along world -Z: the rectangle is x -30..30, z 10..30, at y = 40.
        let src = h.app.run("sketch.create", json!({"plane": "XZ", "offset": 40})).unwrap()["sketch"].as_u64().unwrap();
        h.app
            .run("sketch.line", json!({"points": [[-30, -10], [30, -10], [30, -30], [-30, -30]], "closed": true, "ids": ["l0", "l1", "l2", "l3"]}))
            .unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XZ", "offset": 60})).unwrap();
        super::set_surface_along_curves(false);
        h.step(&json!({"start": "sketch.project_to_surface"})).unwrap();
        h.settle();

        h.step(&json!({"click": {"world": [0, 20, 20]}})).unwrap();
        h.settle();
        let (said, _, error) = h.app.status.clone().unwrap();
        assert!(error && said.contains("first"), "{said}");
        let wires = |h: &crate::scenario::Harness| {
            let state = crate::open_meshing::session_world(&h.app.session);
            state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.wires.len()
        };
        assert_eq!(wires(&h), 0);

        for curve in ["l0", "l1", "l2", "l3"] {
            let pick = json!({"sketch": src, "curve": curve}).to_string();
            h.app.tool.as_mut().unwrap().picks.push(pick);
        }
        h.step(&json!({"click": {"world": [0, 20, 20]}})).unwrap();
        h.settle();
        assert_eq!(wires(&h), 2, "the two level sides on the near half of the wall");
        let (said, _, _) = h.app.status.clone().unwrap();
        assert!(said.contains("l1") && said.contains("l3") && !said.contains("l0"), "{said}");
        assert!(h.app.tool.as_ref().unwrap().picks.is_empty(), "the picks start over");
    }

    /// Project to Surface onto several faces (#41886): Shift+click picks a face, lit as a selected
    /// one, and again drops it; Esc drops the faces and keeps the curves; a click on the last face
    /// projects onto all of them in one step. A line over a step's two tops lands on both.
    #[test]
    fn shift_click_picks_several_faces_to_project_onto() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0]})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 40, "height": 20, "corner": [-20, -20, 0], "operation": "join"})).unwrap();
        let src = h.app.run("sketch.create", json!({"plane": "XY", "offset": 50})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points": [[-15, 0], [15, 0]], "ids": ["l"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 60})).unwrap();
        super::set_surface_along_curves(false);
        h.step(&json!({"start": "sketch.project_to_surface"})).unwrap();
        h.settle();
        h.app.tool.as_mut().unwrap().picks.push(json!({"sketch": src, "curve": "l"}).to_string());
        let picked = |h: &crate::scenario::Harness| {
            let tool = h.app.tool.as_ref().unwrap();
            tool.picks.len() + tool.surface.targets.len()
        };
        let lit = |h: &crate::scenario::Harness| h.app.highlighted().iter().filter(|x| matches!(x, solidcraft_engine::Sel::Face { .. })).count();
        let levels = |h: &crate::scenario::Harness| -> Vec<f64> {
            let state = crate::open_meshing::session_world(&h.app.session);
            let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            sketch.wires.iter().map(|w| w.pts[0].z.round()).collect()
        };
        let (high, low) = (json!([-10, 10, 20]), json!([10, 10, 10]));

        h.step(&json!({"click": {"world": high}, "shift": true})).unwrap();
        h.settle();
        assert_eq!((picked(&h), lit(&h)), (2, 1), "the face is picked and lit");
        h.step(&json!({"click": {"world": high}, "shift": true})).unwrap();
        h.settle();
        assert_eq!((picked(&h), lit(&h)), (1, 0), "again: dropped");
        h.step(&json!({"click": {"world": high}, "shift": true})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert_eq!((picked(&h), lit(&h)), (1, 0), "Esc drops the faces, not the curve");
        assert!(levels(&h).is_empty());

        h.step(&json!({"click": {"world": high}, "shift": true})).unwrap();
        h.step(&json!({"click": {"world": low}})).unwrap();
        h.settle();
        assert_eq!(levels(&h), [20.0, 10.0], "a piece on each top");
        assert_eq!((picked(&h), lit(&h)), (0, 0), "the picks start over");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(levels(&h).is_empty(), "one step to undo");

        // All faces picked with Shift: a click on one of them projects onto them once each.
        h.app.tool.as_mut().unwrap().picks.push(json!({"sketch": src, "curve": "l"}).to_string());
        for face in [&high, &low] {
            h.step(&json!({"click": {"world": face}, "shift": true})).unwrap();
        }
        h.step(&json!({"click": {"world": low}})).unwrap();
        h.settle();
        assert_eq!(levels(&h), [20.0, 10.0]);
    }
}
