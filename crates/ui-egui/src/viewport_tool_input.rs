//! What a press, a drag and a release do for the sketch tool in hand, and the keys held for it: the
//! same on every view a sketch is drawn in, the model's (`show_view`) and a drawing's sheet
//! (`sheet_sketch`).

use egui::{Pos2, Rect};

use super::{BoxSel, DRAW_DRAG_MIN, Proj, SolveApp, box_select, primary_released_at, sketch_point_at};

/// Whether the last frame's manipulator was being dragged, with that drag kept as one undo step.
pub(super) fn take_manipulator(app: &mut SolveApp, ctx: &egui::Context, pressed: bool, down: bool) -> bool {
    let dragging = crate::tool_modifiers::manipulator_dragging();
    crate::tool_modifiers::set_manipulator_dragging(false);
    crate::dialog_drag_undo::track(app, ctx, pressed, down, dragging);
    dragging
}

/// Set, before anything is picked, what the keys held this frame ask of picking, snapping and the tool.
pub(super) fn live_modifiers(app: &SolveApp, ctx: &egui::Context, mods: egui::Modifiers) {
    // Shift picks and lights one letter of a text; set before the highlight is keyed and built.
    crate::sketch_text::set_one_letter(mods.shift);
    // Suppress-snap chord and manipulator-free prefs; Shift midpoint targeting while sketching.
    crate::drag_snap::set_suppressed(crate::prefs::suppress_sketch_snap_held(app, mods));
    crate::tool_modifiers::set_manipulator_free(crate::prefs::manipulator_free_held(app, mods));
    let platform = crate::tool_modifiers::Platform::of(ctx);
    let held = crate::tool_modifiers::Held::new(mods, platform);
    // With square rectangles off, a rectangle tool has no descriptor of its own: Shift keeps
    // preferring a line midpoint there.
    let descriptor = |cmd: &str| {
        crate::tool_modifiers::descriptor(cmd).filter(|_| {
            app.preferences.sketch_square_rectangles
                || !matches!(
                    cmd,
                    "sketch.rectangle.two_point" | "sketch.rectangle.center" | "sketch.rectangle.rounded" | "sketch.rectangle.three_point"
                )
        })
    };
    let mid = if let Some(cmd) = app.tool.as_ref().map(|t| t.cmd) {
        let live = crate::tool_modifiers::resolve(
            &[crate::tool_modifiers::Scope::SketchDraw, crate::tool_modifiers::Scope::SketchDrag],
            descriptor(cmd),
            held,
            crate::tool_modifiers::Trigger::Live,
        );
        live.contains(crate::tool_modifiers::ModAction::TargetMidpoint)
    } else {
        false
    };
    crate::tool_modifiers::set_target_midpoint(mid);
    let square = app.tool.as_ref().map(|t| t.cmd).is_some_and(|cmd| {
        crate::tool_modifiers::resolve(
            &[crate::tool_modifiers::Scope::SketchDraw, crate::tool_modifiers::Scope::SketchDrag],
            descriptor(cmd),
            held,
            crate::tool_modifiers::Trigger::Live,
        )
        .contains(crate::tool_modifiers::ModAction::SquareRectangle)
    });
    crate::tool_modifiers::set_square_rectangle(square);
}

/// One frame of a view's pointer input, for the sketch tool in hand.
#[derive(Clone, Copy)]
pub(super) struct ToolInput<'a> {
    pub ui: &'a egui::Ui,
    pub resp: &'a egui::Response,
    pub proj: &'a Proj,
    pub rect: Rect,
    pub mods: egui::Modifiers,
    /// Where a drag is: also over a panel inside the view, where the pointer is not `inside`.
    pub drag_at: Option<Pos2>,
    pub inside: bool,
    pub over_panel: bool,
    pub primary_down: bool,
    /// Neither the camera nor a press held for Select Other has the pointer.
    pub pointer_free: bool,
    /// A pen's stroke draws the line: the press is not also a click.
    pub pen_line: bool,
    /// The 3D Brush has the pointer.
    pub freehand: bool,
}

impl ToolInput<'_> {
    /// Follow and end what a press began: a click that moved on the way, a shape or a tangent arc being
    /// dragged out, a Trim path. True when a tangent arc ended here.
    pub(super) fn drags(&self, app: &mut SolveApp) -> bool {
        let ToolInput { ui, resp, proj, rect, mods, primary_down, pen_line, .. } = *self;
        super::note_drag_view(app, ui, resp);
        // A tool's click that moved on the way (#2448) clicks where the button is let go.
        if app.viewport.tool_click && resp.drag_stopped() {
            app.viewport.tool_click = false;
            if !crate::dim_view::consumed_outside_press(ui.ctx().viewport_id())
                && let Some(p) = ui.input(|i| i.pointer.latest_pos()).filter(|p| rect.contains(*p))
                && app.tool.is_some()
            {
                crate::tools::on_hover(app, proj, p, mods.shift);
                if crate::pencil::tap_ends_chain(app, proj, p) {
                    crate::tools::finish(app);
                } else {
                    crate::tools::on_click(app, proj, p, mods.shift);
                }
            }
        }
        // A two-point shape being dragged out (#1630) follows the pointer and ends where it is let go,
        // even over the shape's own dimension box, which rides along beside the pointer.
        app.viewport.draw_drag_handled = pen_line;
        // A tangent arc dragged out of the Line chain's last point follows the pointer, and the
        // release places it.
        let mut arc_dragged = false;
        if crate::sketch_line_arc::dragging(app) {
            let at = ui.input(|i| i.pointer.latest_pos()).filter(|p| rect.contains(*p) && !crate::shell::covered(app, *p));
            if resp.drag_stopped() || !primary_down {
                crate::sketch_line_arc::end_drag(app, proj, at, mods.shift);
                arc_dragged = true;
            } else if let Some(p) = at {
                crate::sketch_line_arc::drag_to(app, proj, p, mods.shift);
            }
        }
        let stroke_view = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
        let draws_here = app.viewport.pen_sketch_stroke.as_ref().is_none_or(|stroke| stroke.view == stroke_view);
        if let Some(from) = app.viewport.draw_drag.filter(|_| draws_here) {
            let released = app.viewport.pen_sketch_stroke.as_ref().filter(|s| s.facing.is_some()).and(app.pen_release);
            let at = released.or_else(|| ui.input(|i| i.pointer.latest_pos())).filter(|p| rect.contains(*p) && !crate::shell::covered(app, *p));
            if resp.drag_stopped() || !primary_down {
                app.viewport.draw_drag = None;
                if let Some(p) = at
                    && app.tool.as_ref().is_some_and(|t| t.pts.len() == 1)
                {
                    crate::tools::on_hover(app, proj, p, mods.shift);
                    let release = sketch_point_at(app, proj, p);
                    let first = app.tool.as_ref().and_then(|t| t.pts.first().map(|pt| pt.0));
                    // Same sketch point as the press (a second circle on an existing centre, #8899),
                    // or let go close to the press (#2448): keep a single first point and its value
                    // boxes. Clearing and re-clicking used to wipe the Diameter box on release.
                    let pen_click = released.map(|_| ui.input(|i| i.pointer.could_any_button_be_click()));
                    let dragged = pen_click.map_or_else(|| (p - from).length() >= DRAW_DRAG_MIN, |click| !click);
                    let keep_first = !dragged || matches!((first, release.as_ref()), (Some(a), Some((b, _))) if a == *b);
                    if keep_first {
                        if let Some(pt) = release
                            && let Some(t) = app.tool.as_mut()
                        {
                            t.pts = vec![pt];
                            crate::sketch_dims::keep_stage_one(t);
                        }
                    } else {
                        crate::tools::on_click(app, proj, p, mods.shift);
                    }
                    // A line dragged out is that one line: no chain goes on from its end (#7247).
                    if dragged && let Some(t) = app.tool.as_mut().filter(|t| t.cmd == "sketch.line") {
                        t.pts.clear();
                        crate::sketch_dims::reset(t);
                    }
                    app.viewport.draw_drag_handled = true;
                }
            } else if let Some(p) = at {
                crate::tools::on_hover(app, proj, p, mods.shift);
            }
        }
        if !primary_down {
            crate::pencil::finish_sketch_stroke(app);
        }
        // A Trim drag's path follows the pointer; letting go trims what it crossed. A path that
        // crossed nothing was a click that moved on the way (#2448): the release clicks. A move that
        // arrives with the release (a quick flick) joins the path before it ends, however short its
        // last step; a move after the release in the same frame does not. A release outside the view
        // ends the path where it last was in the view; only a frame without a release event (the
        // button went up unseen) takes the pointer's latest position.
        if app.viewport.trim_drag {
            let at = ui.input(|i| i.pointer.latest_pos()).filter(|p| rect.contains(*p));
            if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
                app.viewport.trim_drag = false;
                let at = match primary_released_at(ui) {
                    Some(p) => Some(p).filter(|p| rect.contains(*p)),
                    None => at,
                };
                if let Some(p) = at {
                    crate::sketch_tools::trim_drag_release_at(app, proj, p);
                }
                if !crate::sketch_tools::trim_drag_end(app)
                    && let Some(p) = at
                    && app.tool.is_some()
                {
                    crate::tools::on_hover(app, proj, p, mods.shift);
                    crate::tools::on_click(app, proj, p, mods.shift);
                }
            } else if let Some(p) = at {
                crate::sketch_tools::trim_drag_to(app, proj, p);
            }
        }
        arc_dragged
    }

    /// Place the tool's point under one of its own value boxes; `hover` is the pointer when it is over
    /// a box, not over the view.
    pub(super) fn point_under_value_box(&self, app: &mut SolveApp, hover: Option<Pos2>) {
        let ToolInput { ui, proj, rect, mods, pointer_free, pen_line, freehand, .. } = *self;
        // #10600: a running tool's own floating value box (or its construction/normal switch) must
        // not swallow a click that lands on a sketch point: the click places the point there, and
        // the box keeps the keyboard for typed values. A click on the box away from any sketch point
        // still edits the box. The box is anchored to the tool's hover, which freezes while the
        // pointer rests on the box, so a point the pointer reaches from the box's side can sit under
        // it; the snap identifies the intended point even there.
        if app.tool.is_some()
            && !freehand
            && pointer_free
            && ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary))
            && let Some(p) = hover.filter(|p| rect.contains(*p))
            && crate::sketch_dims::over_tool_boxes(app, ui.ctx(), p)
            && !pen_line
            && sketch_point_at(app, proj, p).is_some_and(|(_, id)| id.is_some())
        {
            crate::tools::on_hover(app, proj, p, mods.shift);
            crate::tools::on_click(app, proj, p, mods.shift);
        }
    }

    /// Start a tangent arc from the Line chain's last point.
    pub(super) fn arc_press(&self, app: &mut SolveApp) {
        let ToolInput { ui, resp, proj, rect, pointer_free, pen_line, freehand, .. } = *self;
        // A press on the Line chain's last point that turns into a drag draws a tangent arc. Not only
        // `inside`: by the time it is a drag the pointer can be over the new segment's own value boxes,
        // which ride beside that point.
        if app.tool.is_some()
            && !pen_line
            && !freehand
            && !app.viewport.touch.owned()
            && pointer_free
            && !crate::dim_view::consumed_outside_press(ui.ctx().viewport_id())
            && resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(a) = ui.input(|i| i.pointer.press_origin()).filter(|a| rect.contains(*a))
        {
            crate::sketch_line_arc::start_drag(app, proj, a);
        }
    }

    /// The tool follows the pointer at `p`, and a press there starts what the tool draws by dragging.
    pub(super) fn presses(&self, app: &mut SolveApp, p: Pos2) {
        let ToolInput { ui, resp, proj, mods, pointer_free, pen_line, freehand, .. } = *self;
        if app.tool.is_some() && !freehand {
            crate::tools::on_hover(app, proj, p, mods.shift);
        }
        // Trim also trims by press and drag across the pieces to remove (its own release handling,
        // so not a click that moved on the way below).
        if app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.trim")
            && pointer_free
            && resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(a) = ui.input(|i| i.pointer.press_origin())
        {
            app.viewport.trim_drag = crate::sketch_tools::trim_drag_start(app, proj, a);
            if app.viewport.trim_drag {
                crate::sketch_tools::trim_drag_to(app, proj, p);
            }
        }
        // Rectangles, circles and polygons also draw by press, drag and release (#1630): the press
        // places the first point as a click there would, the release the second. So does a line
        // with Preferences › Sketch › "Press and drag draws one line" (#7247).
        let line_drag = app.preferences.line_drag_draws_one;
        let two_point_start = app
            .tool
            .as_ref()
            .is_some_and(|t| t.pts.is_empty() && (matches!(t.kind, crate::tools::Kind::Draw(2)) || (line_drag && t.cmd == "sketch.line")));
        // A finger touchscreen navigation has taken (with a pen in use, during a tool too) moves the
        // view: its press is not the tool's, even before the drag has picked Orbit or Pan.
        let finger_navigates = app.viewport.touch.owned();
        if two_point_start
            && !pen_line
            && !finger_navigates
            && pointer_free
            && resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(a) = ui.input(|i| i.pointer.press_origin())
        {
            crate::tools::on_click(app, proj, a, mods.shift);
            app.viewport.draw_drag = app.tool.as_ref().is_some_and(|t| t.pts.len() == 1).then_some(a);
        } else if app.tool.is_some()
            && !pen_line
            && app.viewport.draw_drag.is_none()
            && !freehand
            && !app.viewport.trim_drag
            && !app.viewport.menu_press
            && !crate::sketch_line_arc::dragging(app)
            && !crate::dim_view::consumed_outside_press(ui.ctx().viewport_id())
            && !finger_navigates
            && pointer_free
            && resp.drag_started_by(egui::PointerButton::Primary)
        {
            // Any other press of a tool that turns into a drag is a click that moved on the way
            // (#2448): its release clicks.
            app.viewport.tool_click = true;
        }
    }

    /// Follow a selection box or lasso, and pick what it holds when it is let go; drop it once it is
    /// not `free`, as something else has the pointer. `hold_box`: it began under a pen or finger held
    /// still. A box of another view is left to that view.
    pub(super) fn box_drag(&self, app: &mut SolveApp, free: bool, hold_box: bool) {
        let ToolInput { ui, resp, proj, rect, mods, drag_at, inside, over_panel, primary_down, .. } = *self;
        if super::drags_elsewhere(app, ui) {
            return;
        }
        if !free {
            app.viewport.boxsel = None;
            app.viewport.boxsel_origin = None;
            return;
        }
        // The release frame (#26394) moves a running box to where the button went up, from the
        // press kept beside it; it never starts one, so a box dropped earlier stays dropped.
        let releasing_box = resp.drag_stopped_by(egui::PointerButton::Primary) && app.viewport.boxsel.is_some();
        let origin = ui.input(|i| i.pointer.press_origin()).or(app.viewport.boxsel_origin.filter(|_| releasing_box));
        app.viewport.boxsel_origin = origin;
        // The context knows of a drag let go of earlier in this frame; the response doesn't.
        let dragged = resp.dragged_by(egui::PointerButton::Primary) && ui.ctx().is_being_dragged(resp.id);
        if (dragged || releasing_box)
            && let (Some(a), Some(b)) = (origin, drag_at)
            && rect.contains(a)
            && !crate::shell::covered(app, a)
            && !app.viewport.axes.is_some_and(|axes| axes.contains(a))
        {
            // The lasso (#4376) follows the pointer from the press; the rectangle spans it.
            let lasso_mode = app.ui.lasso_select;
            match &mut app.viewport.boxsel {
                Some(lasso) if lasso_mode && lasso.is_lasso() => lasso.extend(b),
                _ if lasso_mode => app.viewport.boxsel = Some(BoxSel::lasso(&[a, b])),
                _ => app.viewport.boxsel = Some(BoxSel::from_drag(a, b)),
            }
        }
        // A held pen or finger can lift inside the view and send PointerGone in the same frame.
        let held_release_in_view = hold_box
            && ui.input(|i| {
                i.events.iter().any(|event| {
                    matches!(event, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, pos, .. } if rect.contains(*pos))
                })
            });
        // A shell card disables its underlying widgets. The release still ends a
        // rubber band even when egui no longer sends drag_stopped to the viewport;
        // a release over a panel inside the view applies it.
        if !primary_down && !inside && !((over_panel || held_release_in_view) && resp.drag_stopped()) {
            app.viewport.boxsel = None;
        }
        if resp.drag_stopped()
            && let Some(bx) = app.viewport.boxsel.take()
        {
            let held = crate::tool_modifiers::Held::from_modifiers(mods);
            let (add, toggle) = crate::tool_modifiers::selection_click(held, app.preferences.selection_shift_add_only);
            box_select(app, proj, bx, add, toggle);
        }
    }
}
