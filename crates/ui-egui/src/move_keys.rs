//! Keys while a handle of Move/Copy is dragged (#18122): X, Y or Z holds the move to that axis,
//! the same key again to the part's own axis, and a number typed takes over from the mouse.
//! The keys work while the mouse button is down. The own axis stays in the value box after the
//! button is let go, until another value is chosen or X, Y or Z is changed in the form.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{apply_vector, joints};
use solidcraft_engine::geom::Vec3Geom as _;

/// Move's triad, which the keys act on.
pub(crate) fn triad_id() -> egui::Id {
    egui::Id::unique("sc_move_triad")
}

fn box_id() -> egui::Id {
    egui::Id::unique("sc_canvas_value")
}

/// What the keys chose for the drag under way, and for the box after it.
#[derive(Clone, Debug)]
pub(crate) struct Hold {
    /// The value the box shows, as `dialogs_move::value_field` numbers them.
    field: usize,
    /// The part's own axis, when the key was pressed a second time.
    own: Option<Vec3>,
    /// The distances when the drag began, in millimetres and as they were written.
    start: ([f64; 3], [String; 3]),
    /// A number is typed in place of the drag, and the button is still down.
    typing: bool,
    /// How far along the own axis, as the box shows it.
    distance: String,
    /// The distances along X, Y and Z made from it: once they differ, the form was changed.
    made: Option<[String; 3]>,
}

fn distances(d: &mut Dialog) -> Option<[&mut String; 3]> {
    let Kind::Move { x, y, z, .. } = &mut d.kind else { return None };
    Some([x, y, z])
}

fn set_distances(d: &mut Dialog, to: &[String; 3]) {
    for (slot, text) in distances(d).into_iter().flatten().zip(to) {
        slot.clone_from(text);
    }
}

/// The values the running drag began from, which `dialogs_move::drag` keeps.
fn drag_start(d: &Dialog) -> Option<([f64; 3], [String; 3])> {
    let read = |key: &str| d.extra.get(key).cloned();
    let [x, y, z, ..]: [f64; 6] = serde_json::from_value(read("drag0")?).ok()?;
    Some(([x, y, z], serde_json::from_value(read("drag0_fields")?).ok()?))
}

/// The same direction in the moved part: the first component's axis, or that of the component the
/// first body is in, turned by the move so far. `None` where it is the axis `along` already.
fn own_axis(app: &SolveApp, d: &Dialog, axis: usize, along: Vec3) -> Option<Vec3> {
    let doc = &app.session.doc;
    let unit = [Vec3::X, Vec3::Y, Vec3::Z].get(axis).copied()?;
    let first = d.inputs.first()?.items.first()?;
    let occurrence = match first {
        Sel::Occurrence { path } => path.last().copied(),
        _ => {
            let name = crate::dialogs_move::moved_bodies_of(app, d).into_iter().next()?;
            let state = app.session.model.state();
            let body = state.bodies.iter().find(|b| b.name == name)?;
            doc.occurrence_of(doc.model_body_component(body)).map(|o| o.id)
        }
    };
    let placed = occurrence.map_or(unit, |o| apply_vector(&joints::occurrence_world(doc, o), unit));
    let own = Vec3::from(cad_geom::vector::unit(crate::dialogs_move::turned(app, d, placed).into())?);
    ((own - along).len() > 1e-9).then_some(own)
}

/// X, Y or Z was pressed: hold the move to that axis, or change between the design's axis and the
/// part's own. False when the key is not for the move now.
fn hold(app: &mut SolveApp, d: &mut Dialog, ctx: &egui::Context, axis: usize) -> bool {
    let Some(triad) = crate::dialogs_move::triad(app, d) else { return false };
    let along_picked = crate::dialogs_move::along_picked(&d.kind, &d.inputs);
    let (Some(true), Some(&along)) = (triad.axes.get(axis).map(|shown| *shown && !along_picked), triad.frame.get(axis)) else { return false };
    let before = d.move_hold.take();
    let typing = before.as_ref().is_some_and(|h| h.typing);
    let Some(start) = before.as_ref().map(|h| h.start.clone()).or_else(|| drag_start(d)) else {
        d.move_hold = before;
        return false;
    };
    let again = before.as_ref().is_some_and(|h| h.field == axis);
    let own_before = before.as_ref().and_then(|h| h.own);
    // A part held by a joint moves along the joint's axes only.
    let own = if again && own_before.is_none() && !crate::dialogs_move::joint_held(app, d) { own_axis(app, d, axis, along) } else { None };
    let message = match (own, again && own_before.is_none()) {
        (Some(_), _) => "move.hold_own",
        (None, true) => "move.hold_own_same",
        _ => "move.hold_axis",
    };
    let typed = if typing { typed_text(d, before.as_ref()) } else { None };
    set_distances(d, &start.1);
    d.move_hold = Some(Hold { field: axis, own, start, typing, distance: typed.clone().unwrap_or_default(), made: None });
    d.extra.insert("value_field".into(), serde_json::json!(axis));
    if let Some(typed) = typed {
        if own.is_some() {
            follow(app, d);
        } else if let Some(slot) = distances(d).into_iter().flatten().nth(axis) {
            *slot = typed;
        }
    } else {
        crate::gizmo::hold_axis(ctx, triad_id(), axis, own.unwrap_or(along));
    }
    let name = ["X", "Y", "Z"].get(axis).copied().unwrap_or_default();
    app.set_status(solidcraft_ui_text::format(message, &[("axis", name)]), false);
    ctx.request_repaint();
    true
}

/// The number typed so far, when it is only a number: after anything else X, Y and Z are letters
/// of a parameter's name.
fn typed_text(d: &mut Dialog, hold: Option<&Hold>) -> Option<String> {
    let hold = hold?;
    let text = if hold.own.is_some() { hold.distance.clone() } else { distances(d)?.into_iter().nth(hold.field)?.clone() };
    text.trim().replace(',', ".").parse::<f64>().is_ok().then_some(text)
}

/// Make X, Y and Z from the distance along the own axis.
fn follow(app: &SolveApp, d: &mut Dialog) {
    let Some((own, distance, start)) = d.move_hold.as_ref().and_then(|h| Some((h.own?, h.distance.clone(), h.start.clone()))) else { return };
    let far = crate::length_input::eval(&app.session.doc, &distance, ValueKind::Length).ok().filter(|v| v.is_finite());
    let made = match far {
        Some(far) if far != 0.0 => {
            let moved: [f64; 3] = (Vec3::from(start.0) + own * far).into();
            moved.map(|v| crate::length_input::model(&app.session.doc, v))
        }
        // Nothing typed yet, or not a length: the part stays where the drag began.
        _ => start.1,
    };
    set_distances(d, &made);
    if let Some(h) = &mut d.move_hold {
        h.made = Some(made);
    }
}

/// The own axis a drag runs along, and the distance it has moved there, as `text` writes it.
pub(crate) fn drag_own(app: &SolveApp, d: &mut Dialog, moved: Vec3, text: impl Fn(f64) -> String) -> bool {
    let Some(h) = &mut d.move_hold else { return false };
    let Some(own) = h.own else { return false };
    h.distance = text(cad_geom::affine::distance_along(Vec3::ZERO.into(), own.into(), moved.into()));
    follow(app, d);
    true
}

/// A drag began: what an earlier one was held to is over.
pub(crate) fn drag_began(d: &mut Dialog) {
    d.move_hold = None;
}

/// The box's name and text while it shows the distance along the part's own axis. `None`, and the
/// box shows X, Y or Z again, once another value was chosen or the form was changed.
pub(crate) fn own_box(d: &mut Dialog) -> Option<(String, String)> {
    let field = crate::dialogs_move::value_field(d);
    let now = distances(d)?.map(|s| s.clone());
    let h = d.move_hold.as_ref()?;
    h.own?;
    if h.field != field || h.made.as_ref().is_some_and(|made| *made != now) {
        d.move_hold = None;
        return None;
    }
    let name = ["X", "Y", "Z"].get(field).copied().unwrap_or_default();
    Some((solidcraft_ui_text::format("move.own_axis", &[("axis", name)]), h.distance.clone()))
}

/// The own axis's distance was typed in the box.
pub(crate) fn own_typed(app: &SolveApp, d: &mut Dialog, text: String) {
    if let Some(h) = &mut d.move_hold {
        h.distance = text;
        follow(app, d);
    }
}

/// Whether a number is being typed over a drag whose button is still down.
pub(crate) fn typing(d: &Dialog) -> bool {
    d.move_hold.as_ref().is_some_and(|h| h.typing)
}

/// The mouse no longer drives the move: the box is empty and has the keyboard, and the text that
/// starts the number goes into it as any typed text does.
fn type_over(app: &SolveApp, d: &mut Dialog, ctx: &egui::Context) {
    let Some(start) = drag_start(d) else { return };
    let field = crate::dialogs_move::value_field(d);
    set_distances(d, &start.1);
    let own = d.move_hold.take().and_then(|h| h.own);
    d.move_hold = Some(Hold { field, own, start, typing: true, distance: String::new(), made: None });
    if own.is_some() {
        follow(app, d);
    } else if let Some((_, _, value)) = d.primary() {
        value.clear();
    }
    for key in ["drag0", "drag0_fields", "ring_set"] {
        d.extra.remove(key);
    }
    crate::gizmo::cancel(ctx, triad_id());
    ctx.memory_mut(|m| m.request_focus(box_id()));
    let mut state = egui::text_edit::TextEditState::load(ctx, box_id()).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::one(egui::text::CCursor::new(0))));
    state.store(ctx, box_id());
}

/// The keys pressed while a handle of Move/Copy is dragged, before any shortcut sees them.
/// Returns the presses used up, by their place among the frame's key presses.
pub(crate) fn keys(app: &mut SolveApp, ctx: &egui::Context) -> Vec<usize> {
    let Some(mut d) = app.dialog.take_if(|d| matches!(d.kind, Kind::Move { .. })) else { return Vec::new() };
    let used = keys_in(app, &mut d, ctx);
    app.dialog = Some(d);
    used
}

fn keys_in(app: &mut SolveApp, d: &mut Dialog, ctx: &egui::Context) -> Vec<usize> {
    let mut used = Vec::new();
    let (down, idle) = ctx.input(|i| (i.pointer.primary_down(), !(i.pointer.any_down() || i.pointer.any_pressed() || i.pointer.any_released())));
    if typing(d) && !down {
        // Letting the button go does not take the keyboard from the number.
        if idle {
            if ctx.memory(|m| m.focused()).is_none() {
                ctx.memory_mut(|m| m.request_focus(box_id()));
            }
            if let Some(h) = &mut d.move_hold {
                h.typing = false;
            }
        } else {
            ctx.request_repaint();
        }
        return used;
    }
    let dragging = d.extra.contains_key("drag0");
    if !(down && (dragging || typing(d))) {
        return used;
    }
    let presses: Vec<_> = ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).collect());
    for (index, press) in presses.iter().enumerate() {
        let axis = match press.key {
            egui::Key::X => 0,
            egui::Key::Y => 1,
            egui::Key::Z => 2,
            _ => continue,
        };
        // A ring turns about its own axis, and in a formula the letter is typed.
        let turning = if dragging { crate::gizmo::turning(ctx, triad_id()) } else { crate::dialogs_move::value_field(d) > 2 };
        let formula = typing(d) && {
            let held = d.move_hold.clone();
            typed_text(d, held.as_ref()).is_none()
        };
        if !press.modifiers.is_none() || turning || formula {
            continue;
        }
        // Held down, the key counts once.
        if press.repeat || hold(app, d, ctx, axis) {
            used.push(index);
        }
    }
    let number = |text: &str| text.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | '('));
    if d.extra.contains_key("drag0")
        && crate::canvas::boxes_shown(ctx)
        && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(text) if number(text))))
    {
        type_over(app, d, ctx);
    }
    used
}
