//! Translate's Stop at contact: one component moves along the typed distances until one of its
//! bodies first comes within the clearance of another body. The dialog only fills in
//! `occurrence.move`'s `until_contact` and reads the reply. The command finds the stop, on the
//! preview's worker and beside the window on OK, so the window never waits for the search.

use super::{
    Kind, MoveConstraint, OBJECT_BODIES, Step, TRANSLATE, captures, chain, constraint, copies, expanded_placements, is_grounded, items, len, object,
    placements, step, transform,
};
use crate::SolveApp;
use crate::dialogs::Dialog;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::{Content, Field};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::doc::{Mat, is_identity, rigid};
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_text::{format, tr_by_id};

const STOP: &str = "stop_at_contact";
const CLEARANCE: &str = "stop_clearance";
/// The options Apply keeps for the next component, as it keeps Create Copy.
pub(crate) const KEPT: [&str; 2] = [STOP, CLEARANCE];
/// How close to the stop the search ends (mm).
const TOLERANCE: f64 = 0.001;

/// What the command says of a move until contact, with the components the bodies are in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Outcome {
    /// The whole translation asked for, in the world (mm): where the preview draws the component.
    translate: [f64; 3],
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
    /// The outcome of previewing `cmds` on `s`, when one of them moves until contact.
    pub(crate) fn of_preview(s: &Session, cmds: &[(String, Value)], replies: &[Value]) -> Option<Self> {
        cmds.iter().zip(replies).filter(|((id, _), _)| id == "occurrence.move").find_map(|((_, params), reply)| {
            let clearance = params.get("until_contact")?.get("clearance")?.as_f64()?;
            Self::read(s, serde_json::from_value(params.get("translate")?.clone()).ok()?, clearance, reply)
        })
    }

    /// Reads an `occurrence.move` reply; `None` when it did not move until contact. `s` is the
    /// design before or after the move, which renames nothing.
    fn read(s: &Session, translate: [f64; 3], clearance: f64, reply: &Value) -> Option<Self> {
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
            translate,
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

    /// The body of the moved component that limits the move, when something stops it.
    pub(crate) fn limiting_body(&self) -> Option<&str> {
        self.stopped_by.as_ref().map(|[mover, _]| mover.as_str())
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

/// Why the picks and options can't stop at contact: the command moves one free component, from
/// where it stands, and captures it.
pub(super) fn unavailable(app: &SolveApp, d: &Dialog) -> Option<&'static str> {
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
    let mm = len(app, d.extra.get(CLEARANCE).and_then(Value::as_str).unwrap_or_default())?;
    if mm < 0.0 { Err(tr_by_id("dialog.clearance_invalid").to_string()) } else { Ok(mm) }
}

/// What OK runs for the solid.move parameters `p`: the component until contact, which is captured
/// with it, then Capture Position for whatever else is pending.
pub(super) fn commands(app: &SolveApp, d: &Dialog, p: &Value) -> Result<Vec<(String, Value)>, String> {
    let clearance = clearance(app, d)?;
    let m = transform(app, p)?;
    let mut out = Vec::new();
    let mut moved = None;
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
        moved = Some(occurrence);
    }
    if app.session.uncaptured_moves().keys().any(|id| Some(*id) != moved) || app.session.uncaptured_joint_count() > 0 {
        out.push(("component.capture_position".to_string(), json!({})));
    }
    Ok(out)
}

/// The previewed move's outcome, while the dialog stops at contact.
fn previewed(app: &SolveApp, d: &Dialog) -> Option<Outcome> {
    if !active(app, d) {
        return None;
    }
    serde_json::from_value(app.preview.report.clone()?).ok()
}

/// Where the preview has the component: moved as far as the command found, not all the way.
pub(super) fn made(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    let o = previewed(app, d).filter(|o| o.requested > 0.0)?;
    Some(rigid(Vec3::from(o.translate) * (o.travel / o.requested), Vec3::ZERO, Vec3::Z, 0.0))
}

/// The body that stops the previewed move, lit in the view. The preview draws the moving body
/// that meets it lit as well ([`Outcome::limiting_body`]).
pub(crate) fn highlighted(app: &SolveApp) -> Vec<Sel> {
    let outcome = app.dialog.as_ref().and_then(|d| previewed(app, d));
    outcome.and_then(|o| o.stopped_by).map(|[_, name]| Sel::Body { name }).into_iter().collect()
}

/// The status line after OK: how far the component went and what stopped it, with what to check.
pub(crate) fn status(app: &SolveApp, d: &Dialog, reply: &Value) -> Option<String> {
    let o = Outcome::read(&app.session, [0.0; 3], clearance(app, d).ok()?, reply)?;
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
    let still = matches!(step(app, d), Ok(Step::Made(p)) if transform(app, &p).is_ok_and(|m| is_identity(&m)));
    if still {
        host.note([Field::content("stop_result", Content::Note(tr_by_id("move.stop_needs_distance")))]);
    } else if app.preview.busy {
        host.note([Field::content("stop_result", Content::Note(tr_by_id("move.stop_searching")))]);
    } else if let Some(o) = previewed(app, d) {
        let summary = o.summary(app);
        host.note([Field::content("stop_result", Content::Note(&summary))]);
        for (id, text) in o.warnings() {
            render(host, [Field::warning(id, &text)]);
        }
    }
    enter
}
