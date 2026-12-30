//! The weld-on part at the pointer before the click: see-through where it would stand, red where it does not fit, with the other
//! places of a row, a grid or a circle and how far the face's two nearest edges are. Painted over the view as the Weld tool's
//! spot is: no body is made and no command runs. Where the part stands is worked out off the window thread, one place at a
//! time: the last one stays until the next is there.

use std::sync::{Arc, Mutex};

use cad_geom::point_layout::convex_round;
use cad_values::Vec3;
use egui::{Color32, FontId, Painter, Pos2, Shape, Stroke, pos2, vec2};
use solidcraft_engine::cmd::{WeldPartAsked, WeldPartGhosts, weld_part_ghosts, weld_part_step};
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::doc::kernel_stamp::RunsOn;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::{Hit, Proj};
use crate::{dialogs_weld_part, length_input, weld_part_sketch};

/// How far the pointer goes before the part is seated again, in points.
const STEP: f32 = 1.0;

/// The preview at the pointer, shared with the thread that works it out.
#[derive(Clone, Default)]
pub(crate) struct Hover(Arc<Mutex<Held>>);

impl std::fmt::Debug for Hover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hover")
    }
}

#[derive(Default)]
struct Held {
    /// The question being worked out.
    running: Option<Question>,
    /// The last one worked out, with its answer.
    shown: Option<(Question, Option<Arc<WeldPartGhosts>>)>,
}

/// The part and the place under the pointer.
#[derive(Clone)]
struct Question {
    /// The design's own kernel, which places the part as the click will.
    runs_on: RunsOn,
    asked: WeldPartAsked,
    world: Arc<ModelState>,
    body: String,
    face: usize,
    at: Vec3,
    picked: Vec<[f64; 3]>,
}

impl Question {
    /// The same part on the same face; its place may be another.
    fn same_part(&self, other: &Question) -> bool {
        Arc::ptr_eq(&self.world, &other.world) && self.asked == other.asked && self.picked == other.picked
    }

    /// The same question, the pointer less than [`STEP`] from where it was.
    fn answers(&self, other: &Question, proj: &Proj) -> bool {
        let moved = || Some((proj.to_screen(self.at)? - proj.to_screen(other.at)?).length());
        self.same_part(other) && self.face == other.face && self.body == other.body && moved().is_some_and(|by| by < STEP)
    }

    fn answer(&self) -> Option<WeldPartGhosts> {
        let picked: Vec<Vec3> = self.picked.iter().copied().map(Vec3::from).collect();
        weld_part_ghosts(&self.world, &self.asked, (&self.body, self.face), self.at, &picked)
    }
}

impl Hover {
    /// Works out the question that waits.
    fn work(&self) {
        let Some(question) = self.0.lock().ok().and_then(|held| held.running.clone()) else { return };
        let answer = question.runs_on.run(|| question.answer()).map(Arc::new);
        if let Ok(mut held) = self.0.lock() {
            held.running = None;
            held.shown = Some((question, answer));
        }
    }

    /// The answer to `question`, or the last one for this part while the new one is worked out.
    fn take(&self, question: Question, proj: &Proj, ctx: &egui::Context) -> Option<Arc<WeldPartGhosts>> {
        let start = {
            let mut held = self.0.lock().ok()?;
            let known = held.shown.as_ref().is_some_and(|(of, _)| of.answers(&question, proj));
            let start = !known && held.running.is_none();
            if start {
                held.running = Some(question.clone());
            }
            start
        };
        if start {
            let (hover, ctx) = (self.clone(), ctx.clone());
            let work = move || {
                hover.work();
                ctx.request_repaint();
            };
            // (in place where there are no threads: the web build, tests)
            if cfg!(test) || std::thread::Builder::new().name("weld-part-hover".into()).spawn(work).is_err() {
                self.work();
            }
        }
        let held = self.0.lock().ok()?;
        held.shown.as_ref().filter(|(of, _)| of.same_part(&question)).and_then(|(_, answer)| answer.clone())
    }
}

/// What the pointer asks for while a new part is placed; `None` before one is chosen, off a face, while a direction is picked, and where the one
/// place a layout starts from is picked already.
fn question<'a>(app: &'a SolveApp, d: &'a Dialog) -> Option<(&'a Hover, Question)> {
    let Kind::WeldPart(k) = &d.kind else { return None };
    let input = d.active_input().filter(|input| k.editing.is_none() && !k.unchosen() && input.label == dialogs_weld_part::PLACES)?;
    let Some(Hit::Face { body, index, point }) = &app.viewport.hover else { return None };
    let layout = k.layout_json(app, &d.inputs).filter(|layout| layout.is_object());
    if layout.is_some() && !input.items.is_empty() {
        return None;
    }
    let question = Question {
        runs_on: app.session.doc.runs_on.clone(),
        asked: WeldPartAsked { layout, ..weld_part_sketch::asked(app, k) },
        world: app.session.world_state().ok()?,
        body: body.clone(),
        face: *index,
        at: *point,
        picked: dialogs_weld_part::places(app, &input.items).ok()?,
    };
    Some((&k.hover, question))
}

/// Paints the part at the pointer over the view.
pub(crate) fn show(app: &SolveApp, painter: &Painter, proj: &Proj) {
    let Some((hover, question)) = app.dialog.as_ref().and_then(|d| question(app, d)) else { return };
    if let Some(ghosts) = hover.take(question, proj, painter.ctx()) {
        paint(app, painter, proj, &ghosts);
    }
}

fn paint(app: &SolveApp, painter: &Painter, proj: &Proj, ghosts: &WeldPartGhosts) {
    let t = Tokens::get();
    for part in &ghosts.parts {
        let colour = if part.fits { t.preview_add } else { t.error };
        for piece in &part.pieces {
            let seen: Option<Vec<[f64; 2]>> = piece.iter().map(|p| proj.to_screen(*p).map(|p| [f64::from(p.x), f64::from(p.y)])).collect();
            // (a corner behind the camera: no whole outline)
            let round = convex_round(&seen.unwrap_or_default());
            if round.len() > 2 {
                let round: Vec<Pos2> = round.into_iter().map(|[x, y]| pos2(x as f32, y as f32)).collect();
                painter.add(Shape::convex_polygon(round, colour.gamma_multiply(0.35), Stroke::new(1.0, colour)));
            }
        }
    }
    let Some(from) = proj.to_screen(ghosts.at) else { return };
    for (to, mm) in &ghosts.edges {
        let Some(to) = proj.to_screen(*to) else { continue };
        painter.line_segment([from, to], Stroke::new(1.0, t.text));
        painter.circle_filled(to, 2.0, t.text);
        // on a ground of its own, for it lies over the model
        let text = painter.layout_no_wrap(
            length_input::shown(&app.session.doc, weld_part_step(&app.session.doc.units, *mm)),
            FontId::proportional(t.font_label),
            t.text,
        );
        let place = egui::Rect::from_center_size(from.lerp(to, 0.5), text.size());
        painter.rect_filled(place.expand2(vec2(t.space_4, t.space_2)), t.radius_sm, t.panel);
        painter.galley(place.min, text, Color32::PLACEHOLDER);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use solidcraft_engine::Session;

    use super::*;
    use crate::Services;

    /// The question the open panel asks with the pointer at (`x`, `y`) on the top of the plate; `None` off it.
    fn over(app: &mut SolveApp, x: f64, y: f64) -> Option<Question> {
        let at = Vec3::new(x, y, 0.0);
        let world = app.session.world_state().unwrap();
        let face = world.body("Plate").unwrap().body.faces_within(at, 0.01).unwrap().first().map(|(face, _)| *face);
        app.viewport.hover = face.map(|index| Hit::Face { body: "Plate".into(), index, point: at });
        let d = app.dialog.as_ref().unwrap();
        question(app, d).map(|(_, question)| question)
    }

    /// Off the plate, 80 x 40, there is nothing. At (10, 5) the stud M8 the panel opens with stands; 2 from an edge its foot of
    /// 8 hangs over and it is red.
    #[test]
    fn weld_part_hover_is_red_where_the_foot_hangs_over() {
        let mut s = Session::default();
        let plate = json!({"length": 80, "width": 40, "height": 8, "corner": [-40, -20, -8], "operation": "new", "body_name": "Plate"});
        s.execute("solid.box", &plate).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        app.dialog = Dialog::for_command(&app, "weld.part.place");
        assert!(over(&mut app, 10.0, 5.0).is_none(), "no part is chosen yet");
        let Some(Kind::WeldPart(k)) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!() };
        k.take_first();
        assert!(over(&mut app, 60.0, 0.0).is_none());
        let there = over(&mut app, 10.0, 5.0).unwrap().answer().unwrap();
        assert!(there.parts.len() == 1 && there.parts[0].fits);
        // 20 - 5 = 15 to the upper edge, 40 - 10 = 30 to the right one
        let far: Vec<f64> = there.edges.iter().map(|(_, mm)| *mm).collect();
        assert!(far.len() == 2 && (far[0] - 15.0).abs() < 1e-6 && (far[1] - 30.0).abs() < 1e-6, "{far:?}");
        assert!(!over(&mut app, 38.0, 5.0).unwrap().answer().unwrap().parts[0].fits);
    }
}
