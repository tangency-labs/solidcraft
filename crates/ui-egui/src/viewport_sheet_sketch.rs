//! A drawing's sketch open on its sheet, for one frame: the tools, picks, drags and marks a sketch
//! has in the model's view (`show_view`), seen through the paper's camera. The sheet page calls it
//! inside [`crate::navigation::with_camera`] with the sketch's own camera, over the painted paper.

use super::*;

use crate::sketch_display::Uncached;

/// What the sheet page gives the sketch's frame.
pub(crate) struct Canvas<'a> {
    pub resp: &'a egui::Response,
    pub painter: &'a egui::Painter,
    /// This frame's camera input, once the page's own pan and zoom had their share of it. `None`
    /// while another view has the focus: the sketch is drawn and nothing more.
    pub input: Option<&'a CameraInput>,
}

/// What is under the pointer: the hit and, with no tool in hand, what a click on it selects.
type Candidate = Option<(Hit, Option<Sel>)>;

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui, canvas: &Canvas<'_>) {
    let Some(hand) = in_hand(app) else { return };
    let rect = canvas.resp.rect;
    app.viewport.layer = Some(ui.layer_id());
    app.viewport.physical_scale = ui.ctx().pixels_per_point();
    let proj = canvas_projection(app, rect);
    if let Ok(mut cache) = app.viewport.sheet_display.lock() {
        cache.prepare(hand.world(&app.session), &proj, app.viewport.pixels_per_point());
    }
    // Where the pointer is, when what is drawn follows it.
    let pointer = canvas.input.and_then(|input| {
        app.viewport.axes = Some(input.axes);
        follow(app, ui, canvas, input, &proj)
    });
    draw(app, ui, canvas.painter, &proj, pointer, canvas.input.map(|input| input.mods).unwrap_or_default());
}

/// Runs this frame's hover, clicks and drags, in the order the model's view does. The pointer, while
/// it is over the sheet and not moving the view.
fn follow(app: &mut SolveApp, ui: &mut egui::Ui, canvas: &Canvas<'_>, input: &CameraInput, proj: &Proj) -> Option<Pos2> {
    let resp = canvas.resp;
    let rect = resp.rect;
    let CameraInput { hover, scroll, mods, middle, secondary_down, primary_down, primary_pressed, inside, axes, pinch, pan, primary_nav, mode } =
        *input;
    let menu_click = menu_click(app, ui);
    tool_input::live_modifiers(app, ui.ctx(), mods);
    tool_input::take_manipulator(app, ui.ctx(), primary_pressed, primary_down);
    // A drag that began on the canvas keeps following the pointer over a panel (#25872).
    let pointer = ui.input(|i| i.pointer.interact_pos()).filter(|p| p.is_finite());
    let over_panel = pointer.is_some_and(|p| rect.contains(p) && crate::shell::over_panel(app, p));
    let canvas_drag = resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped_by(egui::PointerButton::Primary);
    let drag_at = hover.or_else(|| pointer.filter(|_| over_panel && canvas_drag));
    let navigating = crate::navigation::view_moving(app, scroll, pinch, pan)
        || middle
        || secondary_down
        || (app.viewport.primary_nav.is_some() && primary_down)
        || mode.is_some();
    let over = hover.filter(|_| inside && !navigating);

    let hits =
        over.filter(|_| app.viewport.boxsel.is_none() && !sketch_dragging(app))
            .map(|p| {
                if primary_down || resp.clicked() || resp.secondary_clicked() {
                    pick_cached(app, proj, p)
                } else {
                    pick_hover(app, proj, p, ui.ctx())
                }
            })
            .unwrap_or_default();
    let candidate = under_pointer(app, proj, over, &hits);
    if !(crate::navigation::hover_is_frozen(input, app) && inside) {
        app.viewport.hover = candidate.as_ref().map(|(hit, _)| hit.clone());
        app.viewport.hover_profile_behind = false;
    }
    wake_centre(app, &hits, hover, proj);
    let navigates_from_press = mode.is_some() || app.viewport.primary_nav.is_some();
    let (held, hold_box) = crate::select_other::track_hold(app, ui.ctx(), proj, inside, primary_pressed, primary_down, hover, navigates_from_press);
    crate::select_other::hover_override(app);
    list_hover(app);

    let free = !held && primary_nav.is_none() && mode.is_none();
    let tools = tool_input::ToolInput {
        ui,
        resp,
        proj,
        rect,
        mods,
        drag_at,
        inside,
        over_panel,
        primary_down,
        pointer_free: free,
        pen_line: false,
        freehand: false,
    };
    let arc_dragged = tools.drags(app);
    let idle = free && mods.is_none() && !(primary_down || secondary_down || middle) && ui.is_enabled();
    let idle = idle && !app.viewport.tool_click && app.viewport.draw_drag.is_none();
    let resting = hover.filter(|p| idle && rect.contains(*p) && !axes.contains(*p) && !crate::shell::covered(app, *p));
    crate::sketch_line_arc::follow_pointer(app, ui.ctx(), proj, resting);
    tools.point_under_value_box(app, hover.filter(|_| !inside && !arc_dragged));
    tools.arc_press(app);
    if let Some(p) = hover.filter(|_| inside) {
        tools.presses(app, p);
        let midpoint = midpoint_dimension_takes(app, p, candidate.as_ref().map(|(hit, _)| hit));
        // A side button pressed under the held middle one is a turn or a zoom (#14589), not a click.
        let (left_chord, right_chord) = side_chord_presses(app, ui);
        if !held && !menu_click {
            clicks(app, &tools, p, Clicked { hits: &hits, candidate, left_chord, midpoint });
        }
        if resp.secondary_clicked() && !crate::mouse_gesture::took_press(app) && !right_chord && !held {
            right_click(app, p, mods);
        }
    }
    if app.tool.is_none() && app.dialog.is_none() && free {
        sketch_drag::drag(app, ui, resp, proj, drag_at, hover, mods);
    }
    end_lost_sketch_drag(app, ui);
    let box_free = primary_nav.is_none()
        && mode.is_none()
        && (hold_box || (app.tool.is_none() && !held))
        && !app.dialog.as_ref().is_some_and(crate::sketch_move_ui::placing_anchor)
        && !sketch_dragging(app);
    if box_free {
        tools.box_drag(app, hold_box);
    } else {
        app.viewport.boxsel = None;
        app.viewport.boxsel_origin = None;
    }
    over
}

/// What a click here takes: the tool's nearest hit, the Fillet window's corner, or the first hit the
/// open window or the selection accepts.
fn under_pointer(app: &mut SolveApp, proj: &Proj, over: Option<Pos2>, hits: &[Hit]) -> Candidate {
    let candidate = if app.tool.is_some() {
        tool_hover(app, hits).map(|hit| (hit, None))
    } else if let Some((hit, sel)) = over.and_then(|p| crate::sketch_modify_ui::corner_hit(app, proj, p)) {
        Some((hit, Some(sel)))
    } else {
        candidate_with_profile_behind(app, hits, For::Hover).0.map(|(hit, sel)| (hit, Some(sel)))
    };
    stable_alignment_hover(app, proj, over, candidate)
}

/// A left click on the sheet, with what the frame found under it.
struct Clicked<'a> {
    hits: &'a [Hit],
    candidate: Candidate,
    /// It ends a chord with the middle button, so it picks nothing.
    left_chord: bool,
    /// It is a midpoint the Dimension tool takes before the dimension drawn over it.
    midpoint: bool,
}

fn clicks(app: &mut SolveApp, tools: &tool_input::ToolInput<'_>, p: Pos2, clicked: Clicked<'_>) {
    let (ui, resp, proj, mods) = (tools.ui, tools.resp, tools.proj, tools.mods);
    let double = resp.double_clicked();
    let reference = (resp.clicked() || double)
        && !clicked.left_chord
        && !clicked.midpoint
        && app.dialog.is_none()
        && crate::dim_view::pick_reference(app, ui.ctx(), p, double);
    keep_dialog_value_focus(app, ui, resp);
    let taken = clicked.left_chord || reference || app.viewport.draw_drag_handled;
    let accepted = resp.clicked_by(egui::PointerButton::Primary) && !taken && crate::dim_view::accept_outside_click(app, ui.ctx().viewport_id());
    let held = crate::tool_modifiers::Held::from_modifiers(mods);
    let (add, toggle) = crate::tool_modifiers::selection_click(held, app.preferences.selection_shift_add_only);
    if resp.clicked() && !taken && !accepted {
        if crate::sketch_move_ui::anchor_click(app, proj, p) {
            // Setting the anchor must never replace the entity selection.
        } else if crate::pencil::tap_ends_chain(app, proj, p) {
            crate::tools::finish(app);
        } else if app.tool.is_some() {
            crate::tools::on_click(app, proj, p, mods.shift);
        } else if app.dialog.as_ref().is_some_and(|dialog| dialog.wants_picks()) {
            match clicked.candidate {
                Some((hit, Some(sel))) => dialog_click(app, &hit, sel, add),
                _ => dialog_missed(app, proj, p, clicked.hits),
            }
        } else if !crate::sketch_text_handles::over(app, proj, p) {
            select_at(app, proj, p, clicked.candidate, (add, toggle), double);
        }
        crate::dim_view::tap_size::note_selection(app, ui.ctx());
    }
    if double && app.tool.is_none() {
        double_click(app, p, add);
    }
}

/// Selects what is under `p`, or clears the selection on empty paper.
fn select_at(app: &mut SolveApp, proj: &Proj, p: Pos2, candidate: Candidate, (add, toggle): (bool, bool), double: bool) {
    if let Some(annotation) = annotation_at(app, p, candidate.as_ref().map(|(hit, _)| hit)) {
        select(app, Some(annotation), add, toggle);
        return;
    }
    // Clicking again on the same spot selects the next thing under it.
    if !add && !double && crate::select_other::cycle_click(app, proj, p) {
        return;
    }
    if !add && !took_the_woken_centre(app, candidate.as_ref()) {
        app.viewport.woken_centre = None;
    }
    let sel = candidate.and_then(|(_, sel)| sel);
    select(app, sel.clone(), add, toggle);
    crate::select_other::note_click(app, p, sel.filter(|_| !add));
}

/// Opens what a double-click edits: a pattern, a dimension's value, a group or a text, else selects
/// the chain joined to the curve.
fn double_click(app: &mut SolveApp, p: Pos2, add: bool) {
    if app.dialog.is_some() {
        crate::sketch_modify_ui::double_click_entities(app);
        return;
    }
    let edits = !crate::dim_view::editing()
        && (crate::sketch_modify_ui::double_click_pattern(app, p)
            || crate::dim_view::double_click(app, p)
            || crate::sketch_group_canvas::double_click(app, p));
    if edits {
        return;
    }
    if let Some(entity) = crate::sketch_text::selected_entity(app) {
        crate::sketch_text::open(app, &entity);
    }
    if !double_click_group_member(app) {
        select_chain(app, add);
    }
}

/// Finishes the tool in hand, or opens the menu, as a right-click in the model's sketch does.
fn right_click(app: &mut SolveApp, p: Pos2, mods: egui::Modifiers) {
    let held = crate::tool_modifiers::Held::from_modifiers(mods);
    if crate::tools::placing_radial_switch(app).is_some() {
        crate::context_menu::open(app, p, held);
    } else if app.tool.is_some() {
        if !crate::sketch_tools::keep_on_right_click(app) {
            crate::tools::finish(app);
        }
    } else if app.dialog.is_none() {
        if !crate::sketch_tools::detach_simulated_at(app, p) {
            crate::context_menu::open(app, p, held);
        }
    } else if app.preferences.right_click_confirms {
        crate::dialogs::right_click(app);
    }
}

/// Draws the sketch and what the tool in hand shows, in the order the model's view does.
fn draw(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, pointer: Option<Pos2>, mods: egui::Modifiers) {
    let viewport = ui.ctx().viewport_id();
    paint(app, painter, proj);
    open_sketch_overlay(app, painter, proj);
    if !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_pressed()) {
        crate::dim_view::clear_consumed_outside_press(viewport);
    }
    crate::select_other::show_area_chips(app, ui.ctx());
    crate::dim_view::tap_size::show(app, ui, proj);
    crate::dim_view::show(app, ui, painter, proj);
    crate::sketch_text_handles::show(app, ui, painter, proj, pointer);
    let escaped = app.esc_handled || ui.input(|i| i.key_pressed(egui::Key::Escape));
    crate::inference::track_and_show(app, painter, proj, pointer.filter(|_| !escaped));
    crate::inference::show(app, painter, proj);
    crate::sketch_transform_ui::refresh(app);
    crate::sketch_modify_ui::refresh_move(app);
    crate::sketch_move_ui::refresh(app);
    crate::sketch_transform_ui::show(app, ui, proj);
    hover_highlight(app, painter, proj);
    if let Some(bx) = &app.viewport.boxsel {
        paint_box_selection(painter, bx, true);
    }
    if let Some(tool) = app.tool.as_ref() {
        crate::tools::preview(app, tool, painter, proj);
    }
    crate::sketch_tools::show(app, ui, painter, proj);
    paint_loose_ends(app, painter, proj);
    crate::drag_snap::show(app, painter, proj);
    crate::sketch_line_arc::paint_mode(app, ui, painter, proj);
    crate::sketch_dims::show(app, ui, proj);
    // After `sketch_dims::show` has dropped the picks whose curve is gone (#28169).
    if let Some(tool) = app.tool.as_ref() {
        crate::tools::number_picks(app, tool, painter, proj);
    }
    crate::select_other::show(app, ui.ctx());
    let badge = pointer.filter(|p| !crate::shell::covered(app, *p));
    crate::tool_cursor::show(app, painter, badge);
    crate::sketch_tools::paint_constraint_cursor(app, painter, proj, badge, mods.shift);
    crate::sketch_cursor_readout::show(app, painter, proj, badge);
}

/// The sketch's closed profiles and lines, in the colours that tell what is still free.
fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(hand) = in_hand(app) else { return };
    let id = hand.id();
    // While a dimension's value is typed, as that value leaves it: past the display cache, which
    // holds the design's own solve for picking.
    let typed = crate::dim_view::preview_world(app);
    let world = typed.clone().unwrap_or_else(|| hand.world(&app.session));
    let Some(ss) = world.sketch(id) else { return };
    let t = Tokens::get();
    let ppp = app.viewport.pixels_per_point();
    let mut uncached = Uncached::default();
    let lines = sketch_line_marks(app, ss, true, None, |index| match &typed {
        Some(_) => uncached.curve(&ss.sketch, index, &ss.plane, proj, ppp),
        None => crate::sketch_display::curve_sample(app, id, index, &ss.plane, proj).parts.clone(),
    });
    let lit = app.highlighted();
    let mut budget = SKETCH_FILL_TRIANGLES;
    let profiles = if ss.sketch.view.hide_profile { &[][..] } else { &ss.profiles[..] };
    for (index, profile) in profiles.iter().enumerate() {
        let region = match &typed {
            Some(_) => std::sync::Arc::new(uncached.profile(&profile.region, &ss.plane, proj, ppp)),
            None => crate::sketch_display::profile_region(app, id, index, &ss.plane, proj),
        };
        let Some(region) = region.as_ref() else { continue };
        let selected = lit.iter().any(|sel| matches!(sel, Sel::Profile { sketch, index: i } if (*sketch, *i) == (id, index)));
        let hovered = matches!(&app.viewport.hover, Some(Hit::Profile { sketch, index: i, .. }) if (*sketch, *i) == (id, index));
        let fill = match (selected, hovered) {
            (true, _) => t.sel_profile,
            (_, true) => t.hover_profile,
            _ => t.profile_fill,
        };
        let mut mesh = egui::Mesh::default();
        for corners in crate::sketch_display::fill_triangles(region, &mut budget) {
            let [Some(a), Some(b), Some(c)] = corners.map(|q| proj.to_screen(ss.plane.to_world(q))) else { continue };
            let Ok(first) = u32::try_from(mesh.vertices.len()) else { break };
            [a, b, c].into_iter().for_each(|corner| mesh.colored_vertex(corner, fill));
            mesh.add_triangle(first, first + 1, first + 2);
        }
        painter.add(Shape::mesh(mesh));
    }
    for line in &lines {
        let [r, g, b, a] = line.colour(&t);
        let stroke = Stroke::new(line.width, Color32::from_rgba_unmultiplied(r, g, b, a));
        crate::tools::paint_sketch_path(&line.pts, line.mode, line.phase, painter, proj, stroke);
    }
    if typed.is_some() {
        return;
    }
    for sel in &lit {
        // One that names its sketch is the model's, whatever its number.
        if let Sel::SketchCurve { id: curve, sketch: None } = sel
            && let Some(index) = ss.sketch.curve_index(curve)
        {
            paint_sketch_curve(app, painter, proj, ss, index, Stroke::new(3.5, t.sel_edge));
        }
    }
}

#[cfg(test)]
#[path = "viewport_sheet_sketch_tests.rs"]
mod tests;
