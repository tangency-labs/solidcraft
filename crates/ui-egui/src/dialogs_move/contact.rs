//! Translate's Stop at contact: one component moves along the typed distances until one of its
//! bodies first comes within the clearance of another body. The dialog only fills in
//! `occurrence.move`'s `until_contact` and reads the reply. The command finds the stop, on the
//! preview's worker and beside the window on OK, so the window never waits for the search. The
//! browser runs both on the window's own thread, so the option is not available there.

use super::{
    Kind, MoveConstraint, OBJECT_BODIES, Step, TRANSLATE, captures, chain, constraint, copies, expanded_placements, is_grounded, items, move_len,
    object, placements, step, transform,
};
use crate::SolveApp;
use crate::dialogs::Dialog;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::{Content, Field};
use cad_geom::affine;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::doc::{Mat, is_identity};
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_text::{format, tr_by_id};

const STOP: &str = "stop_at_contact";
const CLEARANCE: &str = "stop_clearance";
/// The Move Type chosen while the stop is still looked for ([`type_after`]).
const NEXT_TYPE: &str = "type_after_stop";
/// The Direction chosen while the stop is still looked for ([`direction_after`]).
const NEXT_DIRECTION: &str = "direction_after_stop";
/// The options Apply keeps for the next component, as it keeps Create Copy.
pub(crate) const KEPT: [&str; 2] = [STOP, CLEARANCE];
/// How close to the stop the search ends (mm).
const TOLERANCE: f64 = 0.001;

/// What the command says of a move until contact, with the components the bodies are in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Outcome {
    clearance: f64,
    travel: f64,
    requested: f64,
    /// The moving body and the body that stops it.
    stopped_by: Option<[String; 2]>,
    /// The component of the body that stops it, or that body when it is in none.
    stop: String,
    touching: Vec<String>,
    overlapping: Vec<String>,
    unchecked: Vec<String>,
}

impl Outcome {
    /// Reads an `occurrence.move` reply; `None` when it did not move until contact. `s` is the
    /// design before or after the move, which renames nothing.
    fn read(s: &Session, clearance: f64, reply: &Value) -> Option<Self> {
        let reply = reply.get("until_contact").filter(|u| u.is_object())?;
        let frames = s.doc.body_frames(&s.model.state());
        let part = |body: &str| {
            let path = frames.iter().find(|(name, ..)| name == body).map(|(_, _, path, _)| path).filter(|path| !path.is_empty());
            path.map_or_else(|| body.to_string(), |path| solidcraft_engine::doc::project::path_label(&s.doc, path))
        };
        let body = |pair: &Value, key: &str| pair.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let parts = |key: &str| {
            let mut out: Vec<String> = Vec::new();
            for pair in reply.get(key).and_then(Value::as_array).into_iter().flatten() {
                let part = part(&body(pair, "b"));
                if !out.contains(&part) {
                    out.push(part);
                }
            }
            out
        };
        let stopped_by = reply.get("stopped_by").filter(|pair| pair.is_object()).map(|pair| [body(pair, "a"), body(pair, "b")]);
        Some(Self {
            clearance,
            travel: reply.get("travel_mm")?.as_f64()?,
            requested: reply.get("requested_mm")?.as_f64()?,
            stop: stopped_by.as_ref().map(|[_, b]| part(b)).unwrap_or_default(),
            stopped_by,
            touching: parts("touching_at_start"),
            overlapping: parts("overlapping_at_start"),
            unchecked: parts("unchecked"),
        })
    }

    /// Where the move ends: how far it went and what stopped it.
    fn summary(&self, app: &SolveApp) -> String {
        let length = |mm: f64| crate::prefs::show_mm(app, mm, 1);
        let (travel, requested, clearance) = (length(self.travel), length(self.requested), length(self.clearance));
        if self.stopped_by.is_none() {
            format("move.stop_free", &[("requested", &requested)])
        } else if self.travel <= TOLERANCE {
            format("move.stop_blocked", &[("part", &self.stop)])
        } else if self.clearance > 0.0 {
            format("move.stop_clear_of", &[("travel", &travel), ("requested", &requested), ("clearance", &clearance), ("part", &self.stop)])
        } else {
            format("move.stop_touches", &[("travel", &travel), ("requested", &requested), ("part", &self.stop)])
        }
    }

    /// What the command left out of the search or let pass, each a message.
    fn warnings(&self) -> Vec<(&'static str, String)> {
        // The body that stops it where it starts is named already.
        let touching: Vec<String> = self.touching.iter().filter(|part| self.travel > TOLERANCE || **part != self.stop).cloned().collect();
        [("move.stop_touching", &touching), ("move.stop_overlapping", &self.overlapping), ("move.stop_unchecked", &self.unchecked)]
            .into_iter()
            .filter(|(_, parts)| !parts.is_empty())
            .map(|(id, parts)| (id, format(id, &[("parts", &parts.join(", "))])))
            .collect()
    }
}

/// The stop a preview found, with the design and the move it was found for: the preview keeps the
/// last one until the next is found, so a reader can tell which inputs it answers.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Previewed {
    /// [`Session::revision`] of the design it was found on.
    revision: u64,
    /// `occurrence.move`'s parameters.
    asked: Value,
    outcome: Outcome,
}

impl Previewed {
    /// What previewing `cmds` on `s` found, when one of them moves until contact.
    pub(crate) fn of_preview(s: &Session, cmds: &[(String, Value)], replies: &[Value]) -> Option<Self> {
        cmds.iter().zip(replies).filter(|((id, _), _)| id == "occurrence.move").find_map(|((_, asked), reply)| {
            let clearance = asked.get("until_contact")?.get("clearance")?.as_f64()?;
            Some(Self { revision: s.revision, asked: asked.clone(), outcome: Outcome::read(s, clearance, reply)? })
        })
    }

    /// The body of the moved component that limits the move, when something stops it.
    pub(crate) fn limiting_body(&self) -> Option<&str> {
        self.outcome.stopped_by.as_ref().map(|[mover, _]| mover.as_str())
    }

    /// Whether it was found for the move `asked` on the design as it is now.
    fn answers(&self, app: &SolveApp, asked: &Value) -> bool {
        self.revision == app.session.revision && self.asked == *asked
    }

    /// The part of the translation asked for that the component went.
    fn travelled(&self) -> Option<Mat> {
        let whole: [f64; 3] = serde_json::from_value(self.asked.get("translate")?.clone()).ok()?;
        affine::translation(Vec3::ZERO.lerp(whole.into(), self.outcome.travel / self.outcome.requested).into()).ok()
    }
}

/// Whether the form has the option: Translate, but not in an edited Move feature, which moves bodies.
fn offered(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { mode: TRANSLATE, .. }) && d.editing.is_none()
}

fn ticked(d: &Dialog) -> bool {
    d.extra.get(STOP).and_then(Value::as_bool).unwrap_or(false)
}

/// Whether bodies are what the dialog moves.
fn moves_bodies(d: &Dialog) -> bool {
    let picks = items(d, 0);
    if picks.is_empty() { object(d) == OBJECT_BODIES } else { picks.iter().any(|s| !matches!(s, Sel::Occurrence { .. })) }
}

/// Why the move can't stop at contact: the search needs a thread beside the window, and the
/// command moves one free component, from where it stands, and captures it.
pub(super) fn unavailable(app: &SolveApp, d: &Dialog) -> Option<&'static str> {
    if cfg!(target_arch = "wasm32") {
        return Some("move.stop_needs_desktop");
    }
    if moves_bodies(d) {
        return Some("move.stop_needs_component");
    }
    if copies(d) {
        return Some("move.stop_not_copy");
    }
    let places = placements(d);
    if places.len() > 1 {
        return Some("move.stop_one_component");
    }
    if !matches!(constraint(app, d), MoveConstraint::Free) || expanded_placements(app, &places).len() > 1 {
        return Some("move.stop_joined");
    }
    if chain(d).is_some() {
        return Some("move.stop_moved_before");
    }
    (!captures(d)).then_some("move.stop_needs_capture")
}

/// Whether the open move stops at contact: ticked, with one component that can.
pub(super) fn active(app: &SolveApp, d: &Dialog) -> bool {
    offered(d) && ticked(d) && !placements(d).is_empty() && unavailable(app, d).is_none()
}

fn clearance(app: &SolveApp, d: &Dialog) -> Result<f64, String> {
    let text = d.extra.get(CLEARANCE).and_then(Value::as_str).unwrap_or_default();
    crate::length_input::no_definition(text, tr_by_id("move.stop_clearance"))?;
    let mm = move_len(app, d, text)?;
    if mm < 0.0 { Err(tr_by_id("dialog.clearance_invalid").to_string()) } else { Ok(mm) }
}

/// What OK runs for the solid.move parameters `p`: Capture Position for whatever is pending, then
/// the component until contact, which captures itself. The other way round, an earlier move of the
/// component left pending would go into its placement as numbers, without the parameters it follows.
pub(super) fn commands(app: &SolveApp, d: &Dialog, p: &Value) -> Result<Vec<(String, Value)>, String> {
    let clearance = clearance(app, d)?;
    let m = transform(app, d, p)?;
    let mut out = Vec::new();
    if !app.session.uncaptured_moves().is_empty() || app.session.uncaptured_joint_count() > 0 {
        out.push(("component.capture_position".to_string(), json!({})));
    }
    if !is_identity(&m)
        && let Some(path) = placements(d).first()
        && let Some(&occurrence) = path.last()
    {
        let mut params = json!({
            "occurrence": occurrence,
            "path": path,
            "space": "world",
            "translate": [m[3][0], m[3][1], m[3][2]],
            "until_contact": {"clearance": clearance, "tolerance": TOLERANCE},
        });
        if is_grounded(app, occurrence) {
            params["move_grounded"] = json!(true);
        }
        out.push(("occurrence.move".to_string(), params));
    }
    Ok(out)
}

/// The stop the preview shows, while the dialog stops at contact. Until the stop for changed
/// inputs is found, it is the one found last.
fn shown(app: &SolveApp, d: &Dialog) -> Option<Previewed> {
    if !active(app, d) {
        return None;
    }
    serde_json::from_value(app.preview.report.clone()?).ok()
}

/// The parameters of the move until contact the inputs ask for now, as the preview runs it.
fn asked(app: &SolveApp, d: &Dialog) -> Option<Value> {
    if !active(app, d) {
        return None;
    }
    let cmds = crate::dialogs::preview_commands(app, d).ok()?;
    cmds.into_iter().find(|(id, _)| id == "occurrence.move").map(|(_, params)| params)
}

/// The stop found for the inputs as they are now.
fn found(app: &SolveApp, d: &Dialog) -> Option<Previewed> {
    let asked = asked(app, d)?;
    shown(app, d).filter(|stop| stop.answers(app, &asked))
}

/// Whether the stop for the inputs as they are now is still looked for. Inputs that make no move,
/// and a move the command refused, have none to wait for. A preview without a stop is the plain
/// move's, from before the option was ticked: the search has yet to start.
fn searching(app: &SolveApp, d: &Dialog) -> bool {
    let Some(asked) = asked(app, d) else { return false };
    shown(app, d).map_or_else(|| !matches!(app.preview.answer(), Some(Err(_))), |stop| !stop.answers(app, &asked))
}

/// Where the preview draws the component: moved as far as the command found, not all the way.
/// While the stop for changed inputs is looked for, that is still the one found last.
pub(super) fn drawn(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    shown(app, d)?.travelled()
}

/// How far the inputs as they are now move the component, once that is found.
pub(super) fn reached(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    found(app, d)?.travelled()
}

/// The Move Type chosen while the stop was still looked for, which the form shows meanwhile.
pub(super) fn type_chosen(d: &Dialog) -> Option<usize> {
    chosen(d, NEXT_TYPE)
}

/// The Direction chosen while the stop was still looked for, as [`type_chosen`].
pub(super) fn direction_chosen(d: &Dialog) -> Option<usize> {
    chosen(d, NEXT_DIRECTION)
}

fn chosen(d: &Dialog, key: &str) -> Option<usize> {
    d.extra.get(key).and_then(Value::as_u64).and_then(|m| usize::try_from(m).ok())
}

/// Whether the switch from Translate to the Move Type `m` has to wait: it keeps how far the
/// component went, which is not known while the stop is still looked for. `m` is then kept, and
/// the switch is made in the frame that has the stop.
pub(super) fn type_after(app: &SolveApp, d: &mut Dialog, m: usize) -> bool {
    after(app, d, NEXT_TYPE, m, TRANSLATE)
}

/// Whether the switch from Translate's Direction `current` to `choice` has to wait, as
/// [`type_after`]: it keeps how far the component went too.
pub(super) fn direction_after(app: &SolveApp, d: &mut Dialog, choice: usize, current: usize) -> bool {
    after(app, d, NEXT_DIRECTION, choice, current)
}

fn after(app: &SolveApp, d: &mut Dialog, key: &str, choice: usize, current: usize) -> bool {
    let waits = choice != current && searching(app, d);
    if waits {
        d.extra.insert(key.into(), json!(choice));
    } else {
        d.extra.remove(key);
    }
    waits
}

/// Forgets a Move Type and a Direction still waiting: one of them was switched to.
pub(super) fn clear_chosen(d: &mut Dialog) {
    d.extra.remove(NEXT_TYPE);
    d.extra.remove(NEXT_DIRECTION);
}

/// The body that stops the move the preview shows, lit in the view. The preview draws the moving
/// body that meets it lit as well ([`Previewed::limiting_body`]), so both change together when
/// the next stop is found.
pub(crate) fn highlighted(app: &SolveApp) -> Vec<Sel> {
    let stop = app.dialog.as_ref().and_then(|d| shown(app, d));
    stop.and_then(|stop| stop.outcome.stopped_by).map(|[_, name]| Sel::Body { name }).into_iter().collect()
}

/// The status line after OK: how far the component went and what stopped it, with what to check.
pub(crate) fn status(app: &SolveApp, d: &Dialog, reply: &Value) -> Option<String> {
    let o = Outcome::read(&app.session, clearance(app, d).ok()?, reply)?;
    Some(std::iter::once(o.summary(app)).chain(o.warnings().into_iter().map(|(_, text)| text)).collect::<Vec<_>>().join(" "))
}

/// The rows under Translate's distances; true when Enter was pressed in the clearance.
pub(crate) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    if !offered(d) {
        return false;
    }
    let why = unavailable(app, d).map(tr_by_id);
    let asked = ticked(d);
    let was = asked && why.is_none();
    let mut on = was;
    let help = why.unwrap_or_else(|| tr_by_id("move.stop_at_contact_hint"));
    render(host, [Field::toggle(STOP, tr_by_id("move.stop_at_contact"), &mut on).enabled(why.is_none()).with_help(help)]);
    if on != was {
        d.extra.insert(STOP.into(), json!(on));
    }
    if let Some(why) = why {
        if asked {
            // It was ticked for other picks: the whole distance is moved now.
            render(host, [Field::warning("stop_unavailable", why)]);
        } else if !moves_bodies(d) {
            host.show([Field::content("stop_unavailable", Content::Note(why))]);
        }
        return false;
    }
    if !on {
        return false;
    }
    let mut clearance = d.extra.get(CLEARANCE).and_then(Value::as_str).map_or_else(|| super::length(app, 0.0), str::to_string);
    let enter =
        render(host, [Field::expr(CLEARANCE, tr_by_id("move.stop_clearance"), &mut clearance, "").with_help(tr_by_id("move.stop_clearance_hint"))]);
    d.extra.insert(CLEARANCE.into(), json!(clearance));
    if placements(d).is_empty() {
        return enter;
    }
    let still = matches!(step(app, d), Ok(Step::Made(p)) if transform(app, d, &p).is_ok_and(|m| is_identity(&m)));
    if still {
        host.note([Field::content("stop_result", Content::Note(tr_by_id("move.stop_needs_distance")))]);
    } else if searching(app, d) {
        host.note([Field::content("stop_result", Content::Note(tr_by_id("move.stop_searching")))]);
    } else if let Some(Previewed { outcome: o, .. }) = found(app, d) {
        let summary = o.summary(app);
        host.note([Field::content("stop_result", Content::Note(&summary))]);
        for (id, text) in o.warnings() {
            render(host, [Field::warning(id, &text)]);
        }
    }
    enter
}
