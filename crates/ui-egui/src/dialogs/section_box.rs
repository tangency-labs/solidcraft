//! Section Analysis cut to a box: everything outside it is hidden (`inspect.section`'s `box`).
//! The box starts around the parts picked, or the whole design, and its six sides are then moved
//! one by one, in their fields or by their arrows in the view. It is made of the section's own
//! slices, so a section of three slices square to each other opens here again.
//!
//! The box is the bodies' exact one, which can take long to measure the first time, so it is
//! measured beside the window.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::cmd::{BOX_SPACE_MM, box_around, box_holds_a_part, saved_section_box};
use solidcraft_engine::doc::SavedSectionPlane;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::{SLICE_MIN_MM, SectionPlane, Session};

use super::tool_body::{ToolBody, render};
use super::{Dialog, Kind, Sel, SolveApp, sels};
use crate::selection::{BODIES, SelInput, SelectionExt};
use crate::tool_form::{Control, Field};
use crate::viewport::Proj;

/// The box's axes, in the order of its sides.
const AXES: [(&str, Vec3); 3] = [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)];

/// How long the window waits before it looks for an answer from beside it.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(30);

/// Work done beside the window: what it is for, and its answer once there is one.
#[derive(Clone, Debug)]
struct Job<K, T> {
    of: K,
    answer: Arc<OnceLock<T>>,
}

impl<K, T: Send + Sync + 'static> Job<K, T> {
    fn start(name: &str, of: K, work: impl FnOnce() -> T + Send + 'static) -> Job<K, T> {
        let answer = Arc::new(OnceLock::new());
        let (there, work) = (answer.clone(), Arc::new(Mutex::new(Some(work))));
        let run = move || {
            let work = work.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(work) = work {
                let _ = there.set(work());
            }
        };
        // The browser has no threads, and a machine may have none left: it is done here then.
        #[cfg(not(target_arch = "wasm32"))]
        if std::thread::Builder::new().name(name.into()).spawn(run.clone()).is_err() {
            run();
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = name;
            run();
        }
        Job { of, answer }
    }
}

/// What decides whether the box shows a part: its sides, the design and what is hidden in it.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    bounds: Aabb3,
    revision: u64,
    visibility: solidcraft_engine::doc::Visibility,
}

/// The selection and the side fields when measurement began. Typing and dragging can change
/// individual fields while the exact bounds are being measured.
#[derive(Clone, Debug)]
struct Fit {
    names: Vec<String>,
    sides: [[String; 2]; 3],
}

/// The box of an open Section Analysis window, and the window's choice between it and a plane.
#[derive(Clone, Debug)]
pub struct Form {
    /// The window cuts to the box, not by its plane.
    on: bool,
    /// The inputs of the choice not on show: the box's parts, or the plane's references.
    other: Vec<SelInput>,
    /// How far the box stands off its parts, as typed.
    pub(crate) space: String,
    /// Where the box starts and ends along X, Y and Z, as typed.
    pub(crate) sides: [[String; 2]; 3],
    /// The parts the sides were last put around (none named: the whole design); `None` before
    /// there are any sides.
    around: Option<Vec<String>>,
    /// The space the sides have now (mm).
    spaced: f64,
    /// The parts being measured.
    fit: Option<Job<Fit, Result<Aabb3, String>>>,
    /// Whether the box shows a part, worked out for the box it names.
    look: Option<Job<Seen, bool>>,
    /// Why the box can't go around the parts picked.
    problem: Option<String>,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            on: false,
            other: vec![SelInput::new("section.box_around", BODIES, true).tip("section.box_around_tip")],
            space: format!("{BOX_SPACE_MM} mm"),
            sides: Default::default(),
            around: None,
            spaced: BOX_SPACE_MM,
            fit: None,
            look: None,
            problem: None,
        }
    }
}

impl Form {
    /// The form of a new window: by a plane, with the usual space in the design's unit.
    pub(super) fn new(s: &Session) -> Box<Form> {
        let space = crate::length_input::precise(&s.doc, BOX_SPACE_MM);
        let spaced = space_of(s, &space).unwrap_or(BOX_SPACE_MM);
        Box::new(Form { space, spaced, ..Form::default() })
    }

    /// Whether the window cuts to the box, not by its plane.
    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// The box as its fields say, or why they make none.
    pub(crate) fn bounds(&self, s: &Session) -> Result<Aabb3, String> {
        if self.around.is_none() {
            return Err(tr!("section.box_measuring").into());
        }
        let mut b = [[0.0; 2]; 3];
        for (side, text) in b.iter_mut().flatten().zip(self.sides.iter().flatten()) {
            *side = crate::length_input::eval(&s.doc, text, ValueKind::Length).map_err(|e| e.to_string())?;
        }
        let [[x0, x1], [y0, y1], [z0, z1]] = b;
        check_sides(s, Aabb3 { min: Vec3::new(x0, y0, z0), max: Vec3::new(x1, y1, z1) })
    }

    /// Apply a spacing change in full or leave all six sides and the previous spacing intact.
    fn with_space(&self, s: &Session) -> Result<(Aabb3, f64), String> {
        let space = space_of(s, &self.space).ok_or_else(|| tr!("section.box_space_wrong").to_string())?;
        let b = self.bounds(s)?;
        let adjusted = if space == self.spaced { b } else { check_sides(s, b.inflated(space - self.spaced))? };
        Ok((adjusted, space))
    }

    /// Write `b` into the fields of its sides.
    fn put(&mut self, s: &Session, b: &Aabb3) {
        let (from, to): ([f64; 3], [f64; 3]) = (b.min.into(), b.max.into());
        for ((side, from), to) in self.sides.iter_mut().zip(from).zip(to) {
            *side = [from, to].map(|v| crate::length_input::precise(&s.doc, v));
        }
    }

    /// Whether the box is known to show no part.
    fn empty(&self, s: &Session) -> bool {
        let told = self.look.as_ref().filter(|job| job.answer.get() == Some(&false));
        told.is_some_and(|job| self.bounds(s).is_ok_and(|b| b == job.of.bounds))
    }

    /// Keep the sides around the parts `names`: they are measured again when the parts change. Then see
    /// whether the box shows a part, once it is `resting`. Whether an answer is still awaited.
    fn follow(&mut self, s: &Session, names: &[String], resting: bool) -> bool {
        if let Some(job) = self.fit.take_if(|job| job.answer.get().is_some())
            && job.of.names == names
        {
            match job.answer.get() {
                Some(Ok(b)) => {
                    let edited = std::mem::take(&mut self.sides);
                    self.spaced = space_of(s, &self.space).unwrap_or(self.spaced);
                    self.put(s, &b.inflated(self.spaced));
                    let changes = job.of.sides.into_iter().flatten().zip(edited.into_iter().flatten());
                    for (side, (before, now)) in self.sides.iter_mut().flatten().zip(changes) {
                        if now != before {
                            *side = now;
                        }
                    }
                }
                Some(Err(why)) => self.problem = Some(why.clone()),
                None => {}
            }
            self.around = Some(job.of.names);
        }
        if self.fit.is_none() && self.around.as_deref() != Some(names) {
            self.problem = None;
            match s.section_box_parts(names) {
                Ok(parts) if parts.is_empty() => self.problem = Some(tr!("section.box_empty").into()),
                Ok(parts) => {
                    let fit = Fit { names: names.to_vec(), sides: self.sides.clone() };
                    self.fit = Some(Job::start("section box", fit, move || box_around(&parts).map_err(|e| e.to_string())));
                }
                Err(why) => self.problem = Some(why.to_string()),
            }
            if self.problem.is_some() {
                self.around = Some(names.to_vec());
            }
        }
        if resting
            && self.fit.is_none()
            && self.look.as_ref().is_none_or(|job| job.answer.get().is_some())
            && let Ok(bounds) = self.bounds(s)
            && !self.look.as_ref().is_some_and(|job| job.of.bounds == bounds && job.of.revision == s.revision && job.of.visibility == s.visibility)
            && let Ok(parts) = s.section_box_parts(&[])
        {
            let seen = Seen { bounds, revision: s.revision, visibility: s.visibility.clone() };
            self.look = Some(Job::start("section box parts", seen, move || box_holds_a_part(&parts, &bounds)));
        }
        self.fit.is_some() || self.look.as_ref().is_some_and(|job| job.answer.get().is_none())
    }
}

/// The same minimum gap applies to a typed side and to a change in spacing.
fn check_sides(s: &Session, b: Aabb3) -> Result<Aabb3, String> {
    let size: [f64; 3] = b.size().into();
    if size.into_iter().all(|length| length >= SLICE_MIN_MM - 1e-9) {
        Ok(b)
    } else {
        Err(tr!("section.box_sides", least = &crate::length_input::shown(&s.doc, SLICE_MIN_MM)))
    }
}

/// The space typed, when it is a length of 0 or more.
fn space_of(s: &Session, text: &str) -> Option<f64> {
    crate::length_input::eval(&s.doc, text, ValueKind::Length).ok().filter(|v| (0.0..1e9).contains(v))
}

/// Whether the window is a Section Analysis cut to a box.
pub(crate) fn on(kind: &Kind) -> bool {
    matches!(kind, Kind::Section { to_box, .. } if to_box.on)
}

/// Whether the window is a Section Analysis cut by a plane.
pub(crate) fn by_plane(kind: &Kind) -> bool {
    matches!(kind, Kind::Section { to_box, .. } if !to_box.on)
}

/// Cut to the box (`on`) or by the plane. Each keeps its picks and values while the other shows.
pub(crate) fn choose(s: &Session, d: &mut Dialog, on: bool) {
    let Kind::Section { to_box, .. } = &mut d.kind else { return };
    if to_box.on == on {
        return;
    }
    to_box.on = on;
    std::mem::swap(&mut d.inputs, &mut to_box.other);
    // The parts selected when the window opened are the ones to look at: a plane takes no body.
    if on
        && to_box.around.is_none()
        && let (Some(selected), Some(input)) = (&d.preselection, d.inputs.first_mut())
        && input.items.is_empty()
    {
        input.items = parts_of(s, &selected.items);
    }
    d.active = 0;
    d.error = None;
    d.refused = None;
    d.listed = None;
    d.list_hover = None;
    if !on {
        super::section::sync_list(d);
    }
}

/// The bodies among `items`, those of a component with everything inside it, each once.
fn parts_of(s: &Session, items: &[Sel]) -> Vec<Sel> {
    let mut out: Vec<Sel> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        let names = match item {
            Sel::Body { name } => vec![name.clone()],
            Sel::Occurrence { path } if !path.is_empty() => s.occurrence_bodies(path, true).unwrap_or_default(),
            _ => Vec::new(),
        };
        out.extend(names.into_iter().filter(|name| seen.insert(name.clone())).map(|name| Sel::Body { name }));
    }
    out
}

/// The window's box, taken out to be put into a window that starts by a plane again.
pub(super) fn taken(s: &Session, d: &mut Dialog) -> Box<Form> {
    choose(s, d, false);
    match &mut d.kind {
        Kind::Section { to_box, .. } => std::mem::take(to_box),
        _ => Form::new(s),
    }
}

/// Open the window on the box `b`, a section on show or saved: its sides as they are, around no
/// part in particular. The window keeps the plane it was opened on for the other choice.
pub(super) fn open(s: &Session, d: &mut Dialog, b: &Aabb3) {
    choose(s, d, true);
    if let Some(input) = d.inputs.first_mut() {
        input.items.clear();
    }
    if let Kind::Section { to_box, .. } = &mut d.kind {
        to_box.put(s, b);
        (to_box.around, to_box.fit, to_box.look, to_box.problem) = (Some(Vec::new()), None, None, None);
    }
}

/// The box the section on show is, if the window can open it as one: planes that follow a
/// reference stay planes there, as a box would let go of what they follow.
pub(super) fn on_show(s: &Session) -> Option<Aabb3> {
    s.section_box().filter(|_| s.section_sources.is_empty())
}

/// The box the planes of a saved section are, as [`on_show`] tells it of the section on show.
pub(super) fn of_saved(planes: &[SavedSectionPlane]) -> Option<Aabb3> {
    saved_section_box(planes).filter(|_| planes.iter().all(|p| p.attachment.is_none()))
}

/// Whether the section has a plane the box does not take the place of: a box uses all six, so
/// only the plane, or the box, the window was opened to edit makes room for it.
fn blocked(s: &Session, edit: Option<u64>) -> bool {
    let edits_a_box = edit.is_some() && on_show(s).is_some();
    !edits_a_box && s.section.iter().chain(&s.section_hidden).any(|c: &SectionPlane| Some(c.id) != edit)
}

/// The parameters of `inspect.section` for the window's box; a `preview` shows the sides as they
/// are while the parts picked are still being measured.
pub(super) fn params(s: &Session, d: &Dialog, preview: bool) -> Result<Value, String> {
    let Kind::Section { to_box, hatch, edit, .. } = &d.kind else { return Err(tr!("section.box_measuring").into()) };
    if !preview && to_box.fit.is_some() {
        return Err(tr!("section.box_measuring").into());
    }
    if !preview && let Some(why) = &to_box.problem {
        return Err(why.clone());
    }
    let b = if preview { to_box.bounds(s)? } else { to_box.with_space(s)?.0 };
    let (min, max): ([f64; 3], [f64; 3]) = (b.min.into(), b.max.into());
    let mut p = json!({"box": {"min": min, "max": max}, "hatch": hatch});
    if blocked(s, *edit) {
        // The command says what to do about the planes in the way.
        p["add"] = json!(true);
    }
    Ok(p)
}

/// The choice at the top of the window, above the picks it decides.
pub(super) fn mode_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let Kind::Section { to_box, .. } = &d.kind else { return };
    let mut by = usize::from(to_box.on);
    render(
        host,
        [Field::segments(
            "section_by",
            "ui.split_body.cut_with",
            &mut by,
            &["ui.plane", "ui.box"],
            &["dialog:section_by:plane", "dialog:section_by:box"],
        )],
    );
    choose(&app.session, d, by == 1);
}

/// The box's own rows: the space, where each side lies, and what is wrong with it, if anything.
pub(super) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let s = &app.session;
    let names = sels(d, 0).body_names();
    let Kind::Section { to_box: form, edit, .. } = &mut d.kind else { return false };
    if form.follow(s, &names, !crate::tool_modifiers::manipulator_dragging()) {
        host.request_frame_after(LOOK_AGAIN);
    }
    let labels = AXES.map(|(axis, _)| [tr!("section.box_from", axis = axis), tr!("section.box_to", axis = axis)]);
    let mut fields = vec![Field::expr("section_space", "section.box_space", &mut form.space, "").with_help(tr!("section.box_space_help"))];
    for (((axis, _), [from, to]), [from_name, to_name]) in AXES.iter().zip(&mut form.sides).zip(&labels) {
        let sides = Control::Pair { label: axis, values: [from, to], axes: ["", tr!("section.box_until")], names: Some([from_name, to_name]) };
        fields.push(Field::control(axis, sides));
    }
    let enter = render(host, fields);
    let mut fit = false;
    if blocked(s, *edit) {
        render(host, [Field::hint("section_box_full", &tr!("section.box_full", planes = &solidcraft_engine::view::MAX_SECTION_PLANES.to_string()))]);
    } else if let Some(why) = &form.problem {
        render(host, [Field::hint("section_box_problem", why)]);
    } else if form.fit.is_some() {
        render(host, [Field::hint("section_box_measuring", tr!("section.box_measuring"))]);
    } else {
        match form.with_space(s) {
            Err(why) => {
                render(host, [Field::hint("section_box_sides", &why)]);
            }
            Ok((b, space)) if space != form.spaced => {
                form.put(s, &b);
                form.spaced = space;
                host.request_repaint();
            }
            Ok(_) if form.empty(s) => {
                host.note([
                    Field::hint("section_box_empty", tr!("section.box_empty")),
                    Field::action("section_box_fit", tr!("section.box_fit"), true, &mut fit),
                ]);
            }
            Ok(_) => {}
        }
    }
    if fit {
        fit_to_all(d);
        host.request_repaint();
    }
    enter
}

/// Put the box around the whole design again.
fn fit_to_all(d: &mut Dialog) {
    if let Some(input) = d.inputs.first_mut() {
        input.items.clear();
    }
    d.listed = None;
    if let Kind::Section { to_box, .. } = &mut d.kind {
        (to_box.around, to_box.fit, to_box.look) = (None, None, None);
    }
}

/// How long a side's arrow is and how near its stem takes the pointer, in points.
const ARROW: f32 = 34.0;
const REACH: f32 = 7.0;

/// One side's arrow in the view: its axis, which end it is, and its foot and tip on screen.
struct Arrow {
    axis: usize,
    end: usize,
    at: Vec3,
    foot: egui::Pos2,
    tip: egui::Pos2,
}

/// The box in the view: its edges (Show Planes hides them), and an arrow out of each side that
/// moves that side alone. A side seen along its arrow has none. A side stops before the opposite
/// one.
pub(crate) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let s = &app.session;
    let planes_shown = d.extra.get("planes_hidden").and_then(Value::as_bool) != Some(true);
    let Kind::Section { to_box: form, edit, .. } = &mut d.kind else { return };
    if blocked(s, *edit) {
        return;
    }
    let Ok(b) = form.bounds(s) else { return };
    let (lowest, highest): ([f64; 3], [f64; 3]) = (b.min.into(), b.max.into());
    let t = solidcraft_theme::Tokens::get();
    // The point at 0 or 1 of the box along each axis, or half way.
    let at = |f: [f64; 3]| b.point_at_fractions(f.into());
    if planes_shown {
        let ink = egui::Stroke::new(1.2, t.text.gamma_multiply(0.43));
        for axis in 0..3 {
            for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let end = |along: f64| {
                    let mut f = [u, v, along];
                    f.rotate_left(2 - axis);
                    proj.to_screen(at(f))
                };
                if let (Some(a), Some(b)) = (end(0.0), end(1.0)) {
                    painter.line_segment([a, b], ink);
                }
            }
        }
    }
    let half_height = app.cam.half_height();
    let long = f64::from(ARROW) * 2.0 * half_height / f64::from(proj.rect.height().max(1.0));
    let arrows: Vec<Arrow> = (0..3)
        .flat_map(|axis| [(axis, 0), (axis, 1)])
        .filter_map(|(axis, end)| {
            let mut f = [0.5; 3];
            f[axis] = end as f64;
            let (at, out) = (at(f), if end == 0 { -AXES[axis].1 } else { AXES[axis].1 });
            let (foot, tip) = (proj.to_screen(at)?, proj.to_screen(at + out * long)?);
            ((tip - foot).length() > ARROW * 0.3).then_some(Arrow { axis, end, at, foot, tip })
        })
        .collect();
    // The pointer belongs to the arrow nearest to it.
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| !crate::place_gizmo::drawn_at(*p));
    let off = |a: &Arrow, p: egui::Pos2| crate::canvas::to_segment(p, a.foot, a.tip);
    let nearest = pointer.and_then(|p| {
        let (i, far) = arrows.iter().map(|a| off(a, p)).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
        (far <= REACH).then_some((i, p))
    });
    let (mut moved, mut held) = (None, false);
    for (i, a) in arrows.iter().enumerate() {
        let area = match nearest {
            Some((n, p)) if n == i => egui::Rect::from_center_size(p, egui::Vec2::splat(2.0 * REACH)),
            Some(_) => egui::Rect::NOTHING,
            None => egui::Rect::from_center_size(a.tip, egui::Vec2::splat(2.0 * REACH)),
        };
        let id = egui::Id::unique(("sc_section_box", a.axis, a.end));
        let r = crate::motion::handle(ui, area, id, egui::Sense::DRAG);
        held |= r.dragged() || r.drag_stopped();
        let axis = AXES[a.axis].1;
        let (from, to) = (lowest[a.axis], highest[a.axis]);
        let now = if a.end == 0 { from } else { to };
        // How far the press was from the side along its axis: the drag keeps that gap.
        let (grab, going) = (id.with("grab"), id.with("going"));
        if r.drag_started() {
            let press = ui.input(|i| i.pointer.press_origin()).or(r.interact_pointer_pos());
            let gap = press.and_then(|p| crate::canvas::along(proj, p, a.at, axis)).unwrap_or(0.0);
            ui.data_mut(|m| {
                m.insert_temp(grab, gap);
                m.insert_temp(going, false);
            });
        }
        if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
            && (ui.data(|m| m.get_temp::<bool>(going)) == Some(true) || ui.input(|i| i.pointer.press_origin() != Some(p)))
            && let Some(v) = crate::canvas::along(proj, p, a.at, axis)
        {
            ui.data_mut(|m| m.insert_temp(going, true));
            crate::tool_modifiers::set_manipulator_dragging(true);
            let at = now + v - ui.data(|m| m.get_temp::<f64>(grab)).unwrap_or(0.0);
            let step = crate::canvas::snap_step(half_height, crate::canvas::grid_draw_context(app, proj));
            let free = crate::tool_modifiers::manipulator_free();
            let at = if free { at } else { (at / step).round() * step };
            // It stops before the opposite side.
            let stop = if a.end == 0 { to - SLICE_MIN_MM } else { from + SLICE_MIN_MM };
            let stopped = if a.end == 0 { at > stop } else { at < stop };
            let text = if stopped {
                crate::length_input::precise(&s.doc, stop)
            } else if free {
                crate::length_input::precise(&s.doc, at)
            } else {
                crate::canvas::format_len_triad_drag(&s.doc, at, step, app.preferences.length_decimals)
            };
            if at.is_finite() {
                moved = Some((a.axis, a.end, text, p));
            }
        }
        crate::scenario::publish_handle(&format!("section_box_{}_{}", AXES[a.axis].0, ["from", "to"][a.end]), a.tip);
        let hot = r.hovered() || r.dragged();
        let ink = if hot { t.accent } else { t.manipulator };
        crate::canvas::arrow_wide(painter, a.foot, a.tip, ink, 2.0);
        if hot {
            painter.circle_stroke(a.tip, 8.0, egui::Stroke::new(1.5, ink));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }
    if let Some((axis, end, text, p)) = moved {
        crate::canvas::note_at(painter, p, &format!("{} {text}", AXES[axis].0));
        form.sides[axis][end] = text;
    }
    if held {
        // A click in the view gives the form's first value the keyboard. That is the space here,
        // and the next number typed is not meant for it.
        d.restore_value_focus = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finishing_a_fit_updates_only_sides_left_alone_since_it_started() {
        let s = Session::default();
        let mut form = Form::new(&s);
        form.around = Some(vec!["First".into()]);
        form.put(&s, &Aabb3 { min: Vec3::ZERO, max: Vec3::new(10.0, 10.0, 10.0) });
        let names = vec!["Second".to_string()];
        let answer = Arc::new(OnceLock::new());
        form.fit = Some(Job { of: Fit { names: names.clone(), sides: form.sides.clone() }, answer: answer.clone() });
        form.sides[0][0] = "2 cm".into();
        form.sides[2][1] = "42 mm".into();
        assert!(form.follow(&s, &names, false));
        answer.set(Ok(Aabb3 { min: Vec3::new(20.0, 20.0, 20.0), max: Vec3::new(30.0, 30.0, 30.0) })).unwrap();
        assert!(!form.follow(&s, &names, false));
        assert_eq!(form.sides[0][0], "2 cm");
        let b = form.bounds(&s).unwrap();
        assert_eq!(b.min, Vec3::new(20.0, 15.0, 15.0));
        assert_eq!(b.max, Vec3::new(35.0, 35.0, 42.0));
    }
}
