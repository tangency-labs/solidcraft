//! A part the modelling kernel refuses: an operation on it fails, and the kernel (`Body::smlib_refusal`)
//! says which face. Said in words where the operation fails (the feature dialog) and where the
//! part is listed (the browser), with what to do: repair the part, or look at the face.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::kernel::{IssueKind, SurfaceKind};
use solidcraft_engine::doc::{FeatureKind, Model, ModelBody, ModelState, PlaneRef, import_defects};

use crate::SolveApp;

/// The command that repairs a part (Repair Part).
pub(crate) const REPAIR: &str = "body.repair";

/// A part an operation uses that the kernel refuses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RefusedPart {
    pub body: String,
    /// The face the kernel refuses (in the body's face order), when it found one.
    pub face: Option<usize>,
    pub surface: Option<SurfaceKind>,
}

/// Whether `body` is flagged as needing repair: either the modelling kernel refused it when sent
/// there, its import report recorded [`IssueKind::NeedsRepair`], or a partial repair left
/// unresolved SMLib check failures or refusals.
pub(crate) fn needs_repair(model: &Model, body: &ModelBody) -> bool {
    body.body.smlib_refused().is_some()
        || (!body.body.is_mesh() && import_defects::body_issues(model, body).iter().any(|i| i.kind == IssueKind::NeedsRepair))
}

/// The first of `bodies` (names) flagged as needing repair in `st`, falling back to
/// `model.state()` for any name absent from `st` (e.g. when placement fails and
/// `session_world` is empty).
pub(crate) fn needs_repair_among<'a>(model: &Model, st: &ModelState, bodies: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut fallback = None;
    bodies.into_iter().find_map(|name| {
        let b = st.body(name).or_else(|| fallback.get_or_insert_with(|| model.state()).body(name))?;
        needs_repair(model, b).then(|| name.to_string())
    })
}

/// The first of `bodies` (names) the kernel refused when it was last sent there, in `st`.
pub(crate) fn refused_among<'a>(st: &ModelState, bodies: impl IntoIterator<Item = &'a str>) -> Option<RefusedPart> {
    bodies.into_iter().find_map(|name| {
        let r = st.body(name)?.body.smlib_refused()?;
        Some(RefusedPart { body: name.to_string(), face: r.face, surface: r.surface })
    })
}

/// The bodies a dialog's commands use: the ones their parameters name (targets, participants,
/// a body), the ones its picks are on, and the body its sketch lies on.
pub(crate) fn operands(app: &SolveApp, commands: &[(String, Value)], picks: &[Sel]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    };
    for (_, p) in commands {
        for key in ["targets", "participants", "bodies"] {
            for name in p.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                add(name);
            }
        }
        for key in ["body", "target"] {
            if let Some(name) = p.get(key).and_then(Value::as_str) {
                add(name);
            }
        }
        let sketch = p.get("sketch").and_then(Value::as_u64).and_then(|id| app.session.doc.feature(id));
        if let Some(FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(anchor), .. }, .. }) = sketch.map(|f| &f.kind) {
            add(&anchor.target.body);
        }
    }
    for pick in picks {
        match pick {
            Sel::Body { name } | Sel::Face { body: name, .. } | Sel::Edge { body: name, .. } => add(name),
            _ => {}
        }
    }
    out
}

/// What the dialog says: what could not be done to the part, then what is wrong with it.
/// `operation` is the command's (`join`, `cut`, `intersect`; anything else is a change).
pub(crate) fn message(part: &RefusedPart, operation: Option<&str>) -> String {
    let what = match operation {
        Some("join") => "refused.join",
        Some("cut") => "refused.cut",
        Some("intersect") => "refused.intersect",
        _ => "refused.change",
    };
    format!("{} {}", solidcraft_ui_text::format(what, &[("body", &part.body)]), solidcraft_ui_text::tr_by_id(why_key(part)))
}

/// What is wrong with the part, as a sentence id.
fn why_key(part: &RefusedPart) -> &'static str {
    match (part.face, part.surface) {
        (None, _) => "refused.faces_apart",
        (Some(_), Some(SurfaceKind::Plane)) => "refused.face_flat",
        (Some(_), Some(SurfaceKind::Cylinder | SurfaceKind::Cone)) => "refused.face_curved",
        (Some(_), Some(SurfaceKind::Sphere | SurfaceKind::Torus)) => "refused.face_rounded",
        (Some(_), Some(SurfaceKind::Freeform) | None) => "refused.face_freeform",
    }
}

/// Ring `body`'s refused `face` in the viewport while this is called each frame.
pub(crate) fn ring(app: &mut SolveApp, body: &str, face: usize) {
    ask(app, body, face, false);
}

/// Ring `body`'s `face` for a refused-faces list's row while this is called each frame: tinted
/// through the body as well, so a hidden face (a hole's wall) shows from any side.
pub(crate) fn ring_listed(app: &mut SolveApp, body: &str, face: usize) {
    ask(app, body, face, true);
}

/// A feature's row asks for each of its faces, which can be thousands: [`next_frame`] leaves out the
/// repeats, once for all of them.
fn ask(app: &mut SolveApp, body: &str, face: usize, listed: bool) {
    app.viewport.refused_ring_next.push((body.to_string(), face, listed));
}

/// The faces asked for when the window was last drawn are the ones ringed now; a change is drawn
/// at once. Only on a frame's first pass: each pass of a frame draws the window again and asks
/// again (the asks are cleared as a drawing starts), so its last pass's asks are the ones kept.
pub(crate) fn next_frame(app: &mut SolveApp, ctx: &egui::Context) {
    if ctx.current_pass_index() > 0 {
        return;
    }
    // The app's logic can run more than once between two drawings of the window: only a
    // drawing asks for faces again, so hand over only after one, or a logic run with nothing
    // asked in between would take the ring away (it blinked while a row stayed under the pointer).
    if !std::mem::take(&mut app.viewport.refused_ring_drawn) {
        return;
    }
    let mut next = std::mem::take(&mut app.viewport.refused_ring_next);
    let mut asked = std::collections::HashSet::new();
    next.retain(|ask| asked.insert(ask.clone()));
    if next != app.viewport.refused_ring {
        app.viewport.refused_ring = next;
        ctx.request_repaint();
    }
}

/// Repair the part with the command's defaults (it says why when nothing applies). The repair
/// checks and heals the whole part, which takes seconds on a large import: it computes off the
/// window thread when it takes a while, with a Cancel, as a history change does (#34348).
pub(crate) fn repair(app: &mut SolveApp, body: &str) {
    if let Err(e) = app.run_heavy(REPAIR, json!({ "body": body })) {
        app.set_status(crate::friendly_error(REPAIR, &e), true);
    }
}

/// Frame the face the kernel refuses (ringed while the message shows). The selection is left
/// as it is: in a dialog it would become the dialog's pick.
pub(crate) fn show_face(app: &mut SolveApp, part: &RefusedPart) {
    let Some(face) = part.face else { return };
    let world = crate::open_meshing::session_world(&app.session);
    let Some(b) = world.body(&part.body) else { return };
    let mesh = b.mesh();
    let corners = mesh.tri_face.iter().zip(&mesh.triangles).filter(|(f, _)| **f as usize == face).flat_map(|(_, t)| t.iter());
    let bounds: solidcraft_engine::geom::Aabb3 = corners.filter_map(|i| mesh.positions.get(*i as usize).copied()).collect();
    if !bounds.is_empty() {
        app.frame_bounds(bounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dialog names the part and what is wrong in a CAD user's words: no kernel name, no
    /// status code.
    #[test]
    fn a_refused_part_is_named_with_what_is_wrong_with_it() {
        crate::i18n::install();
        let _english = solidcraft_ui_text::scope("en");
        let rounded = RefusedPart { body: "VALVE_COVER_01".into(), face: Some(412), surface: Some(SurfaceKind::Torus) };
        assert_eq!(message(&rounded, Some("join")), "Couldn't join to VALVE_COVER_01. One of its rounded faces can't be used for modeling.");
        let apart = RefusedPart { body: "Bracket".into(), face: None, surface: None };
        assert_eq!(message(&apart, Some("cut")), "Couldn't cut Bracket. Its faces don't meet closely enough to be used for modeling.");
        let flat = RefusedPart { body: "Plate".into(), face: Some(0), surface: Some(SurfaceKind::Plane) };
        let text = message(&flat, None);
        assert_eq!(text, "Couldn't change Plate. One of its flat faces can't be used for modeling.");
        assert!(!text.contains("SMLib") && !text.contains("SM_ERR"), "{text}");
    }

    /// A frame whose layout runs twice, the pointer on one row in the first pass and another in the
    /// second, rings the second row's face alone, never both for a frame; and the app's logic run
    /// again with no drawing in between keeps the ring (it blinked while a row stayed hovered).
    #[test]
    fn a_ring_is_what_the_last_pass_asked_for_and_stays_until_a_drawing_asks_again() {
        let mut h = crate::scenario::Harness::new();
        h.frame();
        let mut passes = 0;
        let mut output = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(h.ctx.content_rect()),
                time: Some(h.ctx.input(|input| input.time) + 1.0 / 60.0),
                ..Default::default()
            },
            |ui| {
                passes += 1;
                h.app.logic(ui.ctx());
                h.app.ui(ui);
                let first = ui.ctx().current_pass_index() == 0;
                ring(&mut h.app, "Post", if first { 1 } else { 2 });
                if first {
                    ui.ctx().request_discard("a layout re-pass with the pointer on another row");
                }
            },
        );
        output.textures_delta.clear();
        assert!(passes >= 2, "the frame must repeat its layout");
        // The next frame's logic hands the last pass's asks over: face 2 alone.
        let ctx = h.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(ctx.content_rect()), time: Some(ctx.input(|i| i.time) + 1.0 / 60.0), ..Default::default() },
            |ui| next_frame(&mut h.app, ui.ctx()),
        );
        output.textures_delta.clear();
        assert_eq!(h.app.viewport.refused_ring, vec![("Post".to_string(), 2, false)]);
        // No drawing since: another logic run hands nothing over and the ring stays.
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(ctx.content_rect()), time: Some(ctx.input(|i| i.time) + 1.0 / 60.0), ..Default::default() },
            |ui| next_frame(&mut h.app, ui.ctx()),
        );
        output.textures_delta.clear();
        assert_eq!(h.app.viewport.refused_ring, vec![("Post".to_string(), 2, false)], "no drawing asked again, so the ring stays");
    }

    /// A list's row and a part that needs repair, under the pointer in the same frame, are both
    /// ringed; only the list's ring is marked as the list's, so only it is tinted through the body
    /// and Repair Part's ring keeps its own look.
    #[test]
    fn only_a_list_s_ring_is_marked_as_the_list_s() {
        let mut h = crate::scenario::Harness::new();
        h.frame();
        ring_listed(&mut h.app, "Post", 3);
        ring(&mut h.app, "Bracket", 0);
        h.app.viewport.refused_ring_drawn = true;
        let ctx = h.ctx.clone();
        let mut output = ctx.run_ui(
            egui::RawInput { screen_rect: Some(ctx.content_rect()), time: Some(ctx.input(|i| i.time) + 1.0 / 60.0), ..Default::default() },
            |ui| next_frame(&mut h.app, ui.ctx()),
        );
        output.textures_delta.clear();
        assert_eq!(h.app.viewport.refused_ring, vec![("Post".to_string(), 3, true), ("Bracket".to_string(), 0, false)]);
    }
}
