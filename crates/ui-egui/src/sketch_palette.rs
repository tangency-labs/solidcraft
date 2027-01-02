//! The Sketch Palette: a panel docked at the right while a sketch is being edited, like a
//! command dialog. Feature Options: the modes of the creation tool that is running, as icon
//! buttons, or for Canvas and Decal whether the placed image follows a frame in the sketch. Options: the line type of the selected curves (normal, construction, centerline),
//! Look At, and the display toggles kept with the sketch (grid, snap, slice, profiles, points,
//! dimensions, constraints, projected geometry, construction geometry, 3D sketch); the sketch's
//! degrees of freedom. Finish Sketch sits at the bottom unless a pen has been detected; then
//! Done leaves the running tool, and Finish Sketch stays on the ribbon. Toggles run `sketch.options`, line types
//! `sketch.construction` / `sketch.centerline`. Under Snap, in a design with a point cloud,
//! Snap to point clouds is a drawing mode kept as a preference (`sketch_snap_to_point_clouds`,
//! #14352), not with the sketch. So is the fixed snap step under More (`sketch_snap_step_mm`, #2604).
//!
//! The line type is also a drawing mode: with nothing selected, Construction (or X) makes what
//! is drawn next construction geometry until it is switched back.
//!
//! The shared host owns panel placement. In Classic, the palette docks at the right edge and its
//! header drags it, like a command dialog's title (#8923).

use crate::i18n::LocaleNames as _;
use crate::ui_kit::BackingTooltipExt as _;
use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::Sel;

use crate::SolveApp;
use solidcraft_theme::Tokens;

pub(crate) const INSTANCE_ID: &str = "sketch-options";

/// Which last editing view, if any, an existing sketch reuses when reopened (#18998).
/// Chosen from the Sketch Palette; remembered cameras stay scoped to the open design.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchOpenView {
    /// The existing behaviour: turn to face the sketch if the separate look-at option is on.
    #[default]
    Face,
    /// Use the view left at Finish or Cancel.
    Last,
    /// Use only the last view left at Finish; Cancel does not replace it.
    LastFinished,
}

impl SketchOpenView {
    pub const ALL: [Self; 3] = [Self::Face, Self::Last, Self::LastFinished];

    pub fn label_id(self) -> &'static str {
        match self {
            Self::Face => "ui.palette_sketch_open_view.face",
            Self::Last => "ui.palette_sketch_open_view.last",
            Self::LastFinished => "ui.palette_sketch_open_view.last_finished",
        }
    }
}

thread_local! {
    /// The drawing line type (0 normal, 1 construction, 2 centerline) and the sketch it is for,
    /// by design ([`solidcraft_engine::Session::uid`]): sketch ids repeat across designs.
    static MODE: RefCell<BTreeMap<u64, (u8, Option<u64>)>> = const { RefCell::new(BTreeMap::new()) };
    /// The line new curves are mirrored about, as `sketch.mirror` names it, with the design
    /// ([`solidcraft_engine::Session::uid`]) and the sketch it is in; `None` while Mirror while
    /// drawing is off.
    static MIRROR: RefCell<Option<(u64, u64, String)>> = const { RefCell::new(None) };
}

/// Option keys and existing localized labels. The primary design rows are selected below;
/// the remaining display options live in More. Point/profile labels share the dialog IDs.
pub const TOGGLES: &[(&str, &str)] = &[
    ("grid", "Sketch Grid"),
    ("snap", "Snap"),
    ("slice", "Slice"),
    ("show_profile", "ui.profile"),
    ("show_points", "ui.points"),
    ("show_dimensions", "Dimensions"),
    ("show_constraints", "Constraints"),
    ("show_projected", "Projected Geometries"),
    ("show_construction", "Construction Geometries"),
    ("show_control_polygons", "sketch.show_control_polygons"),
    ("sketch_3d", "3D Sketch"),
];

/// Does the sketch hold any geometry of its own: a drawn curve or a 3D curve? Projected curves
/// and the origin are held in place and do not count.
pub fn has_geometry(sketch: &solidcraft_engine::sketch::Sketch) -> bool {
    sketch.curves.iter().any(|c| c.link.is_none()) || sketch.wires.iter().any(|w| w.link.is_none())
}

/// Nothing the user added: no curve, 3D curve, constraint or dimension, pattern, projection,
/// text or offset, and no point but the fixed origin.
pub fn is_blank(sketch: &solidcraft_engine::sketch::Sketch) -> bool {
    !has_geometry(sketch)
        && sketch.constraints.is_empty()
        && sketch.patterns.is_empty()
        && sketch.links.is_empty()
        && sketch.offsets.is_empty()
        && sketch.freeform_offsets.is_empty()
        && sketch.points.iter().all(|p| p.id == "origin")
}

/// The degrees-of-freedom line: "No geometry yet" (an empty sketch only has its fixed origin),
/// "Fully constrained" or "N degrees of freedom".
pub fn dof_text(dof: usize, ok: bool, has_geometry: bool) -> String {
    if !ok {
        "Constraints conflict".into()
    } else if !has_geometry {
        "No geometry yet".into()
    } else if dof == 0 {
        "Fully constrained".into()
    } else if dof == 1 {
        "1 degree of freedom".into()
    } else {
        format!("{dof} degrees of freedom")
    }
}

/// The line type new curves get in the sketch being edited (0 normal, 1 construction,
/// 2 centerline, 3 infinite); a new sketch starts normal.
pub fn mode(app: &SolveApp) -> u8 {
    let (m, sk) = MODE.with(|c| c.borrow().get(&app.session.uid).copied()).unwrap_or_default();
    if sk.is_some() && sk == app.session.active_sketch { m } else { 0 }
}

/// Switch the drawing line type (with a status hint).
pub fn set_mode(app: &mut SolveApp, m: u8) {
    MODE.with(|c| c.borrow_mut().insert(app.session.uid, (m, app.session.active_sketch)));
    if let Some(d) = app.dialog.as_mut()
        && let crate::dialogs::Kind::SketchProject { construction, .. } | crate::dialogs::Kind::SketchIntersect { construction, .. } = &mut d.kind
    {
        *construction = m == 1;
    }
    let hint = match m {
        1 => tr!(app, "sketch.mode_construction", normal = app.tr_label("Normal")),
        2 => tr!(app, "sketch.mode_centerline").into(),
        3 => tr!(app, "sketch.mode_infinite").into(),
        _ => tr!(app, "sketch.mode_normal").into(),
    };
    app.set_tool_hint(hint);
}

/// X / the toolbar's Construction: convert the selected curves, or with nothing selected
/// switch construction mode on or off.
pub fn toggle_construction(app: &mut SolveApp) {
    let curves = selected_curves(app);
    // Selected points switch too (#18448); the origin is the sketch's own and stays as it is.
    let points: Vec<String> = app
        .session
        .selection
        .iter()
        .filter_map(|sel| crate::sketch_modify_ui::point_id(&app.session, sel))
        .filter(|id| *id != "origin")
        .map(str::to_string)
        .collect();
    if curves.is_empty() && points.is_empty() && app.session.active_sketch.is_none() {
        app.set_status(tr!(app, "sketch.construction_needs_sketch"), false);
    } else if curves.is_empty() && points.is_empty() {
        let m = if mode(app) == 1 { 0 } else { 1 };
        set_mode(app, m);
    } else {
        let mut params = json!({});
        if !curves.is_empty() {
            params["curves"] = json!(curves);
        }
        if !points.is_empty() {
            params["points"] = json!(points);
        }
        let _ = app.run("sketch.construction", params);
    }
}

/// Commands that create sketch curves and inherit the drawing line type.
fn takes_drawing_line_type(id: &str) -> bool {
    solidcraft_engine::find_command(id).is_some_and(|c| c.tab == "SKETCH" && c.panel == "CREATE")
        || matches!(
            id,
            "sketch.project"
                | "sketch.intersect"
                | "sketch.include_3d"
                | "sketch.project_to_surface"
                | "sketch.intersection_curve"
                | "sketch.spun_profile"
                | "sketch.isoparametric_curve"
                | "sketch.fit_curves_to_section"
        )
}

/// Offset and Blend Curve make curves from curves already there. In Construction mode they make
/// construction curves, as the drawing tools do (#29333): the command is asked for them, so they
/// are made in its own undo step. Centerline and Infinite are line types for lines drawn, so they
/// leave these commands alone. A caller's own `construction` is kept.
pub fn construction_policy(app: &SolveApp, id: &str, params: &mut Value) {
    if matches!(id, "sketch.offset" | "sketch.blend_curve")
        && mode(app) == 1
        && let Some(params) = params.as_object_mut()
    {
        params.entry("construction").or_insert(json!(true));
    }
}

/// Curves a drawing command just made take the drawing line type.
pub fn apply_mode(app: &mut SolveApp, id: &str, result: &Value) {
    if solidcraft_engine::cmd::construction_line_mode(id).is_some() {
        return;
    }
    let m = mode(app);
    if m == 0 || !takes_drawing_line_type(id) {
        return;
    }
    // Drawing reports its curves as `curves`; Project and the other link commands report them per
    // link, `links[].curves` (#9945).
    let links = result["links"].as_array().into_iter().flatten().map(|l| &l["curves"]);
    let curves: Vec<String> = std::iter::once(&result["curves"])
        .chain(links)
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_string))
        .collect();
    if curves.is_empty() {
        return;
    }
    let lines: Vec<String> = if m == 2 || m == 3 {
        let st = app.session.model.state();
        let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return };
        curves
            .iter()
            .filter(|c| {
                ss.sketch
                    .curve_index(c)
                    .and_then(|i| ss.sketch.curves.get(i))
                    .is_some_and(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { .. }))
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let rest: Vec<String> = curves.iter().filter(|c| !lines.contains(c)).cloned().collect();
    // Part of the drawing's own undo step.
    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
    if !lines.is_empty() {
        let line_type = if m == 3 { "sketch.infinite" } else { "sketch.centerline" };
        let _ = app.session.execute(line_type, &json!({ "curves": lines, "value": true }));
    }
    if !rest.is_empty() {
        let _ = app.session.execute("sketch.construction", &json!({ "curves": rest, "value": true }));
    }
    start.join(&mut app.session.undo);
}

/// Is `id` still a line of the sketch being edited, or one of its axes (`x`, `y`)?
fn is_straight(app: &SolveApp, id: &str) -> bool {
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return false };
    match ss.sketch.curve_index(id).and_then(|i| ss.sketch.curves.get(i)) {
        Some(curve) => matches!(curve.kind, solidcraft_engine::sketch::CurveKind::Line { .. }),
        None => matches!(id, "x" | "y"),
    }
}

/// The line new curves are mirrored about in the sketch being edited (#15341), while Mirror while
/// drawing is on.
pub fn drawing_mirror(app: &SolveApp) -> Option<String> {
    let (design, sketch, line) = MIRROR.with(|c| c.borrow().clone())?;
    (app.session.uid == design && app.session.active_sketch == Some(sketch) && is_straight(app, &line)).then_some(line)
}

/// Mirror while drawing ends when its sketch is left, its line is deleted or another design comes to
/// the front, and stays off when they come back. Asked after each command and in each frame.
pub fn end_left_mirror(app: &SolveApp) {
    if MIRROR.with(|c| c.borrow().is_some()) && drawing_mirror(app).is_none() {
        MIRROR.with(|c| c.replace(None));
    }
}

/// Does a command given `sketch` (none: the sketch being edited) draw in the sketch being edited?
fn draws_here(app: &SolveApp, sketch: Option<&Value>) -> bool {
    let Some(active) = app.session.active_sketch else { return false };
    match sketch {
        None | Some(Value::Null) => true,
        Some(Value::String(name)) => *name == active.to_string() || app.session.doc.feature(active).is_some_and(|f| f.name == *name),
        Some(id) => id.as_u64() == Some(active),
    }
}

/// Switch Mirror while drawing on, about the one line or sketch axis selected, or off.
pub fn toggle_drawing_mirror(app: &mut SolveApp) {
    if drawing_mirror(app).is_some() {
        MIRROR.with(|c| c.replace(None));
        app.set_status(tr!(app, "sketch.mirror_drawing_off"), false);
        return;
    }
    let lines: Vec<String> = app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::SketchCurve { id, .. } if is_straight(app, id) => Some(id.clone()),
            Sel::Axis { name, feature: None } => crate::tools::sketch_axis_of(app, name).map(str::to_string),
            _ => None,
        })
        .collect();
    let (Some(sketch), [line]) = (app.session.active_sketch, lines.as_slice()) else {
        app.set_status(tr!(app, "sketch.mirror_drawing_needs_line"), false);
        return;
    };
    MIRROR.with(|c| c.replace(Some((app.session.uid, sketch, line.clone()))));
    app.set_status(tr!(app, "sketch.mirror_drawing_on"), false);
}

/// Curves and points a drawing command just made are mirrored about the chosen line, in the
/// drawing's own undo step. Text and geometry that follows a source, such as a projected edge,
/// are left out, and so is what a script draws in another sketch, which it names as `sketch`.
pub fn apply_mirror(app: &mut SolveApp, id: &str, sketch: Option<&Value>, result: &Value) {
    if id == "sketch.text" || !solidcraft_engine::find_command(id).is_some_and(|c| c.tab == "SKETCH" && c.panel == "CREATE") {
        return;
    }
    let Some(line) = drawing_mirror(app).filter(|_| draws_here(app, sketch)) else { return };
    let made = |key: &str| result["created"][key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let entities: Vec<String> = {
        let st = crate::open_meshing::session_world(&app.session);
        let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return };
        let own = |id: &String| ss.sketch.curve_index(id).and_then(|i| ss.sketch.curves.get(i)).is_some_and(|c| c.link.is_none());
        let curves: Vec<String> = made("curves").into_iter().filter(own).collect();
        if id == "sketch.point" { made("points") } else { curves }
    };
    if entities.is_empty() {
        return;
    }
    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
    if let Err(error) = app.session.execute("sketch.mirror", &json!({"entities": entities, "line": line, "join": true})) {
        app.set_status(tr!(app, "sketch.mirror_drawing_failed", error = &error.to_string()), true);
    }
    start.join(&mut app.session.undo);
}

/// A sketch just made starts with the Sketch Grid choice made last (#28838), in the undo step
/// that made it.
pub fn apply_grid_choice(app: &mut SolveApp, id: &str) {
    if !app.preferences.sketch_grid_hidden || !matches!(id, "sketch.create" | "sketch.create3d") {
        return;
    }
    let Some(sketch) = app.session.active_sketch else { return };
    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
    let _ = app.session.execute("sketch.options", &json!({ "sketch": sketch, "grid": false }));
    start.join(&mut app.session.undo);
}

/// Selected curves of the active sketch.
fn selected_curves(app: &SolveApp) -> Vec<String> {
    app.session.selection.iter().filter_map(|s| if let Sel::SketchCurve { id, .. } = s { Some(id.clone()) } else { None }).collect()
}

/// The line types among the selected curves of the active sketch, indexed like the palette's
/// buttons (0 normal, 1 construction, 2 centerline, 3 infinite); a mixed selection marks each of
/// its types.
fn selected_linetypes(app: &SolveApp) -> [bool; 4] {
    let mut types = [false; 4];
    let curves = selected_curves(app);
    if curves.is_empty() {
        return types;
    }
    let st = crate::open_meshing::session_world(&app.session);
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return types };
    for c in curves.iter().filter_map(|id| ss.sketch.curve_index(id).and_then(|i| ss.sketch.curves.get(i))) {
        let k = if c.infinite {
            3
        } else if c.centerline {
            2
        } else if c.construction {
            1
        } else {
            0
        };
        if let Some(t) = types.get_mut(k) {
            *t = true;
        }
    }
    types
}

/// Set the line type of the selected curves: 0 normal, 1 construction, 2 centerline, 3 infinite
/// (the last two for lines).
pub fn set_linetype(app: &mut SolveApp, kind: u8) {
    let curves = selected_curves(app);
    if curves.is_empty() {
        app.set_status(tr!(app, "sketch.select_curves_first"), false);
        return;
    }
    let lines: Vec<String> = {
        let st = crate::open_meshing::session_world(&app.session);
        let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else { return };
        curves
            .iter()
            .filter(|id| {
                ss.sketch
                    .curve_index(id)
                    .and_then(|i| ss.sketch.curves.get(i))
                    .is_some_and(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { .. }))
            })
            .cloned()
            .collect()
    };
    let r = match kind {
        0 => {
            if !lines.is_empty() {
                let _ = app.run("sketch.centerline", json!({ "curves": lines, "value": false }));
            }
            app.run("sketch.construction", json!({ "curves": curves, "value": false }))
        }
        1 => {
            if !lines.is_empty() {
                let _ = app.run("sketch.infinite", json!({ "curves": lines, "value": false }));
            }
            app.run("sketch.construction", json!({ "curves": curves, "value": true }))
        }
        3 if lines.is_empty() => Err("an infinite line must be a line".to_string()),
        3 => app.run("sketch.infinite", json!({ "curves": lines, "value": true })),
        _ if lines.is_empty() => Err("a centerline must be a line".to_string()),
        _ => app.run("sketch.centerline", json!({ "curves": lines, "value": true })),
    };
    if let Err(e) = r {
        app.set_status(e, true);
    }
}

/// The palette's content width in `vp`; it gives way to the viewport on narrow views.
/// The line types, in the order of the mode and of the selection flags: key, icon master and name.
const LINE_TYPES: [(&str, &str, &str); 4] = [
    ("normal", "normal", "Normal"),
    ("construction", "construction", "Construction"),
    ("centerline", "centerline", "Centerline"),
    ("infinite", "infinite", "Infinite"),
];

/// Is a sketch being edited? That is the palette's own condition.
pub fn editing(app: &SolveApp) -> bool {
    crate::workspace::tool_receives_input(app)
        && app.session.active_sketch.and_then(|s| crate::open_meshing::session_world(&app.session).sketch(s).map(|_| ())).is_some()
}

/// Is the Canvas or Decal tool running? The palette then shows the tool's frame mode (#18405),
/// with no sketch open as well: there it holds that mode alone.
pub fn image_tool(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(|t| matches!(t.cmd, "canvas.insert" | "canvas.decal"))
}

/// The panel while Canvas or Decal runs with no sketch open: the tool's name, and its frame mode.
fn image_tool_presentation(app: &SolveApp) -> Option<crate::panel_runtime::PanelPresentation> {
    let spec = solidcraft_engine::find_command(app.tool.as_ref()?.cmd)?;
    Some(crate::panel_runtime::PanelPresentation {
        title: app.tr_command(spec.id, spec.label).to_owned(),
        icon: spec.icon.into(),
        status: None,
        attention: false,
        actions: Vec::new(),
        menu_heading: None,
    })
}

/// The frame mode as a Feature Options checkbox; whether it was clicked.
fn frame_mode_row(ui: &mut egui::Ui, framing: bool) -> bool {
    let section = crate::ui_kit::section(ui, "feature", "Feature Options", true, |ui| {
        crate::ui_kit::checkbox_row(ui, "frame_image", tr!("ui.palette_frame_image"), framing)
    });
    section_alias("sketch_palette:feature_fold", "Feature Options");
    section.unwrap_or(false)
}

/// "Use fixed plane" while the Canvas or Decal tool stands refused on a face that can't keep an
/// attachment; whether it was clicked.
fn fixed_plane_rows(ui: &mut egui::Ui) -> bool {
    crate::dialogs::tool_body::desktop_fields(ui, |host| crate::dialogs::fixed_plane_offer(host, tr!("ui.image_use_fixed_plane_explained")))
}

/// The body while Canvas or Decal runs with no sketch open: the frame mode, which then frames the
/// placed image in a new sketch, under the way out of a refused face.
fn image_tool_body(app: &mut SolveApp, ui: &mut egui::Ui) {
    let framing = app.preferences.frame_images_in_sketch;
    let offered = crate::sketch_tools::fixed_plane_offered(app);
    let (use_fixed, clicked) = crate::ui_kit::scope(ui, |ui| (offered && fixed_plane_rows(ui), frame_mode_row(ui, framing)));
    if clicked {
        crate::prefs::remember_send_choice(app, |p| p.frame_images_in_sketch = !framing);
    }
    if use_fixed {
        crate::sketch_tools::place_on_fixed_plane(app);
    }
}

/// The creation family of the tool that is running, and the exact variant it is running, when
/// that family has more than one mode to switch between.
///
/// Family membership comes from the declared table in `sketch_families`, never from the shape of
/// the id. `sketch.line` and `sketch.line.midpoint` are one family although only one of them
/// carries a variant suffix, and `sketch.ellipse`, `sketch.conic` and `sketch.text` carry no
/// family at all. The table also fixes the order the modes are shown in, which a derived rule
/// cannot express.
///
/// A tool outside a family has nothing to switch to, so the section stays hidden rather than
/// showing a single button that does nothing. The palette's vertical space is already budgeted
/// down to the footer, so an inert row would cost the Options list real height.
fn active_feature(app: &SolveApp) -> Option<(&'static crate::sketch_families::Family, &'static str)> {
    let tool = app.tool.as_ref()?;
    // The Line tool drawing an arc by direction is still the Line tool: its options stay, with the
    // row that goes back to lines.
    let line_arc = app.preferences.line_arc_by_direction && crate::sketch_line_arc::in_arc_mode(tool);
    let id = if line_arc { "sketch.line" } else { tool.cmd };
    let family = crate::sketch_families::family(id)?;
    (family.commands.len() > 1).then_some((family, id))
}

/// The tool whose degree the Feature Options' Degree row sets (#12323).
const SPLINE_WITH_DEGREE: &str = "sketch.spline.control_point";

/// The tool whose palette shows a Continuity row: `sketch.blend_curve`'s `continuity`.
const BLEND_CURVE: &str = "sketch.blend_curve";

/// The levels a sketch blend curve offers: what the active kernel builds for one
/// (`Construction::BlendCurve`), Tangent (G1) to Smooth curvature change (G4) in solidcore.
pub(crate) fn blend_curve_levels() -> crate::ui_kit::continuity::Levels {
    use solidcraft_engine::kernel::{Builds as _, Construction};
    crate::dialogs_surface::levels(&Construction::BlendCurve.offered())
}

/// A Degree row's text as a degree: a whole number from 1 to 9, else none.
fn degree_of(text: &str) -> Option<u8> {
    text.trim().parse::<u8>().ok().filter(|d| (1..=cad_values::MAX_BEZIER_DEGREE as u8).contains(d))
}

/// The degree Control Point Spline starts at (#12323): the palette's Degree row, or the last
/// degree it held while it holds text that is no degree from 1 to 9.
pub fn spline_degree(app: &SolveApp) -> u8 {
    degree_of(&app.ui.spline_degree).unwrap_or(app.ui.spline_degree_last)
}

/// The Dimension tool's row while it places a linear dimension (#26398): the kit's dropdown row,
/// as the palette's other mode choices (When opening an existing sketch), so every choice shows
/// its whole name. Returns the orientation picked, if any, and where the row and its open list
/// are, so picking from them keeps the dimension's value box open.
fn dimension_orientation_row(
    app: &SolveApp,
    ui: &mut egui::Ui,
    current: crate::dim_view::DimensionOrientation,
) -> (Option<crate::dim_view::DimensionOrientation>, egui::Rect) {
    use crate::dim_view::DimensionOrientation;
    let options = DimensionOrientation::ALL.map(|choice| app.tr_by_id(choice.label_id()));
    let mut selected = DimensionOrientation::ALL.iter().position(|choice| *choice == current).unwrap_or(0);
    let mut chosen = None;
    let label = app.tr_by_id("sketch.dimension_orientation");
    let tip = app.tr_by_id("sketch.dimension_orientation_tip");
    let row = crate::ui_kit::with_row_label_tooltip(ui, tip, |ui| {
        ui.scope(|ui| {
            crate::ui_kit::row(ui, label, |ui| {
                let response = crate::ui_kit::dropdown(ui, "dimension_orientation", &mut selected, &options).backing_on_hover_text(tip);
                crate::scenario::publish_target("sketch_palette:dim_orientation", response.rect);
                if response.changed() {
                    chosen = DimensionOrientation::ALL.get(selected).copied();
                }
            });
        })
        .response
    });
    let mut area = row.rect;
    for (option, name) in options.iter().zip(["auto", "aligned", "horizontal", "vertical"]) {
        if let Some(rect) = crate::scenario::rect_of(&format!("dialog:{label}:{option}")) {
            crate::scenario::publish_target(&format!("sketch_palette:dim_orientation:{name}"), rect);
            area = area.union(rect);
        }
    }
    (chosen, area)
}

fn section_alias(name: &str, title: &str) {
    if let Some(at) = crate::scenario::handle_at(&format!("dialog:section:{title}")) {
        crate::scenario::publish_handle(name, at);
    }
}

/// Count the sketch's independent input coordinates and radii before constraints. The solver
/// stores remaining DOF but no total: fixed/projected inputs are constants, not free variables.
/// Arc endpoints already supply their radii through coordinates, as in the solver's layout.
/// `left_out`: construction geometry that isn't counted ([`crate::sketch_freedom::left_out`]).
fn unconstrained_total(sketch: &solidcraft_engine::sketch::Sketch, left_out: &solidcraft_engine::sketch::ConstructionParts) -> usize {
    let coordinates = sketch.points.iter().enumerate().filter(|(i, p)| !p.fixed && p.link.is_none() && !left_out.point(*i)).count().saturating_mul(2);
    let radii = sketch
        .curves
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            !c.fixed
                && c.link.is_none()
                && !left_out.curve(*i)
                && matches!(c.kind, solidcraft_engine::sketch::CurveKind::Circle { .. } | solidcraft_engine::sketch::CurveKind::Ellipse { .. })
        })
        .count();
    coordinates.saturating_add(radii)
}

fn constrained_fraction(remaining: usize, total: usize, solved: bool) -> f32 {
    if !solved {
        0.0
    } else if total == 0 {
        if remaining == 0 { 1.0 } else { 0.0 }
    } else {
        1.0 - remaining.min(total) as f32 / total as f32
    }
}

fn constraint_status(remaining: usize, solved: bool, geometry: bool) -> String {
    if !solved || !geometry || remaining == 0 {
        crate::i18n::tr_dyn(&dof_text(remaining, solved, geometry))
    } else {
        solidcraft_ui_text::format(if remaining == 1 { "sketch.dof_left_one" } else { "sketch.dof_left" }, &[("count", &remaining.to_string())])
    }
}

/// The active sketch supplies presentation while the host retains placement.
pub(crate) fn shared_presentation(app: &SolveApp) -> Option<crate::panel_runtime::PanelPresentation> {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    if !editing(app) {
        return if image_tool(app) {
            image_tool_presentation(app)
        } else {
            // An environment's card (Form, Assemble).
            crate::environment::card_presentation(app)
        };
    }
    if crate::brush_3d::active(app) {
        return Some(crate::panel_runtime::PanelPresentation {
            title: tr!(app, "cmd.sketch.brush_3d").into(),
            icon: "spline".into(),
            status: None,
            attention: false,
            actions: Vec::new(),
            menu_heading: None,
        });
    }
    let active = app.session.active_sketch?;
    let world = crate::open_meshing::session_world(&app.session);
    let sketch = world.sketch(active)?;
    let solved = sketch.report.shown_ok();
    let remaining = crate::sketch_freedom::shown(app, &world, active).unwrap_or_else(|| sketch.report.shown_dof());
    // A default name such as `Sketch1` reads as the browser shows it (`Esquisse1` in French); a
    // name the user gave stays as typed.
    let title = if sketch.name.trim().is_empty() || sketch.name.len() > 256 {
        tr!(app, "ui.palette_sketch_options").to_owned()
    } else {
        solidcraft_ui_text::Locale::for_language(&app.preferences.language).given_name(&sketch.name)
    };
    Some(crate::panel_runtime::PanelPresentation {
        title,
        icon: "sketch".into(),
        status: Some(constraint_status(remaining, solved, has_geometry(&sketch.sketch))),
        attention: !solved,
        actions: Vec::new(),
        menu_heading: None,
    })
}

/// Only offer individual geometric constraints. Delete expands a shared midpoint glyph,
/// and removing a pattern relation breaks the whole pattern. Dimensions own parameters.
fn redundant_constraints(ss: &solidcraft_engine::doc::SolvedSketch) -> Vec<Sel> {
    use solidcraft_engine::sketch::ConstraintKind::Midpoint;
    use std::collections::HashSet;

    if ss.report.redundant.is_empty() || !ss.report.shown_ok() || !ss.report.keeps_orientation() {
        return Vec::new();
    }
    let sk = &ss.sketch;
    let mut eligible: HashSet<_> = ss.report.redundant.iter().map(String::as_str).collect();
    for id in sk
        .groups
        .iter()
        .filter(|g| !g.is_open())
        .flat_map(|g| sk.group_held_constraint_ids(g))
        .chain(sk.patterns.iter().flat_map(|p| &p.instances).flat_map(|i| i.constraints.iter().map(String::as_str)))
    {
        eligible.remove(id);
    }
    let mut midpoints = HashSet::new();
    let mut shared = HashSet::new();
    for c in &sk.constraints {
        if !c.driven
            && let Midpoint { p, .. } = c.kind
            && !midpoints.insert(p)
        {
            shared.insert(p);
        }
    }
    sk.constraints
        .iter()
        .filter(|c| eligible.contains(c.id.as_str()) && !c.driven && !c.kind.is_dimension())
        .filter(|c| !matches!(c.kind, Midpoint { p, .. } if shared.contains(&p)))
        .map(|c| Sel::SketchConstraint { id: c.id.clone() })
        .collect()
}

#[derive(Clone, Default)]
struct NameDraft {
    source: String,
    text: String,
}

pub(crate) fn shared_body(app: &mut SolveApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    if !editing(app) {
        if image_tool(app) {
            image_tool_body(app, ui);
        } else {
            crate::environment::show_card(app, ui);
        }
        return;
    }
    if crate::brush_3d::active(app) {
        let width_range = crate::brush_3d::width_range(app);
        let done = crate::ui_kit::scope(ui, |ui| {
            let top = ui.cursor().top();
            crate::brush_3d::width_slider(ui, &app.session.doc, &mut app.ink_diameter, width_range);
            crate::brush_3d::palette(app, ui);
            let done = crate::ui_kit::button(ui, tr!("sketch.brush_3d.done"), crate::ui_kit::Button::Primary);
            crate::panel_runtime::register_content_focus(ui.ctx(), &done);
            crate::panel_runtime::report_content_extent(ui, top, done.rect.bottom() - top, false);
            done.clicked()
        });
        if done {
            crate::tools::finish(app);
        }
        return;
    }
    let (opts, remaining, solved, total, geometry, open_ends, untied_ends, redundant) = {
        let Some(active) = app.session.active_sketch else { return };
        let st = crate::open_meshing::session_world(&app.session);
        let Some(ss) = st.sketch(active) else { return };
        (
            ss.sketch.view.clone(),
            crate::sketch_freedom::shown(app, &st, active).unwrap_or_else(|| ss.report.shown_dof()),
            ss.report.shown_ok(),
            unconstrained_total(&ss.sketch, &crate::sketch_freedom::left_out(app, &ss.sketch)),
            has_geometry(&ss.sketch),
            ss.ends.open.len(),
            ss.ends.untied.len(),
            if app.tool.is_none() && app.dialog.is_none() && !ss.sketch.view.hide_constraints { redundant_constraints(ss) } else { Vec::new() },
        )
    };
    let is_fully_constrained = remaining == 0 && solved && geometry;
    let status = constraint_status(remaining, solved, geometry);
    let fraction = constrained_fraction(remaining, total, solved && geometry);
    let option_label = |label: &'static str| {
        if matches!(label, "ui.profile" | "ui.points" | "sketch.show_control_polygons") {
            solidcraft_ui_text::tr_by_id(label)
        } else {
            app.tr_label(label)
        }
    };
    let more = tr!("ui.palette_more");
    let shown = |key: &str| match key {
        "grid" => !opts.hide_grid,
        "snap" => !opts.no_snap,
        "slice" => opts.slice,
        "show_profile" => !opts.hide_profile,
        "show_points" => !opts.hide_points,
        "show_dimensions" => !opts.hide_dimensions,
        "show_constraints" => !opts.hide_constraints,
        "show_projected" => !opts.hide_projected,
        "show_construction" => !opts.hide_construction,
        "show_control_polygons" => !opts.hide_control_polygons,
        "sketch_3d" => opts.three_d,
        _ => false,
    };
    let mut set: Option<(String, bool)> = None;
    let hide_design_unit = app.ui.dimension_hide_design_unit;
    let mut toggle_hide_design_unit = false;
    // Snap to point-cloud samples (#14352): a drawing mode, so it sits under Snap here and not in
    // Preferences; kept for the next sketch. Only a design with a point cloud shows it, so the
    // palette is as tall as before for every other design.
    let has_clouds = !app.session.doc.point_clouds.is_empty();
    let cloud_snap = app.preferences.sketch_snap_to_point_clouds;
    let mut cloud_snap_clicked = false;
    // A snap step of the user's own (#2604): kept for the next sketch, like the snap modes.
    let snap_step = crate::prefs::sketch_snap_step(&app.preferences);
    let mut chosen_snap_step = None;
    let grid_ctx = crate::prefs::grid_draw_context(&app.preferences, &app.session.doc.units, 0.0);
    let steps = crate::prefs::SKETCH_SNAP_STEP_MM;
    let drawn_step = solidcraft_engine::view::sketch_grid_step_with(app.cam.half_height(), grid_ctx).0.clamp(*steps.start(), *steps.end());
    let (units, decimals) = (app.session.doc.units.clone(), app.preferences.length_decimals);
    let selected_only = app.ui.constraint_glyphs_selected_only;
    let mut toggle_selected_only = false;
    let grid_on_faces = app.ui.sketch_grid_on_faces;
    let mut toggle_grid_on_faces = false;
    // Pick only this sketch (#29459): kept for the next sketch, like the snap modes above.
    let picks_inside = app.preferences.sketch_picks_inside_only;
    let mut picks_inside_clicked = false;
    // Leave construction geometry out of the degrees of freedom (#28954): kept for the next sketch.
    let without_construction = crate::sketch_freedom::without_construction(app);
    let mut without_construction_clicked = false;
    let open_view = app.ui.sketch_open_view;
    let mut chosen_open_view = None;
    let mut linetype = None;
    let mut construction = false;
    let mut look = false;
    let mut finish = false;
    let mut finish_tool = false;
    let pen_footer = app.pen_seen;
    let tool_out = app.tool.is_some();
    let mut cancel = false;
    let mut slice_changed = false;
    let mut tie = false;
    let mut select_redundant = false;
    let mut start = None;
    // A group open for editing its contents: its name, and Close Group.
    let open_group = crate::sketch_group_tree::open_group(app);
    let mut close_group = false;
    let feature = active_feature(app);
    // The Canvas and Decal tools' mode (#18405): whether the image they place on this sketch's
    // plane gets a construction rectangle in it to follow. A tool's mode, so it is here and not
    // in Preferences; it is kept for the next time either tool runs.
    let image_tool = image_tool(app);
    // Blend Curve's Continuity row: the shared continuity picker, its level kept for the next
    // blend curve. The panel only reads `app`, so it edits a copy.
    let blend_curve = app.tool.as_ref().is_some_and(|t| t.cmd == BLEND_CURVE);
    let mut blend_level = app.ui.blend_curve_continuity;
    // A straight slot's Continuity and Lead-in rows, kept for the next slot in the same way.
    let (mut slot_level, mut slot_lead_in) = (app.ui.slot_continuity, app.ui.slot_lead_in.clone());
    let dim_orientation = app.tool.as_ref().filter(|t| crate::dim_view::supports_orientation(app, t)).map(|t| t.dimension_orientation);
    let mut chosen_dim_orientation = None;
    // Automatic placement of new dimension values (#29994): the first row under More, with or
    // without the Dimension tool, so it never moves and can be set before the tool starts.
    let dim_auto = crate::dim_view::auto_place();
    let mut dim_auto_clicked = false;
    // The middle for new dimension values (#26661), beside it: saved, unlike it.
    let dim_centred = app.preferences.dimension_values_centred;
    let mut dim_centred_clicked = false;
    // The Dimension tool's readable names for driven dimensions (#37434): a mode of that tool, so
    // it is here and not in Preferences; kept for the next time the tool runs.
    let dimension_tool = app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension);
    let (driven_names, driven_prefix) = (app.preferences.driven_dimension_auto_names, app.preferences.driven_dimension_name_prefix);
    let (mut driven_names_clicked, mut driven_prefix_clicked) = (false, false);
    let mut naming_rows = None;
    let mirroring = drawing_mirror(app).is_some();
    let mut mirror_clicked = false;
    // Project to Surface's direction (#6994): along this sketch's normal or along that of the
    // sketch each curve is drawn in. A mode of the tool, kept for the next time it runs.
    // In a 3D sketch nobody chose a plane for, there is only the curves' own sketch to follow.
    let no_plane = opts.three_d && opts.no_plane_chosen;
    let surface_along = app.tool.as_ref().filter(|t| t.cmd == "sketch.project_to_surface").map(|_| crate::sketch_tools::surface_along_curves());
    let mut chosen_surface_along = None;
    // Project to Surface's Past Edge (#34823): continue a curve that runs past the face's edge
    // on the face's surface. A mode of the tool, kept for the next time it runs.
    let surface_past_edge = crate::sketch_tools::surface_past_edge();
    let mut surface_past_edge_clicked = false;
    let framing = app.preferences.frame_images_in_sketch;
    let mut frame_image = false;
    let fixed_offered = image_tool && crate::sketch_tools::fixed_plane_offered(app);
    let mut use_fixed = false;
    let infer = app.preferences.sketch_infer_constraints;
    let mut infer_clicked = false;
    // The 3-Point Arc's tangent snap (#20719): a mode of that tool, so it is here and not in
    // Preferences; kept for the next time the tool runs.
    let arc_snap = app.preferences.sketch_arc_tangent_snap;
    let mut arc_snap_clicked = false;
    // The Line tool's arcs by pointer direction (#41399), a mode of that tool, so it is here and
    // not in Preferences; kept for the next time. With it, whether the chain draws lines or arcs.
    let line_arcs = app.preferences.line_arc_by_direction;
    let next_is_arc = app.tool.as_ref().is_some_and(crate::sketch_line_arc::in_arc_mode);
    let next_offered = crate::sketch_line_arc::can_choose_next(app);
    let mut line_arcs_clicked = false;
    let mut round_last = false;
    let mut chosen_next = None;
    // Whether a shape's key starts the tool listed next to it rather than the one used last
    // (#22247): a mode of the shape tools, so it is here and not in Preferences; kept.
    let listed = app.preferences.shortcut_starts_listed_tool;
    let mut listed_clicked = false;
    // Control Point Spline's Degree row edits a copy, as the panel only reads `app` (#12323).
    let mut degree_text = app.ui.spline_degree.clone();
    let has_curves = !selected_curves(app).is_empty();
    let selected_types = if has_curves { selected_linetypes(app) } else { std::array::from_fn(|i| mode(app) == i as u8) };
    // A construction line tool that can draw a segment has a line type of its own, which the Line
    // Type icons show and set while it runs, in place of the drawing line type it does not use
    // (#15066).
    // With the Construction/Normal switch (`construction_line_classic`) they leave the tool alone.
    let tool_line_type = app.tool.as_ref().filter(|t| !has_curves && !t.classic).and_then(|t| {
        let mode = solidcraft_engine::cmd::construction_line_mode(t.cmd)?;
        crate::sketch_construction::has_line_type(mode).then(|| crate::sketch_construction::shown_line_type(t))
    });
    let row_types: [bool; 4] = match tool_line_type {
        Some(kind) => std::array::from_fn(|i| i == usize::from(kind)),
        None => selected_types,
    };
    let mut plane_hovered = false;
    let mut plane_clicked = false;
    let mut rename_to: Option<(u64, String)> = None;
    let draw_body = |ui: &mut egui::Ui| {
        let t = Tokens::get();
        if let Some((name, _)) = &open_group {
            let text = solidcraft_ui_text::format("ui.group_open_banner", &[("name", name)]);
            let banner = ui.label(egui::RichText::new(text).strong().color(t.sketch_group)).backing_on_hover_text(app.tr("ui.group_open_tip"));
            crate::scenario::publish_rect("sketch_palette:open_group", banner.rect);
            let button = crate::ui_kit::button(ui, app.tr_command("sketch.group.close", "Close Group"), crate::ui_kit::Button::Primary);
            crate::panel_runtime::register_content_focus(ui.ctx(), &button);
            crate::scenario::publish_handle("sketch_palette:close_group", button.rect.center());
            close_group = button.clicked();
            ui.separator();
        }
        let report_style = if is_fully_constrained {
            crate::ui_kit::Text::SuccessReport("sketch_constraints")
        } else {
            crate::ui_kit::Text::Report("sketch_constraints", !solved)
        };
        let status_label = crate::ui_kit::text(ui, &status, report_style);
        let meter = crate::ui_kit::progress(ui, "sketch_palette", fraction);
        crate::scenario::publish_target("sketch_palette:status_header", status_label.rect.union(meter.rect).intersect(ui.clip_rect()));
        crate::scenario::publish_rect("sketch_palette:meter", meter.rect);
        crate::scenario::publish_count("sketch_palette:constrained_fraction", f64::from(fraction));
        if !redundant.is_empty() {
            let label = tr!("sketch.select_redundant", count = &redundant.len().to_string());
            let button = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal).backing_on_hover_text(tr!("sketch.select_redundant_tip"));
            crate::panel_runtime::register_content_focus(ui.ctx(), &button);
            crate::scenario::publish_handle("sketch_palette:select_redundant", button.rect.center());
            select_redundant = button.clicked();
        }
        if let Some(id) = app.session.active_sketch
            && let Some(feature) = app.session.doc.feature(id)
        {
            let draft_id = egui::Id::unique(("sketch_palette_name", id));
            let mut draft = ui.ctx().data(|d| d.get_temp::<NameDraft>(draft_id)).unwrap_or_default();
            if draft.source != feature.name {
                draft.source = feature.name.clone();
                draft.text = feature.name.clone();
            }
            let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
            let (enter, response) =
                crate::ui_kit::row(ui, app.tr_label("Name"), |ui| crate::ui_kit::text_field_reserving(ui, &mut draft.text, "", 0.0));
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            crate::scenario::publish_target("sketch_palette:name", response.rect.intersect(ui.clip_rect()));
            if !enter && escaped && (response.has_focus() || response.lost_focus()) {
                draft.text = draft.source.clone();
            } else if enter || response.lost_focus() {
                let next = draft.text.trim().to_string();
                if next.is_empty() {
                    draft.text = draft.source.clone();
                } else if next != feature.name {
                    rename_to = Some((id, next));
                }
            }
            ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));
        }
        // A 3D sketch nobody chose a plane for only rests on XY: that plane isn't named here.
        if !no_plane
            && let Some(feature) = app.session.active_sketch.and_then(|id| app.session.doc.feature(id))
            && let solidcraft_engine::doc::FeatureKind::Sketch { plane, .. } = &feature.kind
        {
            let value = crate::sketch_attachment_ui::plane_description(&app.session.doc, plane);
            let button = crate::ui_kit::row(ui, tr!("ui.viewport_status_section_plane"), |ui| {
                crate::ui_kit::button(ui, &value, crate::ui_kit::Button::Ghost)
                    .backing_on_hover_text(tr!("sketch_panel.change_plane_tip", plane = &value))
            });
            crate::panel_runtime::register_content_focus(ui.ctx(), &button);
            crate::scenario::publish_target("sketch_palette:plane", button.rect.intersect(ui.clip_rect()));
            plane_hovered = button.hovered();
            plane_clicked = button.clicked();
        }
        if open_ends > 0 {
            let text = tr!("sketch.open_ends", count = &open_ends.to_string());
            ui.label(egui::RichText::new(text).size(t.font_small).color(t.warning)).backing_on_hover_text(tr!(app, "ui.open_ends_tip"));
        }
        if untied_ends > 0 {
            ui.horizontal(|ui| {
                let text = tr!("sketch.untied_ends", count = &untied_ends.to_string());
                ui.label(egui::RichText::new(text).size(t.font_small).color(t.warning)).backing_on_hover_text(tr!(app, "ui.untied_ends_tip"));
                let button = crate::ui_kit::button(ui, tr!(app, "ui.tie_ends"), crate::ui_kit::Button::Normal)
                    .backing_on_hover_text(tr!(app, "ui.tie_ends_tip"));
                crate::panel_runtime::register_content_focus(ui.ctx(), &button);
                crate::scenario::publish_handle("sketch_palette:tie_ends", button.rect.center());
                tie = button.clicked();
            });
        }

        if let Some((family, current)) = feature {
            let section = crate::ui_kit::section(ui, "feature", "Feature Options", true, |ui| {
                let choices: Vec<_> = family
                    .commands
                    .iter()
                    .filter_map(|id| solidcraft_engine::find_command(id))
                    .map(|spec| crate::ui_kit::ToolChoice {
                        key: spec.id,
                        icon: spec.icon,
                        label: app.tr_command(spec.id, spec.label),
                        enabled: spec.info(&app.session).enabled,
                    })
                    .collect();
                let section = ui.vertical(|ui| crate::ui_kit::tool_choices(ui, app.tr_label(family.label), current, &choices));
                crate::scenario::publish_rect("sketch_palette:feature_options", section.response.rect);
                if current == "sketch.line" {
                    infer_clicked = crate::ui_kit::checkbox_row_with_help(
                        ui,
                        "infer_constraints",
                        tr!(app, "ui.palette_infer_constraints"),
                        infer,
                        tr!(app, "ui.palette_infer_constraints_tip"),
                    );
                }
                if current == "sketch.arc.three_point" {
                    arc_snap_clicked = crate::ui_kit::checkbox_row(ui, "arc_tangent_snap", tr!("ui.palette_arc_tangent_snap"), arc_snap);
                }
                if current == "sketch.line" {
                    line_arcs_clicked = crate::ui_kit::checkbox_row_with_help(
                        ui,
                        "line_arc_by_direction",
                        tr!(app, "ui.palette_line_arc_by_direction"),
                        line_arcs,
                        tr!(app, "ui.palette_line_arc_by_direction_tip"),
                    );
                    if crate::sketch_line_arc::can_round(app) {
                        let button = crate::ui_kit::button(ui, tr!(app, "ui.line_round_last"), crate::ui_kit::Button::Normal);
                        crate::panel_runtime::register_content_focus(ui.ctx(), &button);
                        crate::scenario::publish_handle("sketch_palette:round_last_corner", button.rect.center());
                        round_last = button.clicked();
                    }
                    if line_arcs {
                        let options = [app.tr_command("sketch.line", "Line"), tr!(app, "ui.arc")];
                        let mut selected = usize::from(next_is_arc);
                        crate::ui_kit::with_row_label_tooltip(ui, tr!(app, "ui.line_draw_tip"), |ui| {
                            crate::ui_kit::row(ui, tr!(app, "ui.line_draw"), |ui| {
                                let segments = crate::ui_kit::Segments {
                                    targets: &["sketch_palette:line_draw:line", "sketch_palette:line_draw:arc"],
                                    enabled: &[true, next_offered],
                                    small: true,
                                    ..Default::default()
                                };
                                if crate::ui_kit::segmented(ui, &mut selected, &options, segments) {
                                    chosen_next = Some(if selected == 1 { "arc" } else { "line" });
                                }
                            });
                        });
                    }
                }
                // Control Point Spline draws at the degree set here, 3 (a cubic) unless changed;
                // the canvas takes its clicks as before (#12323).
                if current == SPLINE_WITH_DEGREE {
                    let label = tr!("ui.spline_degree");
                    let eval = |text: &str| degree_of(text).map(f64::from);
                    let limits = crate::ui_kit::Count { min: 1, max: i64::from(cad_values::MAX_BEZIER_DEGREE as u8), eval: &eval };
                    crate::ui_kit::with_row_label_tooltip(ui, tr!("ui.spline_degree_tip"), |ui| {
                        crate::ui_kit::count_row(ui, label, &mut degree_text, &limits)
                    });
                    if degree_of(&degree_text).is_none() {
                        crate::ui_kit::warning_caption(ui, label, tr!("ui.spline_degree_tip"));
                    }
                }
                if crate::sketch_slot::straight(current) {
                    crate::sketch_slot::rows(ui, &mut slot_level, &mut slot_lead_in);
                }
                // Only for a family whose tools a key starts.
                if family.commands.iter().any(|id| crate::keymap::display_for(app, id).is_some()) {
                    listed_clicked =
                        crate::ui_kit::checkbox_row(ui, "shortcut_starts_listed_tool", tr!("ui.palette_shortcut_starts_listed_tool"), listed);
                }
                section.inner
            });
            start = section.flatten();
            section_alias("sketch_palette:feature_fold", "Feature Options");
            // The tool icons' last row otherwise all but touches the Line Type row.
            ui.add_space(t.space_6);
        }
        if image_tool {
            use_fixed = fixed_offered && fixed_plane_rows(ui);
            frame_image = frame_mode_row(ui, framing);
            ui.add_space(t.space_6);
        }
        if blend_curve {
            crate::ui_kit::section(ui, "feature", "Feature Options", true, |ui| {
                crate::ui_kit::continuity::row_ui(ui, "Continuity", "blend_curve_continuity", &mut blend_level, blend_curve_levels());
            });
            section_alias("sketch_palette:feature_fold", "Feature Options");
            ui.add_space(t.space_6);
        }
        if let Some(along_curves) = surface_along {
            crate::ui_kit::section(ui, "feature", "Feature Options", true, |ui| {
                let options = [tr!(app, "ui.project_surface_along_sketch").to_string(), tr!(app, "ui.project_surface_along_curves").to_string()];
                let options: Vec<&str> = options.iter().map(String::as_str).collect();
                let mut selected = usize::from(along_curves || no_plane);
                crate::ui_kit::with_row_label_tooltip(ui, tr!(app, "ui.project_surface_direction_tip"), |ui| {
                    crate::ui_kit::row(ui, "ui.direction", |ui| {
                        let segments = crate::ui_kit::Segments {
                            targets: &["sketch_palette:project_surface:along_sketch", "sketch_palette:project_surface:along_curves"],
                            // (only then: a list here keeps a narrow panel from showing the choice as a dropdown)
                            enabled: if no_plane { &[false, true] } else { &[] },
                            small: true,
                            // Each label as wide as its text, so neither is cut short.
                            proportional: true,
                            ..Default::default()
                        };
                        // A click where there is no choice leaves the one kept for other sketches.
                        if crate::ui_kit::segmented(ui, &mut selected, &options, segments) && !no_plane {
                            chosen_surface_along = Some(selected == 1);
                        }
                    });
                });
                surface_past_edge_clicked = crate::ui_kit::checkbox_row_with_help(
                    ui,
                    "project_surface_past_edge",
                    tr!(app, "ui.project_surface_past_edge"),
                    surface_past_edge,
                    tr!(app, "ui.project_surface_past_edge_tip"),
                );
            });
            section_alias("sketch_palette:feature_fold", "Feature Options");
            ui.add_space(t.space_6);
        }
        if dimension_tool {
            let top = ui.next_widget_position().y;
            crate::ui_kit::section(ui, "feature", "Feature Options", true, |ui| {
                driven_names_clicked = crate::ui_kit::checkbox_row_with_help(
                    ui,
                    "driven_dimension_auto_names",
                    tr!("ui.palette_driven_auto_names"),
                    driven_names,
                    tr!("ui.palette_driven_auto_names_tip"),
                );
                if driven_names {
                    driven_prefix_clicked = crate::ui_kit::checkbox_row_with_help(
                        ui,
                        "driven_dimension_name_prefix",
                        tr!("ui.palette_driven_name_prefix"),
                        driven_prefix,
                        tr!("ui.palette_driven_name_prefix_tip"),
                    );
                }
            });
            section_alias("sketch_palette:feature_fold", "Feature Options");
            // A click on them leaves a value being typed open, as the orientation row does; only
            // their visible part, as the palette scrolls.
            let rows = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.min_rect().bottom());
            naming_rows = Some(rows.intersect(ui.clip_rect()));
            ui.add_space(t.space_6);
        }
        crate::ui_kit::row(ui, "Line Type", |ui| {
            // Normal, Construction, Centerline and the Infinite line, as icons. With a
            // selection a click converts it; without, it picks the mode new curves use.
            let segments = LINE_TYPES.map(|(key, icon, name)| {
                let name = app.tr_label(name);
                let tip = if has_curves { tr!("sketch.make_selection", linetype = name) } else { tr!("sketch.draw_curves", linetype = name) };
                crate::ui_kit::IconSegment { key, icon, tip, enabled: true }
            });
            let mut selected = row_types.iter().position(|on| *on).unwrap_or(usize::MAX);
            if crate::ui_kit::segmented_icons(ui, &mut selected, &segments, &row_types) {
                linetype = u8::try_from(selected).ok();
            }
        });
        // In words: the selection's line types (several for a mixed selection), the mode new
        // curves are drawn in, or what the construction line tool will draw.
        let names: Vec<&str> = LINE_TYPES.iter().zip(row_types).filter(|(_, on)| *on).map(|((_, _, name), _)| app.tr_label(name)).collect();
        crate::ui_kit::caption(ui, "Line Type", &names.join(", "));
        for key in ["show_constraints", "show_dimensions", "show_points", "snap"] {
            if let Some((_, label)) = TOGGLES.iter().find(|(k, _)| *k == key)
                && crate::ui_kit::checkbox_row(ui, key, option_label(label), shown(key))
            {
                set = Some((key.to_string(), !shown(key)));
            }
            if key == "snap" && has_clouds {
                cloud_snap_clicked = crate::ui_kit::checkbox_row(ui, "snap_to_point_clouds", tr!("ui.palette_snap_to_point_clouds"), cloud_snap);
            }
            if key == "show_dimensions" {
                toggle_hide_design_unit = crate::ui_kit::checkbox_row(
                    ui,
                    "dimension_hide_design_unit",
                    solidcraft_ui_text::tr("ui.palette_hide_design_unit"),
                    hide_design_unit,
                );
            }
        }
        // The Dimension tool's orientation (#26398), after the Line Type and display rows rather
        // than first: Auto, where the pointer decides, is what most dimensions want.
        let orientation_row = dim_orientation.map(|current| dimension_orientation_row(&*app, ui, current));
        if let Some((choice, _)) = orientation_row {
            chosen_dim_orientation = choice;
        }
        let dim_controls = orientation_row.map(|(_, area)| area);
        let mut auto_row = None;
        construction =
            crate::ui_kit::checkbox_row(ui, "construction_mode", tr!("ui.palette_construction_mode"), row_types.get(1).copied().unwrap_or(false));
        let fold_top = ui.next_widget_position().y;
        let mut content_top = None;
        crate::ui_kit::section(ui, "more", more, false, |ui| {
            // Keep the normal palette height and canvas click area unchanged.
            let top = ui.next_widget_position().y;
            content_top = Some(top);
            dim_auto_clicked = crate::ui_kit::checkbox_row_with_help(
                ui,
                "dimension_auto_place",
                tr!("ui.palette_dimension_auto_place"),
                dim_auto,
                tr!("ui.palette_dimension_auto_place_tip"),
            );
            dim_centred_clicked = crate::ui_kit::checkbox_row_with_help(
                ui,
                "dimension_values_centred",
                tr!("ui.palette_dimension_values_centred"),
                dim_centred,
                tr!("ui.palette_dimension_values_centred_tip"),
            );
            // A click on either leaves a value being typed open, as the orientation row does.
            // only its visible part: the palette scrolls, and a row scrolled out of view must not
            // take canvas clicks below a short palette (#29994 review)
            auto_row = Some(egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.min_rect().bottom()).intersect(ui.clip_rect()));
            mirror_clicked = crate::ui_kit::checkbox_row_with_help(
                ui,
                "mirror_while_drawing",
                tr!("ui.palette_mirror_drawing"),
                mirroring,
                tr!("ui.palette_mirror_drawing_tip"),
            );
            toggle_selected_only =
                crate::ui_kit::checkbox_row(ui, "constraint_glyphs_selected_only", tr!("ui.palette_constraint_glyphs_selected_only"), selected_only);
            picks_inside_clicked = crate::ui_kit::checkbox_row_with_help(
                ui,
                "picks_inside_sketch",
                tr!("ui.palette_picks_inside_sketch"),
                picks_inside,
                tr!("ui.palette_picks_inside_sketch_tip"),
            );
            without_construction_clicked = crate::ui_kit::checkbox_row_with_help(
                ui,
                "dof_without_construction",
                tr!("ui.palette_dof_without_construction"),
                without_construction,
                tr!("ui.palette_dof_without_construction_tip"),
            );
            if crate::ui_kit::checkbox_row_with_help(
                ui,
                "fixed_snap_step",
                tr!("ui.palette_fixed_snap_step"),
                snap_step.is_some(),
                tr!("ui.palette_fixed_snap_step_tip"),
            ) {
                // Switched on, it starts at the spacing of the lines on screen, so nothing jumps.
                chosen_snap_step = Some(if snap_step.is_some() { 0.0 } else { drawn_step });
            }
            if let Some(mut step) = snap_step {
                crate::ui_kit::row(ui, tr!("ui.palette_snap_step"), |ui| {
                    let field = crate::ui_kit::bounded_length_field(ui, &mut step, &units, decimals, crate::prefs::SKETCH_SNAP_STEP_MM, 0.1);
                    crate::scenario::publish_target("sketch_palette:snap_step", field.rect);
                    if field.changed() {
                        chosen_snap_step = Some(step);
                    }
                });
            }
            for &(key, label) in TOGGLES {
                if !["show_constraints", "show_dimensions", "show_points", "snap"].contains(&key)
                    && crate::ui_kit::checkbox_row(ui, key, option_label(label), shown(key))
                {
                    set = Some((key.to_string(), !shown(key)));
                }
                // Under Sketch Grid, and only while that grid is shown.
                if key == "grid" && shown(key) {
                    toggle_grid_on_faces = crate::ui_kit::checkbox_row_with_help(
                        ui,
                        "sketch_grid_on_faces",
                        tr!("ui.palette_sketch_grid_on_faces"),
                        grid_on_faces,
                        tr!("ui.palette_sketch_grid_on_faces_tip"),
                    );
                }
            }
            // A tool option, not a Preferences row. Face preserves the existing
            // reopen behaviour; remembered cameras are only kept while the design is open.
            // Its long label gets a label column of its own (#27973): in the palette's shared
            // column it would narrow the Line Type buttons whenever More is open.
            crate::ui_kit::scope(ui, |ui| {
                crate::ui_kit::row(ui, tr!("ui.palette_sketch_open_view"), |ui| {
                    let mut selected = SketchOpenView::ALL.iter().position(|choice| *choice == open_view).unwrap_or(0);
                    let choices = SketchOpenView::ALL.map(|choice| solidcraft_ui_text::tr_by_id(choice.label_id()));
                    let response = crate::ui_kit::dropdown(ui, "sketch_open_view", &mut selected, &choices)
                        .backing_on_hover_text(tr!("ui.palette_sketch_open_view_note"));
                    crate::scenario::publish_target("sketch_palette:open_view", response.rect);
                    if let Some(&choice) = SketchOpenView::ALL.get(selected)
                        && choice != open_view
                    {
                        chosen_open_view = Some(choice);
                    }
                });
            });
        });
        section_alias("sketch_palette:options_fold", more);
        // More's own header, folded or open: the click that opens it leaves a value being typed
        // open too, so Automatic placement under it is reached with the value kept (#29994
        // review). Its width is the palette's rows' (`min_rect`), not the window's, and only its
        // visible part counts: a header scrolled below a short palette takes no canvas click.
        // A part wholly out of view is no rect at all, so it adds nothing to the union.
        let fold_bottom = content_top.unwrap_or_else(|| ui.min_rect().bottom());
        let fold = egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), fold_top..=fold_bottom).intersect(ui.clip_rect());
        // Each row is kept on its own, never their union: the union would also cover the rows
        // between them (Construction mode), where a value being typed must not stay open.
        crate::dim_view::set_palette_orientation_rects(
            dim_controls.filter(|r| r.is_positive()),
            [auto_row, naming_rows, Some(fold)].into_iter().flatten().filter(|r| r.is_positive()).collect(),
        );
    };
    let mut draw_footer = |ui: &mut egui::Ui| {
        // A detected pen gets a way out of the tool without a keyboard. Mouse-only sessions
        // keep the existing Finish Sketch footer; the ribbon always keeps Finish Sketch.
        let (cancel_button, button) = if pen_footer && !tool_out {
            (crate::ui_kit::wide_secondary_with_empty_primary(ui, tr!("cmd.sketch_cancel")), None)
        } else {
            let label = if pen_footer { tr!("ui.dialog_done") } else { "Finish Sketch" };
            let (cancel, action) = crate::ui_kit::wide_secondary_and_primary(ui, tr!("cmd.sketch_cancel"), label);
            (cancel, Some(action))
        };
        crate::panel_runtime::register_content_focus(ui.ctx(), &cancel_button);
        crate::scenario::publish_rect("sketch_palette:cancel", cancel_button.rect);
        crate::scenario::publish_handle("sketch_palette:cancel", cancel_button.rect.center());
        if let Some(button) = button {
            crate::panel_runtime::register_content_focus(ui.ctx(), &button);
            let name = if pen_footer { "sketch_palette:done" } else { "sketch_palette:finish" };
            crate::scenario::publish_rect(name, button.rect);
            crate::scenario::publish_handle(name, button.rect.center());
            if pen_footer {
                finish_tool = button.clicked();
            } else {
                finish = button.clicked();
            }
        }
        cancel = cancel_button.clicked();
        let (at, slice) = crate::ui_kit::button_pair(
            ui,
            "sketch_palette",
            [false, opts.slice],
            [
                crate::ui_kit::PairButton { key: "look_at", label: tr!("ui.look_at"), icon: Some("lookat") },
                crate::ui_kit::PairButton { key: "slice", label: "Slice", icon: None },
            ],
        );
        look = at;
        slice_changed = slice;
    };
    let at_top = crate::ui_kit::DialogButtons::current(&ctx) == crate::ui_kit::DialogButtons::Top;
    crate::ui_kit::scope(ui, |ui| {
        let footer_height = if at_top {
            draw_footer(ui);
            0.0
        } else {
            crate::ui_kit::Panel::pinned_footer(ui, "shared_sketch_palette_footer", 2, draw_footer).response.rect.height()
        };
        let top = ui.cursor().top();
        let body_inset = body_inset();
        let options = egui::ScrollArea::vertical()
            .id_salt("sc_palette_options")
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| egui::Frame::NONE.inner_margin(body_inset).show(ui, draw_body));
        crate::scenario::publish_rect("sketch_palette:options", options.inner_rect);
        crate::scenario::publish_count("sketch_palette:options:scroll_y", f64::from(options.state.clamped_offset().y));
        crate::scenario::publish_count("sketch_palette:options:content_height", f64::from(options.content_size.y));
        crate::panel_runtime::report_content_extent(ui, top, options.content_size.y + footer_height, false);
    });
    if set.is_none() && slice_changed {
        set = Some(("slice".into(), !opts.slice));
    }
    if let Some(step) = chosen_snap_step {
        app.preferences.sketch_snap_step_mm = step;
    }
    if cloud_snap_clicked {
        crate::prefs::remember_send_choice(app, |p| p.sketch_snap_to_point_clouds = !cloud_snap);
    }
    if toggle_hide_design_unit {
        // A view-only palette choice; never modify the sketch or its undo history.
        app.ui.dimension_hide_design_unit = !hide_design_unit;
    }
    if toggle_grid_on_faces {
        app.ui.sketch_grid_on_faces = !grid_on_faces;
    }
    if toggle_selected_only {
        app.ui.constraint_glyphs_selected_only = !selected_only;
    }
    if let Some(sketch) = app.session.active_sketch {
        let owner = (app.session.uid, sketch);
        let hover = plane_hovered.then_some(owner);
        if app.hovered_sketch_plane != hover {
            app.hovered_sketch_plane = hover;
            ctx.request_repaint();
        }
        if change_plane_confirmed(&ctx, owner, plane_clicked) {
            app.leave_sketch("sketch.finish", Some(owner));
            return;
        }
    }
    if let Some(choice) = chosen_open_view {
        app.ui.sketch_open_view = choice;
    }
    if let Some((key, on)) = set {
        let grid = key == "grid";
        let mut params = serde_json::Map::new();
        params.insert(key, Value::Bool(on));
        match app.run("sketch.options", Value::Object(params)) {
            // Kept for the next new sketch (#28838).
            Ok(_) if grid => crate::prefs::remember_send_choice(app, |p| p.sketch_grid_hidden = !on),
            Ok(_) => {}
            Err(error) => app.set_status(error, true),
        }
    }
    // With a construction line tool running, the Construction mode box switches the tool's
    // segment between Construction and Normal, as the Line Type icons do.
    if construction && tool_line_type.is_some() {
        construction = false;
        linetype = Some(if row_types[1] { 0 } else { 1 });
    }
    if let Some(kind) = linetype
        && tool_line_type.is_some()
    {
        // The click would otherwise leave the shape's dimension box without the keyboard.
        crate::sketch_dims::restore_box_focus(app, &ctx);
        if let Some(t) = app.tool.as_mut() {
            crate::sketch_construction::choose_line_type(&ctx, t, kind);
        }
    } else if let Some(kind) = linetype {
        if has_curves {
            set_linetype(app, kind);
        } else {
            set_mode(app, kind);
        }
        // The button click would otherwise leave the shape's dimension box without the keyboard.
        crate::sketch_dims::restore_box_focus(app, &ctx);
    }
    if construction {
        toggle_construction(app);
    }
    if frame_image {
        crate::prefs::remember_send_choice(app, |p| p.frame_images_in_sketch = !framing);
    }
    if use_fixed {
        crate::sketch_tools::place_on_fixed_plane(app);
    }
    if infer_clicked {
        crate::prefs::remember_send_choice(app, |p| p.sketch_infer_constraints = !infer);
    }
    if arc_snap_clicked {
        crate::prefs::remember_send_choice(app, |p| p.sketch_arc_tangent_snap = !arc_snap);
    }
    if round_last {
        crate::sketch_line_arc::round_last(app);
    }
    if line_arcs_clicked {
        crate::prefs::remember_send_choice(app, |p| p.line_arc_by_direction = !line_arcs);
        crate::sketch_dims::restore_box_focus(app, &ctx);
    }
    if let Some(kind) = chosen_next.filter(|kind| (*kind == "arc") != next_is_arc) {
        if let Err(error) = app.run("sketch.line.segment_kind", json!({"kind": kind})) {
            app.set_status(error, true);
        }
        crate::sketch_dims::restore_box_focus(app, &ctx);
    }
    if mirror_clicked {
        toggle_drawing_mirror(app);
        crate::sketch_dims::restore_box_focus(app, &ctx);
    }
    if picks_inside_clicked {
        crate::prefs::remember_send_choice(app, |p| p.sketch_picks_inside_only = !picks_inside);
    }
    if without_construction_clicked {
        app.preferences.sketch_dof_without_construction = !without_construction;
    }
    if listed_clicked {
        crate::prefs::remember_send_choice(app, |p| p.shortcut_starts_listed_tool = !listed);
    }
    app.ui.blend_curve_continuity = blend_level;
    app.ui.slot_continuity = slot_level;
    app.ui.slot_lead_in = slot_lead_in;
    if degree_text != app.ui.spline_degree {
        // Text that is no degree yet (an emptied row, 12) keeps the last degree the tool had.
        if let Some(degree) = degree_of(&degree_text) {
            app.ui.spline_degree_last = degree;
            if let Some(t) = app.tool.as_mut() {
                t.spline_degree = degree;
            }
        }
        app.ui.spline_degree = degree_text;
    }
    if dim_auto_clicked {
        crate::dim_view::set_auto_place(!dim_auto);
        crate::dim_view::restore_edit_focus(&ctx);
    }
    if dim_centred_clicked {
        app.preferences.dimension_values_centred = !dim_centred;
        crate::dim_view::restore_edit_focus(&ctx);
    }
    if driven_names_clicked || driven_prefix_clicked {
        app.preferences.driven_dimension_auto_names ^= driven_names_clicked;
        app.preferences.driven_dimension_name_prefix ^= driven_prefix_clicked;
        crate::dim_view::restore_edit_focus(&ctx);
    }
    if let Some(choice) = chosen_dim_orientation {
        crate::dim_view::set_dimension_orientation(app, choice);
        crate::dim_view::restore_edit_focus(&ctx);
    }
    if let Some(along_curves) = chosen_surface_along {
        crate::sketch_tools::set_surface_along_curves(along_curves);
    }
    if surface_past_edge_clicked {
        crate::sketch_tools::set_surface_past_edge(!surface_past_edge);
    }
    if let Some(id) = start {
        app.start(id);
    }
    if tie && let Err(error) = app.run("sketch.loose_ends.tie", json!({})) {
        app.set_status(error, true);
    }
    if select_redundant {
        match app.run("select.set", json!({ "items": redundant })) {
            Ok(_) => {
                // Delete also acts on picks outside the session selection.
                crate::sketch3d::pick(app, None);
                crate::model_notes::select(app, None);
                app.tree.picked_components.clear();
                app.tree.picked_canvases.clear();
                app.tree.picked_joints.clear();
                app.tree.picked_links.clear();
                app.tree.picked_timeline_groups.clear();
            }
            Err(error) => app.set_status(error, true),
        }
    }
    if close_group && let Some((_, group)) = &open_group {
        crate::sketch_group_tree::close_contents(app, group);
    }
    if look {
        if app.universal_panel_host_enabled() {
            app.viewport.host_windows = crate::ui_kit::Container::host_window_regions(&ctx);
            crate::viewport::refresh_layout(app, &ctx);
        }
        crate::dialogs::look_at_sketch_again(app);
    }
    if let Some((id, name)) = rename_to
        && let Err(error) = app.run("timeline.rename", json!({"feature": id, "name": name}))
    {
        app.set_status(error, true);
        let draft_id = egui::Id::unique(("sketch_palette_name", id));
        ctx.data_mut(|d| d.remove_temp::<NameDraft>(draft_id));
    }
    if finish_tool {
        crate::toolbar::finish_tool(app);
    }
    if finish {
        app.finish_sketch();
    } else if cancel {
        app.cancel_sketch();
    }
}

/// Choosing a new support needs the model picker. Make finishing the current edit explicit
/// and let the normal Redefine Sketch Plane panel preview the change before applying it.
fn change_plane_confirmed(ctx: &egui::Context, owner: (u64, u64), clicked: bool) -> bool {
    use crate::ui_kit::{Action, Confirm};
    let id = egui::Id::unique(("sketch_palette_plane", owner));
    if !clicked && !ctx.data(|data| data.get_temp::<bool>(id).unwrap_or(false)) {
        return false;
    }
    let (closed, action) =
        Confirm::new(id, "plane", tr!("cmd.sketch_redefine")).actions(tr!("ui.finish_sketch"), tr!("ui.cancel"), None).show(ctx, true, |ui| {
            crate::ui_kit::text(ui, tr!("sketch_panel.change_plane_confirm"), crate::ui_kit::Text::Inline);
        });
    ctx.data_mut(|data| data.insert_temp(id, !closed && action == Action::None));
    action == Action::Ok
}

/// The inner margin of the options panel's body, between the panel's edge and its rows: the
/// sketch palette's and Assemble mode's snap bar's.
pub(crate) fn body_inset() -> egui::Margin {
    let t = Tokens::get();
    egui::Margin::symmetric((t.space_12 - t.space_4) as i8, t.space_6 as i8)
}
#[cfg(test)]
#[path = "sketch_status_tests.rs"]
mod status_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn sketch_palette_controls_dimension_unit_suffix_without_a_saved_preference() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        assert!(!h.app.ui.dimension_hide_design_unit, "old label display stays the default");
        let undo = h.app.session.undo.len();
        let at = crate::scenario::handle_at("sketch_palette:toggle:dimension_hide_design_unit")
            .expect("Sketch Palette exposes the display choice beside Dimensions");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert!(h.app.ui.dimension_hide_design_unit);
        assert_eq!(h.app.session.undo.len(), undo, "changing a view label never edits geometry");
        let at = crate::scenario::handle_at("sketch_palette:toggle:dimension_hide_design_unit").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert!(!h.app.ui.dimension_hide_design_unit);
        // `ui.set` changes only what it names: the palette's choice stays through a projection
        // switch and a layout change.
        h.app.ui.dimension_hide_design_unit = true;
        h.call("ui.set", json!({"perspective": false}));
        h.call("ui.set", json!({"layout": "docked"}));
        assert!(h.app.ui.dimension_hide_design_unit, "ui.set keeps the palette's display choice");
    }

    /// #2604: the fixed snap step is off at first, starts at the spacing of the lines on screen, and
    /// its field is there only while it is on.
    #[test]
    fn fixed_snap_step_is_a_palette_option_that_starts_at_the_drawn_grid() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        assert_eq!(h.app.preferences.sketch_snap_step_mm, 0.0);
        let more = scroll_into_options(&mut h, "sketch_palette:options_fold");
        h.call("ui.click", json!({"x": more.x, "y": more.y}));
        h.settle();
        assert!(crate::scenario::rect_of("sketch_palette:snap_step").is_none(), "no field while the step is automatic");
        let drawn = solidcraft_engine::view::sketch_grid_step(h.app.cam.half_height()).0;
        for on in [true, false] {
            let at = scroll_into_options(&mut h, "sketch_palette:toggle:fixed_snap_step");
            h.call("ui.click", json!({"x": at.x, "y": at.y}));
            h.settle();
            assert_eq!(h.app.preferences.sketch_snap_step_mm, if on { drawn } else { 0.0 });
            assert_eq!(crate::scenario::rect_of("sketch_palette:snap_step").is_some(), on);
        }
        // Zoomed far out, or far in, the lines are wider apart, or closer, than a step may be.
        for (distance, step) in [(1e6, 1000.0), (1e-4, 0.001)] {
            h.app.preferences.sketch_snap_step_mm = 0.0;
            h.app.cam.distance = distance;
            let at = scroll_into_options(&mut h, "sketch_palette:toggle:fixed_snap_step");
            h.call("ui.click", json!({"x": at.x, "y": at.y}));
            h.settle();
            assert_eq!(h.app.preferences.sketch_snap_step_mm, step, "from {distance} mm away");
            assert!(crate::scenario::rect_of("sketch_palette:snap_step").is_some());
        }
    }

    #[test]
    fn existing_sketch_open_view_is_a_palette_option_with_face_default() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.app.ui.sketch_open_view, SketchOpenView::Face);
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        let more = crate::scenario::handle_at("sketch_palette:options_fold").expect("more sketch options");
        h.call("ui.click", json!({"x": more.x, "y": more.y}));
        assert!(crate::scenario::handle_at("sketch_palette:open_view").is_some());
        assert_eq!(h.app.ui.sketch_open_view, SketchOpenView::Face);
    }

    #[test]
    fn card_uses_design_dimensions_and_all_options_still_run_commands() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let palette = h.app.viewport.palette_rect.unwrap();
        assert!(
            (palette.width() - crate::prefs::DEFAULT_BROWSER_WIDTH).abs() < 1.0,
            "palette {palette:?}, width {}",
            crate::prefs::DEFAULT_BROWSER_WIDTH
        );
        let look = crate::scenario::rect_of("sketch_palette:look_at").unwrap();
        let slice = crate::scenario::rect_of("sketch_palette:slice").unwrap();
        assert_eq!(look.size(), slice.size());
        assert_eq!(look.height(), Tokens::get().form_button_height);
        assert_eq!(crate::scenario::rect_of("sketch_palette:meter").unwrap().height(), Tokens::get().space_6);
        assert!(crate::scenario::handle_at("sketch_palette:toggle:grid").is_none());
        let more = crate::scenario::handle_at("sketch_palette:options_fold").unwrap();
        h.call("ui.click", json!({"x":more.x,"y":more.y}));
        let active = h.app.session.active_sketch.unwrap();
        for &(key, _) in TOGGLES {
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            let states: Vec<bool> = TOGGLES.iter().map(|&(k, _)| option_on(&h, k)).collect();
            // Test change: below the navigator the column is shorter and the last option sits
            // under the pinned footer; scroll each option into view first, as a person would, and
            // check that this option (and no other) flipped, so a click on a neighbour can't pass.
            let at = scroll_into_options(&mut h, &format!("sketch_palette:toggle:{key}"));
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            assert_ne!(h.app.session.doc.to_json(), before, "{key}");
            for (&(other, _), was) in TOGGLES.iter().zip(&states) {
                assert_eq!(option_on(&h, other), *was != (other == key), "clicking {key}: {other}");
            }
            if key == "grid" {
                assert!(h.app.preferences.sketch_grid_hidden, "the choice is kept for the next new sketch");
            }
            assert_eq!(h.app.session.undo.len(), undo + 1, "{key}");
            assert_eq!(h.app.session.active_sketch, Some(active));
            h.app.run("edit.undo", json!({})).unwrap();
            h.settle();
            assert_eq!(h.app.session.doc.to_json(), before, "{key}");
        }
        let construction = scroll_into_options(&mut h, "sketch_palette:toggle:construction_mode");
        h.call("ui.click", json!({"x":construction.x,"y":construction.y}));
        assert_eq!(mode(&h.app), 1);
        h.call("ui.click", json!({"x":construction.x,"y":construction.y}));
        assert_eq!(mode(&h.app), 0);
        assert!(crate::scenario::handle_at("dialog:Line Type:infinite").is_some(), "the Infinite segment is drawn");
        let infinite = scroll_into_options(&mut h, "dialog:Line Type:infinite");
        h.call("ui.click", json!({"x":infinite.x,"y":infinite.y}));
        assert_eq!(mode(&h.app), 3);
        set_mode(&mut h.app, 0);
    }

    /// Scrolls the palette's options area until the named handle is inside it, as a person
    /// would, and returns where to click. Fails if the handle never comes into view.
    fn scroll_into_options(h: &mut crate::scenario::Harness, handle: &str) -> egui::Pos2 {
        for _ in 0..8 {
            let at = crate::scenario::handle_at(handle).unwrap();
            let options = crate::scenario::rect_of("sketch_palette:options").unwrap().shrink(8.0);
            if options.contains(at) {
                break;
            }
            let delta = if at.y > options.bottom() { -120 } else { 120 };
            h.call("ui.scroll", json!({"x":options.center().x,"y":options.center().y,"delta":delta}));
            settle_scroll(h);
        }
        assert!(!h.ctx.input(|input| input.is_scrolling()), "{handle}: the options area is still scrolling");
        let at = crate::scenario::handle_at(handle).unwrap();
        let options = crate::scenario::rect_of("sketch_palette:options").unwrap();
        assert!(options.contains(at), "{handle} scrolls into view: {at:?} outside {options:?}");
        at
    }

    /// Follows the wheel's actual smoothing, rather than clicking the palette's moving content.
    fn settle_scroll(h: &mut crate::scenario::Harness) {
        h.settle();
        for _ in 0..120 {
            if h.ctx.input(|input| !input.is_scrolling()) {
                break;
            }
            h.frame();
        }
    }

    /// Whether the active sketch's palette option `key` is on, read from the sketch itself.
    fn option_on(h: &crate::scenario::Harness, key: &str) -> bool {
        let world = h.app.session.world_state().unwrap();
        let view = &world.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.view;
        match key {
            "grid" => !view.hide_grid,
            "snap" => !view.no_snap,
            "slice" => view.slice,
            "show_profile" => !view.hide_profile,
            "show_points" => !view.hide_points,
            "show_dimensions" => !view.hide_dimensions,
            "show_constraints" => !view.hide_constraints,
            "show_projected" => !view.hide_projected,
            "show_construction" => !view.hide_construction,
            "show_control_polygons" => !view.hide_control_polygons,
            "sketch_3d" => view.three_d,
            _ => panic!("unknown palette option {key}"),
        }
    }

    #[test]
    fn selected_constraint_glyphs_are_a_palette_option() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        assert!(!h.app.ui.constraint_glyphs_selected_only);
        assert!(crate::scenario::handle_at("sketch_palette:toggle:constraint_glyphs_selected_only").is_none());
        let more = crate::scenario::handle_at("sketch_palette:options_fold").expect("more sketch options");
        h.call("ui.click", json!({"x":more.x,"y":more.y}));
        let undo = h.app.session.undo.len();
        for selected in [true, false] {
            let at = crate::scenario::handle_at("sketch_palette:toggle:constraint_glyphs_selected_only").expect("palette option");
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            assert_eq!(h.app.ui.constraint_glyphs_selected_only, selected);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }

    /// #6799: the grid on the face sketched on is a choice under Sketch Grid, there while the grid is, and
    /// changes nothing in the design.
    #[test]
    fn the_sketch_grid_on_faces_is_a_palette_option() {
        const ROW: &str = "sketch_palette:toggle:sketch_grid_on_faces";
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        assert!(!h.app.ui.sketch_grid_on_faces);
        let more = crate::scenario::handle_at("sketch_palette:options_fold").expect("more sketch options");
        h.call("ui.click", json!({"x":more.x,"y":more.y}));
        let undo = h.app.session.undo.len();
        for on in [true, false] {
            // Further down than the palette's visible part shows: scrolled to, as a person would.
            let at = scroll_into_options(&mut h, ROW);
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            assert_eq!(h.app.ui.sketch_grid_on_faces, on);
            assert_eq!(h.app.session.undo.len(), undo);
        }
        let grid = scroll_into_options(&mut h, "sketch_palette:toggle:grid");
        h.call("ui.click", json!({"x":grid.x,"y":grid.y}));
        assert!(crate::scenario::handle_at(ROW).is_none(), "no row for a grid that isn't shown");
    }

    /// Whether a placed image follows a frame in the sketch is the Canvas and Decal tools' own
    /// mode (#18405): it shows in the palette while either runs, not with other tools, and the
    /// choice is kept for the next image.
    #[test]
    fn canvas_and_decal_show_their_frame_mode_in_the_palette() {
        let mut h = crate::scenario::Harness::new();
        // With no sketch open, the panel opens for Canvas with the mode alone.
        crate::sketch_tools::start_image_placement(&mut h.app, "canvas.insert", "picture.png".into());
        h.settle();
        let at = crate::scenario::handle_at("sketch_palette:toggle:frame_image").expect("the mode shows with no sketch open");
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(h.app.preferences.frame_images_in_sketch);
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(!h.app.preferences.frame_images_in_sketch);
        h.app.tool = None;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.tool = crate::tools::Tool::for_command("sketch.line");
        h.settle();
        assert!(crate::scenario::handle_at("sketch_palette:toggle:frame_image").is_none(), "other tools leave the palette as it was");
        for (cmd, on) in [("canvas.insert", true), ("canvas.decal", false)] {
            crate::sketch_tools::start_image_placement(&mut h.app, cmd, "picture.png".into());
            h.settle();
            assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some(cmd), "{cmd} waits for its click");
            let at = crate::scenario::handle_at("sketch_palette:toggle:frame_image").unwrap_or_else(|| panic!("{cmd}: no frame mode"));
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            assert_eq!(h.app.preferences.frame_images_in_sketch, on, "{cmd}");
        }
    }

    /// The palette's title names the sketch as the browser does: a default name is translated, a
    /// name the user gave is kept.
    #[test]
    fn palette_title_translates_a_default_sketch_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let title = |app: &SolveApp| shared_presentation(app).map(|p| p.title);
        assert_eq!(title(&h.app).as_deref(), Some("Sketch1"));
        h.app.preferences.language = "fr".into();
        assert_eq!(title(&h.app).as_deref(), Some("Esquisse1"));
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY", "name":"Leg"})).unwrap();
        h.settle();
        assert_eq!(title(&h.app).as_deref(), Some("Leg"));
    }

    #[test]
    fn meter_uses_input_variables_and_solver_remaining_dof() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":5})).unwrap();
        h.settle();
        let state = h.app.session.world_state().unwrap();
        let sketch = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert_eq!(unconstrained_total(&sketch.sketch, &Default::default()), 3);
        assert_eq!(sketch.report.dof, 3);
        assert_eq!(crate::scenario::count_of("sketch_palette:constrained_fraction"), Some(0.0));
        assert_eq!(constrained_fraction(2, 14, true), 1.0 - 2.0 / 14.0);
        assert_eq!(constrained_fraction(0, 0, true), 1.0);
        assert_eq!(constrained_fraction(0, 14, false), 0.0);
        assert_eq!(constrained_fraction(20, 14, true), 0.0);
    }

    #[test]
    fn ribbon_exit_finishes_the_active_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        assert!(crate::scenario::rect_of("ribbon:section:SKETCH:FINISH SKETCH").is_some());
        let at = crate::scenario::handle_at("button:sketch.finish").unwrap();
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(h.app.session.active_sketch.is_none());
    }

    #[test]
    fn palette_done_requires_a_detected_pen() {
        for pen_seen in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.pen_seen = pen_seen;
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.settle();
            assert_eq!(crate::scenario::handle_at("sketch_palette:finish").is_some(), !pen_seen);
            assert!(crate::scenario::handle_at("sketch_palette:done").is_none());
            h.app.start("sketch.line");
            h.settle();
            assert_eq!(crate::scenario::handle_at("sketch_palette:done").is_some(), pen_seen);
            assert_eq!(crate::scenario::handle_at("sketch_palette:finish").is_some(), !pen_seen);
            assert!(crate::scenario::handle_at("button:sketch.finish").is_some());
        }
    }

    #[test]
    fn another_tap_at_done_does_not_discard_the_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.pen_seen = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sketch = h.app.session.active_sketch;
        h.app.start("sketch.line");
        h.settle();
        let at = crate::scenario::handle_at("sketch_palette:done").unwrap();
        let before = crate::scenario::rect_of("sketch_palette:cancel").unwrap();
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        h.settle();
        let after = crate::scenario::rect_of("sketch_palette:cancel").unwrap();
        assert_eq!((before.left(), before.right()), (after.left(), after.right()), "Cancel keeps its place after Done");
        assert!(!after.contains(at), "Cancel must not replace the button just tapped");
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        h.settle();
        assert_eq!(h.app.session.active_sketch, sketch);
    }

    #[test]
    fn palette_has_a_finish_sketch_button_that_finishes_the_sketch() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let at = crate::scenario::handle_at("sketch_palette:finish").expect("the palette ends in Finish Sketch");
        let look = crate::scenario::rect_of("sketch_palette:look_at").expect("Look At | Slice stay");
        let slice = crate::scenario::rect_of("sketch_palette:slice").unwrap();
        let finish = crate::scenario::rect_of("sketch_palette:finish").unwrap();
        let cancel = crate::scenario::rect_of("sketch_palette:cancel").expect("Cancel Sketch beside it (#19961)");
        assert_eq!((cancel.left(), finish.right()), (look.left(), slice.right()), "Cancel {cancel:?} | Finish {finish:?} share the pair's inset");
        assert_eq!(finish.height(), Tokens::get().form_button_height);
        assert!(look.top() - finish.bottom() >= Tokens::get().space_6, "the footer rows remain distinct");
        assert!(crate::scenario::handle_at("button:sketch.finish").is_some(), "and so does the ribbon's Finish");
        h.call("ui.click", json!({"x":at.x,"y":at.y}));
        assert!(h.app.session.active_sketch.is_none());
    }

    #[test]
    fn palette_cancel_discards_the_sketch_like_sketch_cancel() {
        let features = |h: &crate::scenario::Harness| h.app.session.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let mut left = Vec::new();
        for panel in [true, false] {
            let mut h = crate::scenario::Harness::new();
            let before = features(&h);
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.line", json!({"points": [[0, 0], [30, 10]]})).unwrap();
            h.settle();
            if panel {
                let at = crate::scenario::handle_at("sketch_palette:cancel").expect("the palette has Cancel");
                h.call("ui.click", json!({"x":at.x,"y":at.y}));
            } else {
                h.app.run("sketch.cancel", json!({})).unwrap();
            }
            h.settle();
            assert!(h.app.session.active_sketch.is_none(), "panel {panel}: the sketch is left");
            assert_eq!(features(&h), before, "panel {panel}: the sketch is discarded");
            left.push(features(&h));
        }
        assert_eq!(left[0], left[1], "the panel's Cancel does what sketch.cancel does");
    }

    #[test]
    fn construction_shortcut_keeps_the_drawing_tool_and_commits_its_line_type() {
        for command in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center"] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            set_mode(&mut h.app, 0);
            h.step(&json!({"start":command})).unwrap();
            h.step(&json!({"key":"X"})).unwrap();
            assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some(command));
            assert_eq!(mode(&h.app), 1);
            h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
            h.step(&json!({"move":{"sketch":[20,10]}})).unwrap();
            let before = h.app.tool.clone().unwrap();
            let history = h.app.session.undo.len();
            // The toolbar takes the same start path, even while a dimension box has focus.
            h.app.start("sketch.construction");
            h.app.start("sketch.construction");
            let after = h.app.tool.as_ref().unwrap();
            assert_eq!(after.cmd, before.cmd);
            assert_eq!(after.pts, before.pts);
            assert_eq!(after.dims_stage, before.dims_stage);
            assert_eq!(after.dims.iter().map(|d| &d.value).collect::<Vec<_>>(), before.dims.iter().map(|d| &d.value).collect::<Vec<_>>());
            assert_eq!(h.app.session.undo.len(), history);
            h.step(&json!({"click":{"sketch":[20,10]}})).unwrap();
            let state = h.app.session.world_state().unwrap();
            let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            assert!(!sketch.curves.is_empty(), "{command}");
            assert!(sketch.curves.iter().all(|c| c.construction), "{command}");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(h.app.session.world_state().unwrap().sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.is_empty());
            set_mode(&mut h.app, 0);
        }
    }

    /// #37132: with the undo history full, a line drawn as construction, or as a centerline, is
    /// still one undo step.
    #[test]
    fn a_line_type_joins_the_drawn_lines_undo_step_with_a_full_history() {
        for m in [1, 2] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.fill_undo_history();
            set_mode(&mut h.app, m);
            let last = h.app.session.undo.last().unwrap().doc.clone();
            h.app.run("sketch.line", json!({"points":[[0,0],[20,10]],"infer":false})).unwrap();
            let curves = |h: &crate::scenario::Harness| h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().curves.clone();
            assert!(curves(&h).iter().any(|c| if m == 1 { c.construction } else { c.centerline }), "mode {m}: the line has its type");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(curves(&h).is_empty(), "mode {m}: one undo takes the line away");
            let under = &h.app.session.undo.last().unwrap().doc;
            assert!(std::sync::Arc::ptr_eq(under, &last), "mode {m}: the step under the line is the one made before it");
            set_mode(&mut h.app, 0);
        }
    }

    /// #15341: with Mirror while drawing on, what is drawn appears on the other side of the
    /// selected line too, in the drawing's own undo step. It is off by default, needs a line, and
    /// ends with that line.
    #[test]
    fn mirror_while_drawing_repeats_each_new_curve_across_the_selected_line() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let sketch = h.app.session.active_sketch.unwrap();
        let curves = |h: &crate::scenario::Harness| h.app.session.doc.sketch(sketch).unwrap().curves.len();
        h.app.run("sketch.line", json!({"points":[[0,-20],[0,40]],"ids":["ax"],"construction":true,"infer":false})).unwrap();
        toggle_drawing_mirror(&mut h.app);
        assert_eq!(drawing_mirror(&h.app), None, "no line is selected");
        h.app.session.selection = vec![Sel::SketchCurve { sketch: Some(sketch), id: "ax".into() }];
        toggle_drawing_mirror(&mut h.app);
        h.app.session.selection.clear();
        assert_eq!(drawing_mirror(&h.app).as_deref(), Some("ax"));
        h.fill_undo_history();
        h.app.run("sketch.line", json!({"points":[[5,0],[20,0]],"infer":false})).unwrap();
        assert_eq!(curves(&h), 3);
        h.app.run("sketch.line", json!({"points":[[20,0],[20,10]],"infer":false})).unwrap();
        assert_eq!(curves(&h), 5);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(curves(&h), 3, "one undo takes the line and its copy away");
        toggle_drawing_mirror(&mut h.app);
        h.app.run("sketch.line", json!({"points":[[5,20],[20,20]],"infer":false})).unwrap();
        assert_eq!(curves(&h), 4, "switched off");
        h.app.session.selection = vec![Sel::SketchCurve { sketch: Some(sketch), id: "ax".into() }];
        toggle_drawing_mirror(&mut h.app);
        h.app.run("sketch.delete", json!({"entities":["ax"]})).unwrap();
        assert_eq!(drawing_mirror(&h.app), None, "it ends with its line");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(drawing_mirror(&h.app), None, "and stays off when the line comes back");
    }

    /// #15341: Mirror while drawing is off in every sketch until someone turns it on: finishing the
    /// sketch ends it, and another design's sketch of the same number never has it.
    #[test]
    fn mirror_while_drawing_ends_with_its_sketch_and_stays_in_its_design() {
        let mut h = crate::scenario::Harness::new();
        let start = |h: &mut crate::scenario::Harness| {
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.session.active_sketch.unwrap()
        };
        let turn_on = |h: &mut crate::scenario::Harness| {
            h.app.session.selection = vec![Sel::Axis { name: "Y".into(), feature: None }];
            toggle_drawing_mirror(&mut h.app);
            h.app.session.selection.clear();
            assert_eq!(drawing_mirror(&h.app).as_deref(), Some("y"));
        };
        let line = json!({"points":[[5,0],[20,0]],"infer":false});
        // Not the axis, which the sketch keeps as a construction line once it is mirrored about.
        let curves =
            |h: &crate::scenario::Harness, sketch| h.app.session.doc.sketch(sketch).unwrap().curves.iter().filter(|c| !c.construction).count();
        let first = start(&mut h);
        turn_on(&mut h);
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.edit", json!({"sketch":first})).unwrap();
        assert_eq!(drawing_mirror(&h.app), None, "off when the sketch is edited again");
        h.app.run("sketch.line", line.clone()).unwrap();
        assert_eq!(curves(&h, first), 1);
        // What a script draws in another sketch leaves this one as it is.
        h.app.run("sketch.finish", json!({})).unwrap();
        let second = start(&mut h);
        turn_on(&mut h);
        h.app.run("sketch.line", json!({"points":[[5,0],[20,0]],"infer":false,"sketch":first})).unwrap();
        assert_eq!((curves(&h, first), curves(&h, second)), (2, 0));
        h.app.run("sketch.line", json!({"points":[[5,0],[20,0]],"infer":false,"sketch":second})).unwrap();
        assert_eq!(curves(&h, second), 2, "named, the sketch being edited is mirrored as before");
        // Another design, with a sketch of the same number.
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.edit", json!({"sketch":first})).unwrap();
        turn_on(&mut h);
        crate::documents::new_tab(&mut h.app);
        assert_eq!(start(&mut h), first, "sketch numbers start again in each design");
        assert_eq!(drawing_mirror(&h.app), None, "it stays in its own design");
        h.app.run("sketch.line", line).unwrap();
        assert_eq!(curves(&h, first), 1);
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.active_sketch, Some(first));
        assert_eq!(drawing_mirror(&h.app), None, "and has ended there too");
    }

    #[test]
    fn reference_curve_commands_keep_the_drawing_line_type_policy() {
        solidcraft_engine_app::install();
        for id in [
            "sketch.project",
            "sketch.intersect",
            "sketch.include_3d",
            "sketch.project_to_surface",
            "sketch.intersection_curve",
            "sketch.spun_profile",
            "sketch.isoparametric_curve",
            "sketch.fit_curves_to_section",
        ] {
            assert!(takes_drawing_line_type(id), "{id}");
        }
        assert!(!takes_drawing_line_type("surface.trim"));
    }

    /// Project gives the curves it makes the drawing line type, as drawing does (#9945): its
    /// reply lists them per link, not as `curves`. A projected line becomes construction,
    /// centerline or infinite; a projected circle, which cannot be either of the last two, becomes
    /// construction; normal leaves both as they are. One undo takes the projection away whole.
    #[test]
    fn project_gives_its_curves_the_drawing_line_type() {
        let flags = |c: &solidcraft_engine::sketch::Curve| (c.construction, c.centerline, c.infinite);
        for (m, line, circle) in [
            (0, (false, false, false), (false, false, false)),
            (1, (true, false, false), (true, false, false)),
            (2, (false, true, false), (true, false, false)),
            // An infinite line is construction too, as when it is drawn.
            (3, (true, false, true), (true, false, false)),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]})).unwrap();
            h.app.run("sketch.circle.center", json!({"center":[40,0],"radius":5})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            set_mode(&mut h.app, m);
            let history = h.app.session.undo.len();
            let r = h.app.run("sketch.project", json!({"refs":[{"sketch":1,"curve":"l1"},{"sketch":1,"curve":"c1"}]})).unwrap();
            assert_eq!(r["links"].as_array().map(Vec::len), Some(2), "mode {m}: {r}");
            let state = crate::open_meshing::session_world(&h.app.session);
            let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
            let kind = |line: bool| {
                sketch
                    .curves
                    .iter()
                    .find(|c| matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { .. }) == line)
                    .map(flags)
                    .unwrap_or_else(|| panic!("mode {m}: a projected {}", if line { "line" } else { "circle" }))
            };
            assert_eq!(kind(true), line, "mode {m}: the line");
            assert_eq!(kind(false), circle, "mode {m}: the circle");
            assert_eq!(h.app.session.undo.len(), history + 1, "mode {m}: one undo step");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(
                crate::open_meshing::session_world(&h.app.session).sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.is_empty(),
                "mode {m}"
            );
            set_mode(&mut h.app, 0);
        }
    }

    #[test]
    fn palette_footer_and_scrolled_lower_option_remain_reachable_at_scale_and_resize() {
        for (scale, height) in [(1.0, 900.0), (2.0, 900.0), (2.0, 720.0)] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":1})).unwrap();
            h.call("ui.resize", json!({"width":1400,"height":height}));
            h.call("ui.prefs", json!({"ui_scale":scale}));
            h.settle();
            // Below the navigator the column is shorter: scroll the fold out from under the pinned
            // footer first, as a person would.
            for _ in 0..8 {
                let fold = crate::scenario::handle_at("sketch_palette:options_fold").unwrap();
                let footer_top = crate::scenario::rect_of("sketch_palette:finish").unwrap().top();
                if fold.y < footer_top - 4.0 {
                    break;
                }
                h.call("ui.scroll", json!({"x":fold.x,"y":fold.y.min(footer_top - 20.0),"delta":-120}));
                settle_scroll(&mut h);
            }
            assert!(!h.ctx.input(|input| input.is_scrolling()), "scale{scale} height{height}: the options area is still scrolling");
            let at = crate::scenario::handle_at("sketch_palette:options_fold").unwrap();
            assert!(
                at.y < crate::scenario::rect_of("sketch_palette:finish").unwrap().top(),
                "scale{scale} height{height}: the fold scrolls into view"
            );
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            let baseline = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            let vp = h.app.viewport.rect.unwrap();
            let footer = crate::scenario::rect_of("sketch_palette:look_at").unwrap();
            assert!(vp.contains_rect(footer), "scale{scale} height{height}: {footer:?} outside {vp:?}");
            let options = crate::scenario::rect_of("sketch_palette:options").unwrap();
            assert!(vp.contains_rect(options));
            h.call("ui.scroll", json!({"x":options.center().x,"y":options.center().y,"delta":-1000}));
            settle_scroll(&mut h);
            assert!(!h.ctx.input(|input| input.is_scrolling()), "scale{scale} height{height}: the options area is still scrolling");
            assert_eq!(h.app.session.doc.to_json(), baseline);
            assert_eq!(h.app.session.undo.len(), undo);
            let [x, y] = h.widget("3D Sketch").unwrap();
            assert!(options.contains(egui::pos2(x as f32, y as f32)), "lower option must be visible after scrolling");
            h.call("ui.click", json!({"x":x,"y":y}));
            h.settle();
            assert!(h.app.session.world_state().unwrap().sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.view.three_d);
            assert_eq!(h.app.session.undo.len(), undo + 1);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), baseline);
            h.settle();
            let at = crate::scenario::handle_at("sketch_palette:finish").unwrap();
            h.call("ui.click", json!({"x":at.x,"y":at.y}));
            h.settle();
            assert!(h.app.session.active_sketch.is_none(), "Finish Sketch must work at scale{scale} height{height}");
            assert_eq!(h.app.session.doc.to_json(), baseline);
        }
    }

    /// The pane is placed from the viewport's right edge. At a fractional display scale (Windows
    /// at 125 %) it hopped a physical pixel back and forth on every repaint the pointer caused,
    /// most visibly docked against the window's edge (#9457).
    #[test]
    fn pane_stays_still_while_the_pointer_moves_at_fractional_scale() {
        for layout in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            for (scale, width, height) in [(1.0, 1600.0, 1000.0), (1.25, 1536.0, 921.6), (1.25, 1522.4, 904.8), (1.5, 1280.0, 800.0)] {
                let mut h = crate::scenario::Harness::new();
                h.app.ui.layout = layout;
                h.call("ui.resize", json!({"width":width,"height":height}));
                h.call("ui.prefs", json!({"ui_scale":scale}));
                h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
                h.app.run("sketch.line", json!({"points":[[0,0],[30,0],[30,20]],"closed":false})).unwrap();
                h.app.start("sketch.line");
                h.settle();
                let mut seen = Vec::new();
                for i in 0..8 {
                    h.app.synthetic.push(egui::Event::PointerMoved(egui::pos2(400.0 + i as f32 * 7.3, 400.0 + i as f32 * 3.1)));
                    h.frame();
                    let pane = h.app.viewport.palette_rect.expect("the pane is shown while sketching");
                    seen.push((pane, crate::scenario::rect_of("sketch_palette:finish")));
                }
                assert!(seen.windows(2).all(|w| w[0] == w[1]), "{layout:?} at scale {scale}, {width}x{height}: the pane moved: {seen:?}");
            }
        }
    }

    #[test]
    fn linetype_buttons_follow_the_selection_and_fall_back_to_the_mode() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let curve = |r: Value| r["curves"][0].as_str().unwrap().to_string();
        let normal = curve(h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false,"connect":false})).unwrap());
        let cons = curve(h.app.run("sketch.line", json!({"points":[[0,10],[20,10]],"infer":false,"connect":false})).unwrap());
        let center = curve(h.app.run("sketch.line", json!({"points":[[0,20],[20,20]],"infer":false,"connect":false})).unwrap());
        h.app.run("sketch.construction", json!({"curves":[cons],"value":true})).unwrap();
        h.app.run("sketch.centerline", json!({"curves":[center],"value":true})).unwrap();
        // Which of Normal, Construction, Centerline and Infinite the palette shows pressed.
        let pressed = |h: &mut crate::scenario::Harness, ids: &[&String]| {
            h.app.session.selection = ids.iter().map(|id| Sel::SketchCurve { id: (*id).clone(), sketch: None }).collect();
            h.settle();
            let tree = h.output.accesskit_update.as_ref().unwrap();
            ["normal", "construction", "centerline", "infinite"]
                .map(|label| tree.nodes.iter().any(|(_, n)| n.label() == Some(label) && n.toggled() == Some(egui::accesskit::Toggled::True)))
        };
        assert_eq!(pressed(&mut h, &[&normal]), [true, false, false, false]);
        assert_eq!(pressed(&mut h, &[&cons]), [false, true, false, false]);
        assert_eq!(pressed(&mut h, &[&center]), [false, false, true, false]);
        // A mixed selection shows each of its line types.
        assert_eq!(pressed(&mut h, &[&normal, &center]), [true, false, true, false]);
        // Nothing selected: the drawing mode.
        assert_eq!(pressed(&mut h, &[]), [true, false, false, false]);
        set_mode(&mut h.app, 1);
        assert_eq!(pressed(&mut h, &[]), [false, true, false, false]);
        set_mode(&mut h.app, 3);
        assert_eq!(pressed(&mut h, &[]), [false, false, false, true]);
        set_mode(&mut h.app, 1);
        // A selection overrides the mode until it is cleared.
        assert_eq!(pressed(&mut h, &[&normal]), [true, false, false, false]);
        assert_eq!(pressed(&mut h, &[]), [false, true, false, false]);
        // The line types are also named in words under the icons.
        assert!(crate::scenario::rect_of("dialog:caption:Line Type").is_some_and(|r| r.height() > 0.0));
    }

    #[test]
    fn look_at_is_one_label_and_an_icon_button_that_animates_the_camera() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        // Point the camera somewhere clearly not looking straight down the sketch plane, so the
        // click's effect is unambiguous regardless of where `sketch.create` happened to leave
        // it. `Harness::call` settles any camera animation to completion before it returns, so
        // checking `cam_anim` right after the click (as an earlier version of this test did)
        // never sees it: the animation is always finished and cleared by then. Check where the
        // camera actually ended up instead.
        h.app.cam.yaw = 1.0;
        h.app.cam.pitch = 0.2;
        h.settle();
        // The row's own label is the only place the words "Look At" are drawn; the control
        // next to it is an icon button with no visible text of its own.
        assert!(h.widget("Look At").is_some(), "the row label must still be reachable by name");
        let at = crate::scenario::handle_at("sketch_palette:look_at").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        let (yaw, pitch) = (h.app.cam.yaw, h.app.cam.pitch);
        assert!((pitch - std::f64::consts::FRAC_PI_2).abs() < 0.01, "must look straight down the XY sketch plane: pitch={pitch}");
        assert!(yaw.abs() < 0.01, "must align with the sketch's own x axis: yaw={yaw}");
    }

    #[test]
    fn a_gap_between_ends_held_past_each_other_is_marked_open() {
        use egui::epaint::Shape;
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        // A half disc of radius 10: the arc over the top, a U of lines under it. The arc's left end
        // is 0.002 mm above the horizontal, the left line's top end 0.002 mm below it.
        let left = -(100.0_f64 - 0.002_f64.det_powi(2)).sqrt();
        h.app.run("sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[left,0.002]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[left,-0.002],[left,-10],[10,-10],[10,0]],"infer":false,"connect":false})).unwrap();
        h.app.run("sketch.constraint.coincident", json!({"a":"l3.end","b":"a1.start"})).unwrap();
        // Each end held on the other curve, where only its line or circle runs.
        h.app.run("sketch.constraint.coincident", json!({"a":"l1.start","b":"a1"})).unwrap();
        h.app.run("sketch.constraint.coincident", json!({"a":"a1.end","b":"l1"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.settle();
        let sketch = h.app.run("sketch.inspect", json!({})).unwrap();
        assert!(sketch["profiles"].as_array().is_some_and(Vec::is_empty), "the gap keeps the half disc open");
        let ends = h.app.run("sketch.loose_ends", json!({})).unwrap();
        let open: Vec<&str> = ends["open"].as_array().unwrap().iter().filter_map(|e| e["point"].as_str()).collect();
        assert_eq!(open, ["a1.end", "l1.start"], "{ends}");
        assert!(h.widget("Open 2").is_some(), "the status counts both ends of the gap");
        // The ring at the gap: as before this fix, and nothing painted over it.
        let at = h.call("ui.at", json!({"sketch":[left, 0.0]}));
        let xy = |i: usize| at["result"][i].as_f64().unwrap_or_else(|| panic!("ui.at: {at}")) as f32;
        let gap = egui::pos2(xy(0), xy(1));
        let warning = solidcraft_theme::Tokens::view().warning;
        let mut shapes: Vec<Shape> = Vec::new();
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |s| shapes.push(s.clone()));
        }
        let ring = |s: &Shape| matches!(s, Shape::Circle(c) if c.center.distance(gap) < 1.0 && c.radius == 7.0 && c.fill == egui::Color32::TRANSPARENT && c.stroke.width == 1.8 && c.stroke.color == warning);
        let rings: Vec<usize> = shapes.iter().enumerate().filter(|(_, s)| ring(s)).map(|(i, _)| i).collect();
        assert_eq!(rings.len(), 2, "one ring at each end of the gap, at {gap:?}");
        let area = egui::Rect::from_center_size(gap, egui::vec2(14.0, 14.0));
        let first = rings[0];
        let over: Vec<&Shape> = shapes.iter().skip(first + 1).filter(|s| !ring(s) && s.visual_bounding_rect().intersects(area)).collect();
        assert!(over.is_empty(), "nothing is painted over the ring: {over:?}");
    }

    #[test]
    fn status_counts_loose_ends_and_tie_closes_the_untied_ones() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        // A square of separate lines (closed by position only) and one lone line (two open ends).
        let c = [[0, 0], [10, 0], [10, 10], [0, 10]];
        for i in 0..4 {
            h.app.run("sketch.line", json!({"points": [c[i], c[(i + 1) % 4]], "infer": false, "connect": false})).unwrap();
        }
        h.app.run("sketch.line", json!({"points": [[20, 0], [30, 5]], "infer": false, "connect": false})).unwrap();
        h.settle();
        assert!(h.widget("Open 2").is_some(), "the status counts the open ends");
        assert!(h.widget("Untied 4").is_some(), "the status counts the untied ends");
        assert!(h.widget("Tie").is_some(), "the Tie button shows its label, not its catalog key");
        let at = crate::scenario::handle_at("sketch_palette:tie_ends").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        assert!(h.widget("Untied 4").is_none(), "Tie constrains every untied end");
        assert!(h.widget("Open 2").is_some(), "open ends have nothing to tie to");
        let r = h.app.run("sketch.loose_ends", json!({})).unwrap();
        assert!(r["untied"].as_array().is_some_and(Vec::is_empty), "{r}");
    }

    #[test]
    fn options_disclosure_triangle_folds_and_unfolds_the_section() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        assert!(h.widget("Sketch Grid").is_none(), "More is collapsed by default");
        let at = crate::scenario::handle_at("sketch_palette:options_fold").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        assert!(h.widget("Sketch Grid").is_some(), "the triangle must unfold More");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        assert!(h.widget("Sketch Grid").is_none(), "the triangle must collapse More again");
    }

    #[test]
    fn toggle_row_label_and_checkbox_both_flip_the_option() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let active = h.app.session.active_sketch.unwrap();
        let slice_on = |h: &mut crate::scenario::Harness| h.app.session.world_state().unwrap().sketch(active).unwrap().sketch.view.slice;
        assert!(!slice_on(&mut h));
        // Clicking the row's label (not just the checkbox) toggles the option, same as before
        // the checkbox and the label became separate widgets in their own column.
        let [x, y] = h.widget("Slice").unwrap();
        h.call("ui.click", json!({"x": x, "y": y}));
        h.settle();
        assert!(slice_on(&mut h), "clicking the \"Slice\" label must toggle it on");
    }

    /// The modes the Feature Options row draws pressed, in family order.
    fn pressed_modes(h: &crate::scenario::Harness, family: &crate::sketch_families::Family) -> Vec<&'static str> {
        let tree = h.output.accesskit_update.as_ref().unwrap();
        family
            .commands
            .iter()
            .copied()
            .filter(|id| {
                let label = solidcraft_engine_app::find_command(id).unwrap().label;
                tree.nodes.iter().any(|(_, n)| n.label() == Some(label) && n.toggled() == Some(egui::accesskit::Toggled::True))
            })
            .collect()
    }

    #[test]
    fn feature_options_show_every_mode_of_the_running_tool_and_switch_between_them() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.start("sketch.circle.center");
        h.settle();
        let circle = crate::sketch_families::family("sketch.circle.center").unwrap();
        assert_eq!(circle.commands.len(), 5, "the Circle family is the five circle modes");
        for id in circle.commands {
            assert!(crate::scenario::handle_at(&format!("sketch_palette:feature:{id}")).is_some(), "{id} needs a mode button");
        }
        assert!(h.widget("Circle").is_some(), "the row names the family");
        assert_eq!(pressed_modes(&h, circle), ["sketch.circle.center"]);
        let at = crate::scenario::handle_at("sketch_palette:feature:sketch.circle.three_tangent").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("sketch.circle.three_tangent"));
        assert_eq!(pressed_modes(&h, circle), ["sketch.circle.three_tangent"]);
        // Another family replaces the row with its own modes.
        h.app.start("sketch.rectangle.two_point");
        h.settle();
        let rect = crate::sketch_families::family("sketch.rectangle.two_point").unwrap();
        assert_eq!(rect.commands.len(), 5);
        assert_eq!(pressed_modes(&h, rect), ["sketch.rectangle.two_point"]);
        assert!(crate::scenario::handle_at("sketch_palette:feature:sketch.circle.center").is_none(), "only the running family is shown");
    }

    /// The control point splines of the sketch being edited: their point counts, degrees and
    /// whether they are closed.
    fn control_splines(h: &crate::scenario::Harness) -> Vec<(usize, u8, bool)> {
        let state = h.app.session.model.state();
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        sketch
            .curves
            .iter()
            .filter_map(|c| match &c.kind {
                solidcraft_engine::sketch::CurveKind::Spline { pts, control: true, degree, periodic, .. } => Some((pts.len(), *degree, *periodic)),
                _ => None,
            })
            .collect()
    }

    /// Blend Curve's Feature Options has the shared continuity picker, Tangent (G1) to Smooth
    /// curvature change (G4), Tangent by default and not sent; the level chosen there is the
    /// curve's `continuity` and stays for the next blend curve.
    #[test]
    fn blend_curve_draws_at_the_continuity_in_feature_options() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[60,0]],"ids":["base"]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,30],[60,30]],"ids":["keep"]})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
        h.app.start("sketch.line");
        h.settle();
        assert!(h.widget("Continuity").is_none(), "only Blend Curve has a Continuity row");
        h.app.start("sketch.blend_curve");
        h.settle();
        assert!(h.widget("Continuity").is_some(), "Feature Options has a Continuity row");
        assert_eq!(h.app.ui.blend_curve_continuity, 1, "Tangent (G1), the command's default");
        assert_eq!(blend_curve_levels().labels().first(), Some(&"Tangent (G1)"), "solidcore's levels, the default kernel");
        assert_eq!(blend_curve_levels().labels().last(), Some(&"Smooth curvature change (G4)"));
        h.step(&json!({"click": {"handle": "dialog:Continuity"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Continuity:Curvature change (G3)"}})).unwrap();
        h.settle();
        assert_eq!(h.app.ui.blend_curve_continuity, 3);
        let sid = h.app.session.active_sketch.unwrap();
        let before = h.app.session.model.state().sketch(sid).unwrap().sketch.curves.len();
        for at in [[60, 0, 0], [60, 30, 0]] {
            h.step(&json!({"move":{"world":at}})).unwrap();
            h.step(&json!({"click":{"world":at}})).unwrap();
        }
        let state = h.app.session.model.state();
        let curves = &state.sketch(sid).unwrap().sketch.curves;
        assert_eq!(curves.len(), before + 1, "{:?}", h.app.status);
        // A G3 blend is the degree 7 Bezier (G1 the cubic).
        let degree = curves.iter().find_map(|c| match &c.kind {
            solidcraft_engine::sketch::CurveKind::Spline { degree, .. } => Some(*degree),
            _ => None,
        });
        assert_eq!(degree, Some(7), "{curves:?}");
        assert_eq!(h.app.ui.blend_curve_continuity, 3, "kept for the next blend curve");
    }

    /// A straight slot tool's Feature Options say how its round ends meet its sides, Tangent (G1) by
    /// default, and with Curvature (G2) how long the lead-ins are; the slot is drawn that way and both
    /// stay for the next one. A slot along an arc has neither row.
    #[test]
    fn a_straight_slot_draws_the_ends_in_feature_options() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[-10,-30],[70,30]],"ids":["base"]})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
        h.app.start("sketch.slot.arc_center");
        h.settle();
        assert!(h.widget("Continuity").is_none(), "curved sides");
        h.app.start("sketch.slot.center_to_center");
        h.settle();
        assert!(h.widget("Continuity").is_some() && h.widget("Lead-in").is_none(), "plain round ends have no lead-in");
        h.step(&json!({"click": {"handle": "dialog:Continuity"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Continuity:Curvature (G2)"}})).unwrap();
        h.settle();
        assert!(h.widget("Lead-in").is_some());
        assert_eq!((h.app.ui.slot_continuity, h.app.ui.slot_lead_in.as_str()), (2, "1"));
        h.app.ui.slot_lead_in = "0.5".into();
        h.settle();
        for at in [[0, 0, 0], [60, 0, 0], [30, 10, 0]] {
            h.step(&json!({"move":{"world":at}})).unwrap();
            h.step(&json!({"click":{"world":at}})).unwrap();
        }
        let state = h.app.session.model.state();
        let sketch = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let leads: Vec<_> = sketch.curves.iter().filter_map(|c| c.kind.circle_lead_in()).collect();
        assert_eq!(leads.len(), 4, "{:?}", h.app.status);
        for lead in &leads {
            assert!((lead.shape.reach() - 1.455).abs() < 1e-9, "1 + 0.91 x 0.5");
        }
        assert_eq!((h.app.ui.slot_continuity, h.app.ui.slot_lead_in.as_str()), (2, "0.5"), "kept for the next slot");
    }

    /// #29333: in Construction mode, Offset and Blend Curve make construction curves, in the
    /// command's own undo step; in Normal mode they make normal ones. Centerline mode leaves them
    /// alone: it is a line type for lines drawn.
    #[test]
    fn offset_and_blend_curve_follow_construction_mode() {
        for (mode_now, construction) in [(1, true), (0, false), (2, false)] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.app.run("sketch.line", json!({"points":[[0,0],[60,0]],"ids":["base"]})).unwrap();
            h.app.run("sketch.line", json!({"points":[[0,30],[60,30]],"ids":["keep"]})).unwrap();
            set_mode(&mut h.app, mode_now);
            let sid = h.app.session.active_sketch.unwrap();
            for (command, params) in [
                ("sketch.offset", json!({"curves":["base"],"distance":5,"chain":false})),
                ("sketch.blend_curve", json!({"a":"base.end","b":"keep.end"})),
            ] {
                let history = h.app.session.undo.len();
                let made = h.app.run(command, params).unwrap()["curves"].clone();
                let made: Vec<String> = made.as_array().unwrap().iter().filter_map(|c| c.as_str().map(str::to_string)).collect();
                assert!(!made.is_empty(), "{command}");
                let state = h.app.session.model.state();
                let sketch = &state.sketch(sid).unwrap().sketch;
                for id in &made {
                    let curve = &sketch.curves[sketch.curve_index(id).unwrap()];
                    assert_eq!(curve.construction, construction, "mode {mode_now}, {command}: {id}");
                    assert!(!curve.centerline, "mode {mode_now}, {command}: {id}");
                }
                assert_eq!(h.app.session.undo.len(), history + 1, "mode {mode_now}, {command}: one undo step");
            }
            set_mode(&mut h.app, 0);
        }
    }

    /// #12323: while Control Point Spline runs, Feature Options has a Degree row. The tool draws
    /// the cubic until a degree is set there; the canvas takes every click as before (no box sits
    /// on it); a degree set mid-spline changes the spline being drawn and stays for the next one;
    /// text that is no degree keeps the last degree.
    #[test]
    fn control_point_spline_draws_at_the_degree_in_feature_options() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.start("sketch.spline.control_point");
        h.settle();
        assert!(h.widget("Degree").is_some(), "Feature Options has a Degree row");
        assert_eq!(h.app.tool.as_ref().map(|t| t.spline_degree), Some(3), "the cubic by default");
        for other in ["sketch.spline.fit_point", "sketch.spline.control_point_5"] {
            h.app.start(other);
            h.settle();
            assert!(h.widget("Degree").is_none(), "{other} has no Degree row");
        }
        h.app.start("sketch.spline.control_point");
        h.settle();
        // The canvas places a point anywhere, also just left of and below the first one.
        h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
        h.step(&json!({"click": {"sketch": [-4, -3]}})).unwrap();
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(2));
        h.step(&json!({"key": "Backspace"})).unwrap();
        // Three steps up the Degree row's arrows: 6.
        for _ in 0..3 {
            h.step(&json!({"click": {"handle": "dialog:Degree up"}})).unwrap();
        }
        h.settle();
        assert_eq!(h.app.ui.spline_degree, "6");
        assert_eq!(h.app.tool.as_ref().map(|t| (t.spline_degree, t.pts.len())), Some((6, 1)), "the degree changes, the points stay");
        for x in [10, 20, 30, 40, 50, 60] {
            h.step(&json!({"click": {"sketch": [x, (x / 10 % 2) * 10]}})).unwrap();
        }
        h.step(&json!({"click": {"sketch": [60, 0]}, "button": "right"})).unwrap();
        h.settle();
        assert_eq!(control_splines(&h), [(7, 6, false)], "one control point spline, seven points at degree 6");
        // The next spline starts at 6 too; 12 is no degree and keeps 6.
        h.app.start("sketch.spline.control_point");
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| t.spline_degree), Some(6));
        let up = crate::scenario::handle_at("dialog:Degree up").expect("the Degree row's arrows");
        h.call("ui.click", json!({"x": up.x - 30.0, "y": up.y + 4.0}));
        h.settle();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "12"})).unwrap();
        h.settle();
        assert_eq!(h.app.ui.spline_degree, "12", "the typing reaches the row");
        assert_eq!(h.app.tool.as_ref().map(|t| t.spline_degree), Some(6));
        // A restarted tool starts at the last degree too, not at the cubic.
        h.app.start("sketch.spline.control_point");
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| t.spline_degree), Some(6), "12 is no degree: the restarted tool keeps 6");
        let up = crate::scenario::handle_at("dialog:Degree up").expect("the Degree row's arrows");
        h.call("ui.click", json!({"x": up.x - 30.0, "y": up.y + 4.0}));
        h.settle();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "7"})).unwrap();
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| t.spline_degree), Some(7));
    }

    /// #12323: a click on the first point closes a Control Point Spline at the row's degree once
    /// it has degree + 1 points; at degree 2, which a closed control spline cannot have, it does
    /// not close.
    #[test]
    fn control_point_spline_closes_at_the_degree_in_feature_options() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.ui.spline_degree = "6".into();
        h.app.start("sketch.spline.control_point");
        h.settle();
        let ring: Vec<[f64; 2]> = (0..7)
            .map(|i| {
                let a = f64::from(i) * std::f64::consts::TAU / 7.0;
                [(15.0 * a.det_cos()).round(), (15.0 * a.det_sin()).round()]
            })
            .collect();
        for p in &ring {
            h.step(&json!({"click": {"sketch": p}})).unwrap();
        }
        h.step(&json!({"click": {"sketch": ring[0]}})).unwrap();
        h.settle();
        assert_eq!(control_splines(&h), [(7, 6, true)], "closed at degree 6 over seven points");
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(0), "the tool is ready for the next spline");

        h.app.ui.spline_degree = "2".into();
        h.app.start("sketch.spline.control_point");
        h.settle();
        let square = [[25.0, -8.0], [40.0, -8.0], [40.0, 8.0], [25.0, 8.0]];
        for p in &square {
            h.step(&json!({"click": {"sketch": p}})).unwrap();
        }
        h.step(&json!({"click": {"sketch": square[0]}})).unwrap();
        h.settle();
        // At degree 3 this click closes the spline and empties the tool; at degree 2 it closes
        // nothing: it places a fifth point.
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(5), "at degree 2 the click closes nothing");
        assert_eq!(control_splines(&h), [(7, 6, true)], "no closed degree-2 spline");
        // The same four clicks and the click on the first point close the cubic.
        h.app.ui.spline_degree = "3".into();
        h.app.start("sketch.spline.control_point");
        h.settle();
        let square = square.map(|[x, y]| [-x, y]);
        for p in square.iter().chain([&square[0]]) {
            h.step(&json!({"click": {"sketch": p}})).unwrap();
        }
        h.settle();
        assert_eq!(control_splines(&h), [(7, 6, true), (4, 3, true)], "the same clicks close the cubic");
    }

    #[test]
    fn switching_mode_mid_draw_restarts_the_tool_and_leaves_the_design_alone() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.start("sketch.rectangle.three_point");
        h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
        h.settle();
        assert_eq!(h.app.tool.as_ref().map(|t| t.pts.len()), Some(1), "one corner is placed");
        let baseline = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let at = crate::scenario::handle_at("sketch_palette:feature:sketch.rectangle.two_point").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        let tool = h.app.tool.as_ref().unwrap();
        assert_eq!(tool.cmd, "sketch.rectangle.two_point");
        assert!(tool.pts.is_empty(), "the half-drawn rectangle is dropped, not carried into the new mode");
        assert_eq!(h.app.session.doc.to_json(), baseline, "switching modes never changes the design");
        assert_eq!(h.app.session.undo.len(), undo, "switching modes adds no undo step");
    }

    #[test]
    fn feature_options_stay_hidden_without_a_tool_that_has_other_modes() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        assert!(crate::scenario::rect_of("sketch_palette:feature_options").is_none(), "no creation tool, no section");
        // Ellipse has no siblings to switch to, so a section would hold one inert button.
        h.app.start("sketch.ellipse");
        h.settle();
        assert!(crate::sketch_families::family("sketch.ellipse").is_none());
        assert!(crate::scenario::rect_of("sketch_palette:feature_options").is_none(), "a tool outside a family shows no section");
        h.app.start("sketch.arc.three_point");
        h.settle();
        assert!(crate::scenario::rect_of("sketch_palette:feature_options").is_some(), "a family with siblings shows the section");
        // Finishing the tool takes the section away again.
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        assert!(h.app.tool.is_none());
        assert!(crate::scenario::rect_of("sketch_palette:feature_options").is_none());
    }

    #[test]
    fn feature_options_disclosure_triangle_folds_and_unfolds_the_section() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.start("sketch.slot.center_to_center");
        h.settle();
        let button = "sketch_palette:feature:sketch.slot.arc_center";
        assert!(crate::scenario::handle_at(button).is_some());
        let at = crate::scenario::handle_at("sketch_palette:feature_fold").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        assert!(crate::scenario::handle_at(button).is_none(), "the triangle must fold the section");
        assert!(h.widget("Constraints").is_some(), "folding Feature Options leaves primary options visible");
        let at = crate::scenario::handle_at("sketch_palette:feature_fold").unwrap();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.settle();
        assert!(crate::scenario::handle_at(button).is_some(), "the triangle must unfold it again");
    }

    #[test]
    fn dof_readout() {
        assert_eq!(dof_text(0, true, true), "Fully constrained");
        assert_eq!(dof_text(1, true, true), "1 degree of freedom");
        assert_eq!(dof_text(4, true, true), "4 degrees of freedom");
        assert_eq!(dof_text(4, false, true), "Constraints conflict");
        assert_eq!(dof_text(0, true, false), "No geometry yet");
    }

    #[test]
    fn fully_constrained_sketch_styles_finish_button_and_status_text() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let rectangle = h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.settle();
        assert!(h.widget("Fully constrained").is_none());

        h.app.run("sketch.constraint.fix", json!({"entities": rectangle["curves"]})).unwrap();
        h.settle();
        assert!(h.widget("Fully constrained").is_some(), "fully constrained status text is present");
        assert!(crate::scenario::handle_at("sketch_palette:finish").is_some(), "finish sketch button is present");
    }

    /// #2906: a new sketch has no degree of freedom (only the fixed origin), which is not
    /// "Fully constrained"; the palette says there is no geometry until a curve is drawn.
    #[test]
    fn an_empty_sketch_is_not_reported_fully_constrained() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let line = |h: &crate::scenario::Harness| {
            let st = h.app.session.world_state().unwrap();
            let ss = h.app.session.active_sketch.and_then(|s| st.sketch(s)).unwrap();
            dof_text(ss.report.dof, ss.report.ok(), has_geometry(&ss.sketch))
        };
        assert_eq!(line(&h), "No geometry yet");
        assert!(h.widget("No geometry yet").is_some(), "the kit header shows the empty-sketch status");
        assert!(h.widget("Fully constrained").is_none());
        assert_eq!(crate::scenario::count_of("sketch_palette:constrained_fraction"), Some(0.0));
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,5]})).unwrap();
        h.settle();
        assert_ne!(line(&h), "No geometry yet", "a drawn rectangle is geometry");
    }

    /// A new sketch on a face holds only the face's projected outline, which is fixed: it says
    /// there is no geometry yet rather than "Fully constrained", until a curve is drawn.
    #[test]
    fn a_new_sketch_on_a_face_is_not_reported_fully_constrained() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("sketch.create", json!({"plane": {"face": [20, 15, 20]}})).unwrap();
        h.settle();
        let line = |h: &crate::scenario::Harness| {
            let st = h.app.session.world_state().unwrap();
            let ss = h.app.session.active_sketch.and_then(|s| st.sketch(s)).unwrap();
            assert!(ss.sketch.curves.iter().any(|c| c.link.is_some()), "the face outline is projected");
            dof_text(ss.report.dof, ss.report.ok(), has_geometry(&ss.sketch))
        };
        assert_eq!(line(&h), "No geometry yet");
        h.app.run("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[15,10]})).unwrap();
        h.settle();
        assert_ne!(line(&h), "No geometry yet", "a drawn rectangle is geometry");
    }

    /// One Esc cancels the tool and keeps the sketch open; with "Double Esc finishes the sketch"
    /// on, two quick presses finish it (the sketch is kept and listed in the timeline), also when
    /// the first press cancelled a tool.
    #[test]
    fn escape_cancels_then_a_quick_second_escape_finishes_the_sketch() {
        let apart = |h: &mut crate::scenario::Harness| h.frames(60);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.escape_twice_finishes_sketch = true;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.settle();
        h.step(&json!({"start":"sketch.line"})).unwrap();
        assert!(h.app.tool.is_some());
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.tool.is_none(), "one Esc puts the tool down");
        apart(&mut h);
        h.step(&json!({"key":"Escape"})).unwrap();
        apart(&mut h);
        assert!(h.app.session.active_sketch.is_some(), "single presses keep the sketch open");

        // A quick double press finishes and keeps the sketch.
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        assert!(h.app.session.active_sketch.is_none(), "a double Esc finishes the sketch");
        assert_eq!(h.app.ui.tab, "MODEL");
        assert!(crate::scenario::handle_at("timeline:Sketch1").is_some(), "the sketch is kept");
        let sketch = h.app.session.execute("sketch.inspect", &json!({"sketch": 1})).unwrap();
        assert_eq!(sketch["curves"].as_array().map(Vec::len), Some(4), "{sketch}");

        // With a tool active: the first press cancels it, the second finishes.
        h.step(&json!({"click": {"handle": "timeline:Sketch1"}, "double": true})).unwrap();
        h.settle();
        assert!(h.app.session.active_sketch.is_some());
        apart(&mut h);
        h.step(&json!({"start":"sketch.circle.center"})).unwrap();
        assert!(h.app.tool.is_some());
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        assert!(h.app.tool.is_none() && h.app.session.active_sketch.is_none());
        assert!(crate::scenario::handle_at("timeline:Sketch1").is_some());
        // Outside a sketch a double Esc only clears, as before.
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(h.app.session.active_sketch.is_none());
    }

    /// With "Double Esc finishes the sketch" off (#12069, the default since the owner asked on
    /// 2026-12-13), any number of quick presses only cancel the tool and the selection, and the
    /// sketch stays open, blank or not; Finish Sketch still ends it. On keeps the double press
    /// finishing it.
    #[test]
    fn escape_never_leaves_the_sketch_when_the_double_press_preference_is_off() {
        assert!(!crate::prefs::Prefs::default().escape_twice_finishes_sketch, "by default a double Esc stays in the sketch");
        let mut h = crate::scenario::Harness::new();
        assert!(!h.app.preferences.escape_twice_finishes_sketch, "a new app starts with it off");
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let sketch = h.app.session.active_sketch;
        assert!(sketch.is_some());
        // Blank: a double Esc would take it away when the preference is on.
        for _ in 0..10 {
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        h.settle();
        assert_eq!(h.app.session.active_sketch, sketch, "ten quick presses keep the blank sketch open");

        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        h.settle();
        h.step(&json!({"start":"sketch.line"})).unwrap();
        assert!(h.app.tool.is_some());
        for _ in 0..4 {
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        h.settle();
        assert!(h.app.tool.is_none(), "Esc still puts the tool down");
        assert!(!h.app.session.has_selection(), "and clears the selection");
        assert_eq!(h.app.session.active_sketch, sketch, "the sketch stays open");

        h.app.finish_sketch();
        h.settle();
        assert!(h.app.session.active_sketch.is_none(), "Finish Sketch still ends it");
        assert!(crate::scenario::handle_at("timeline:Sketch1").is_some(), "the sketch is kept");

        // Back on, a quick double press finishes again.
        h.call("ui.prefs", json!({"escape_twice_finishes_sketch": true}));
        h.step(&json!({"click": {"handle": "timeline:Sketch1"}, "double": true})).unwrap();
        h.settle();
        assert!(h.app.session.active_sketch.is_some());
        h.frames(60);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        assert!(h.app.session.active_sketch.is_none(), "on: a double Esc finishes the sketch");
    }

    /// With "Double Esc finishes the sketch" on, a double Esc on a sketch left blank takes it away
    /// (no empty sketch in the browser or the timeline, one undo step) and leaves the view alone;
    /// one line is enough to keep it.
    #[test]
    fn a_quick_double_escape_discards_a_blank_sketch_and_keeps_one_with_a_line() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.escape_twice_finishes_sketch = true;
        h.call("ui.view", json!({"view": "iso"}));
        h.frames(3);
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.step(&json!({"click": {"plane": "XY"}})).unwrap();
        h.settle();
        assert!(h.app.session.active_sketch.is_some());
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        crate::scenario::check(&mut h, &json!({"sketching": false, "camera": {"yaw_deg": 0, "pitch_deg": 90}})).unwrap();
        assert_eq!(h.app.ui.tab, "MODEL");
        assert!(h.app.session.doc.features.is_empty(), "the blank sketch is gone");
        assert!(crate::scenario::handles("timeline:").iter().all(|(n, _)| !n.contains("Sketch")));
        assert!(crate::scenario::handle_at("row:Sketch1").is_none());
        assert!(h.app.session.undo.len() <= undo + 2, "creating and discarding are at most two steps");

        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.step(&json!({"click": {"plane": "XY"}})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [30, 10]]})).unwrap();
        h.settle();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        assert!(h.app.session.active_sketch.is_none());
        assert_eq!(h.app.session.doc.features.len(), 1, "a sketch with a line is kept");
        assert!(crate::scenario::handles("timeline:").iter().any(|(n, _)| n.contains("Sketch")));
    }

    #[test]
    fn starting_drawing_tool_clears_selection_so_construction_switches_mode() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let circle = h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":5})).unwrap()["curves"][0].as_str().unwrap().to_string();
        let sid = h.app.session.active_sketch.unwrap();
        h.app.session.selection = vec![Sel::SketchCurve { id: circle.clone(), sketch: Some(sid) }];
        set_mode(&mut h.app, 0);
        h.settle();

        h.app.start("sketch.line");
        h.settle();
        assert!(!h.app.session.has_selection(), "starting a drawing tool clears the prior curve selection");

        let construction = crate::scenario::handle_at("dialog:Line Type:construction").unwrap();
        h.call("ui.click", json!({"x": construction.x, "y": construction.y}));
        assert_eq!(mode(&h.app), 1, "Construction switches drawing mode instead of converting the circle");
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(sid).unwrap().sketch;
        let idx = sk.curve_index(&circle).unwrap();
        assert!(!sk.curves[idx].construction, "the previously selected circle stays a normal curve");
        set_mode(&mut h.app, 0);
    }

    /// Construction mode belongs to one design's sketch: another design's sketch with the same id
    /// draws normal lines, and the first design's sketch is as it was left.
    #[test]
    fn construction_mode_does_not_reach_another_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        let tab = h.app.docs.active_tab();
        let first = h.app.session.active_sketch;
        h.step(&json!({"key": "X"})).unwrap();
        assert_eq!(mode(&h.app), 1, "X with nothing selected switches construction mode on");
        h.app.start("file.new");
        h.settle();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.settle();
        assert_eq!(h.app.session.active_sketch, first, "both designs give their first sketch the same id");
        assert_eq!(mode(&h.app), 0, "the new design's sketch draws normal lines");
        h.step(&json!({"key": "X"})).unwrap();
        h.step(&json!({"key": "X"})).unwrap();
        assert_eq!(mode(&h.app), 0, "switched on and off again here");
        assert!(crate::documents::select_tab(&mut h.app, tab));
        h.settle();
        assert_eq!(mode(&h.app), 1, "the first design's sketch is still in construction mode");
    }

    #[test]
    fn sketch_palette_body_has_consistent_padding() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        let options = crate::scenario::rect_of("sketch_palette:options").expect("options scroll area rect");
        let header = crate::scenario::rect_of("sketch_palette:status_header").expect("status header rect");
        let t = Tokens::get();
        let expected_x = t.space_12 - t.space_4;
        assert!(header.left() - options.left() >= expected_x - 0.5, "body left inset matches footer/dialog padding");
        assert!(header.top() - options.top() >= t.space_6 - 0.5, "body top inset gives breathing room below header");
    }

    #[test]
    fn sketch_palette_renames_active_2d_and_3d_sketch() {
        for (cmd, renamed) in [("sketch.create", "Profile"), ("sketch.create3d", "Path3D")] {
            let mut h = crate::scenario::Harness::new();
            let params = if cmd == "sketch.create" { json!({"plane": "XY"}) } else { json!({}) };
            let sid = h.app.run(cmd, params).unwrap()["sketch"].as_u64().unwrap();
            h.settle();
            let field = crate::scenario::rect_of("sketch_palette:name").expect("Name field in Sketch Palette").center();
            h.call("ui.click", json!({"x": field.x, "y": field.y}));
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": renamed})).unwrap();
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert_eq!(h.app.session.doc.feature(sid).unwrap().name, renamed, "{cmd} renamed from Sketch Palette");
            // Escape reverts an in-progress edit without renaming the sketch.
            h.call("ui.click", json!({"x": field.x, "y": field.y}));
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": "Reverted"})).unwrap();
            h.step(&json!({"key": "Escape"})).unwrap();
            h.settle();
            assert_eq!(h.app.session.doc.feature(sid).unwrap().name, renamed, "Escape keeps the previous name");
        }
    }
}
