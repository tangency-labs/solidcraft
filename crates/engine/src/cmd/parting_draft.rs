//! Parting Draft (`solid.parting_draft`, #12626): drafts every wall of a body away from a
//! parting plane, on both sides, with no face picking. One feature in the timeline
//! (`FeatureKind::PartingDraft`); what it builds, and which faces it drafts, leaves alone or
//! refuses, is in `solidcraft_doc::parting_draft`. The faces are sorted again on every rebuild.
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{BodyName, Dir, FacePick, FeatureKind, PartingMethod};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use crate::params::{bad, bool_, req_expr, str_};
use crate::schema::parting_draft::{PartingDraftFaces, PartingDraftParams, PartingDraftResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<PartingDraftParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("solid.parting_draft", "Parting Draft", crate::checked!("solid.parting_draft", parting_draft))
        .begins_edit()
        .at("SOLID", "MODIFY")
        .icon("draft")
        .contract(&CONTRACT)
        .output(output_schema_for::<PartingDraftResult>)
        .params(concat!(
            "plane: XY|XZ|YZ|plane name|{origin?, normal} (the parting plane; each side is drafted away from it; a plane that misses ",
            "the body is refused, one on a face of it (a flat-back pattern) drafts the whole body away from it); ",
            "angle: expr (side the plane normal points to), angle2?: expr (opposite side, defaults to angle). Each must be above 0 and below 45 deg. ",
            "method?: enlarge|shrink (enlarge, the default, shown as \"Enlarge at parting line\": the outline at the parting line ",
            "grows by the larger of the two values of height × tan(angle), so neither end loses material. shrink, \"Shrink at far ",
            "ends\": the walls keep their size at the parting line and get smaller toward the far ends; removes material. Faces ",
            "left alone keep their drawn size); ",
            "split?: bool (split the part into two bodies at the parting plane, one for each side; default false); ",
            "body_names?: [name on the normal's side, name on the other side] (with split; default `<body> (pos)`, `<body> (neg)`); ",
            "body? (default: the only body). ",
            "Walls are planes along the plane's normal and cylinders and cones around it; tops and bottoms (planes facing along it), outside rounds the ",
            "plane cuts through the middle (they already draw from the sand), holes and inside rounds it cuts through their axis or centre (left as drawn, the reply's `note` naming ",
            "the features that may need a core), and faces that already lean away by the angle (and rounds tangent to two of them) are left alone; faces that ",
            "have negative draft, leaning back toward the plane by more than 0.01° (undercuts), other holes and inside rounds that may need a core, and faces with less than the angle ",
            "are refused, grouped by why and by the feature that made them, with what to do (a Fillet's rounds go after the draft). ",
            "Pieces of walls the plane cuts are named `<face>#[F<n>:split:pos]` and `…:split:neg`; with split, each side's ",
            "parting face is `F<n>:parting`. ",
            "exclude?: [face picks] (Keep undrafted: faces left exactly as drawn, such as a cored bore; a kept face tangent to a drafted wall is refused). ",
            "Replies with `faces`: the faces of the body before it by name, as `kept`, `drafted`, `kept_taper`, ",
            "`natural_draft` and `left_alone`."
        ))];

fn parting_draft(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.parting_draft";
    let angle = req_expr(cmd, p, "angle")?;
    let angle2 = super::features::optional_expr(p, "angle2", cmd)?;
    for (key, expr) in [("angle", Some(&angle)), ("angle2", angle2.as_ref())] {
        let Some(expr) = expr else { continue };
        let radians = super::features::typed_value(&s.doc, expr, Kind::Angle).map_err(|e| bad(cmd, format!("{key}: {e}")))?;
        if !(radians > 0.0 && radians < std::f64::consts::FRAC_PI_4) {
            return Err(bad(cmd, format!("`{key}` must be more than 0 deg and less than 45 deg")));
        }
    }
    let method = match str_(p, "method") {
        None | Some("enlarge") => PartingMethod::Enlarge,
        Some("shrink") => PartingMethod::Shrink,
        Some(other) => return Err(bad(cmd, format!("unknown method `{other}` (enlarge or shrink)"))),
    };
    let split = bool_(p, "split").unwrap_or(false);
    // Keep undrafted: faces left exactly as drawn, by a point on each (or a face name).
    let exclude: Vec<FacePick> = match p.get("exclude") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) if a.len() <= 1000 => {
            a.iter().map(|v| super::face::face_ref(s, v, str_(p, "body"), cmd).map(FacePick)).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(cmd, "`exclude` must be a list of up to 1000 face picks (points or face names)")),
    };
    // The names asked for the two sides, normal's side first (`body_names`).
    let asked: Vec<String> =
        p.get("body_names").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if asked.len() > 2 {
        return Err(bad(cmd, "`body_names` takes at most two names: the side the plane's normal points to, then the other"));
    }
    let (plane, fixed_note) = super::features::draft_plane(s, p, cmd, "plane", str_(p, "body"))?;
    // The plane's normal as it is now names the two sides from here on.
    let (vals, _) = s.doc.param_values();
    let state = s.model.state();
    let found = s.doc.resolve_plane_in(&vals, &plane, 0, s.active_component, Some(&state))?;
    let normal = super::features::on_drafted_body(s, &state, &plane, found, str_(p, "body")).normal();
    let body = match str_(p, "body") {
        Some(b) if s.model.state().body(b).is_none() => return Err(bad(cmd, format!("no body `{b}`"))),
        Some(b) => Some(BodyName(b.to_string())),
        None => match s.model.state().bodies.len() {
            0 => return Err(bad(cmd, "there is no body to draft")),
            1 => None,
            _ => return Err(bad(cmd, "there are several bodies: give `body`")),
        },
    };
    // Split on a plane that only touches the body has nothing on the other side: say so.
    let one_side = split && p.get("plane").is_some_and(|pl| s.parting_draft_flat_back(pl, str_(p, "body"), None));
    let mut out = super::features::add_draft(
        s,
        p,
        FeatureKind::PartingDraft { plane, angle, angle2, method, split, normal: Dir(normal), body, exclude },
        |kind| {
            if let FeatureKind::PartingDraft { normal: slot, .. } = kind {
                *slot = Dir(normal);
            }
        },
    )?;
    let mut notes: Vec<String> = fixed_note.map(str::to_string).into_iter().collect();
    if one_side {
        notes.push("split made one body: the parting plane lies on a face of it, so there is nothing on the other side".into());
    }
    if !split && !asked.is_empty() {
        notes.push("`body_names` is for split: without it the body keeps its name".into());
    }
    if split && !one_side {
        // A name another body already has is changed to stay unique: say so, since a later
        // feature naming it would find the other body.
        let made: Vec<String> = out
            .get("created_bodies")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        for (want, got) in asked.iter().zip(&made) {
            if !want.trim().is_empty() && want != got {
                notes.push(format!("a body is already named `{want}`, so that side is named `{got}`"));
            }
        }
    }
    if !notes.is_empty() && out.get("warning").is_none_or(Value::is_null) {
        out["warning"] = Value::String(notes.join("; "));
    }
    // Holes and inside rounds left as drawn through their axis may need a core: said as the
    // History row says it, after any other note.
    let core =
        out.get("feature").and_then(Value::as_u64).and_then(|id| s.model.result(id)).and_then(solidcraft_doc::FeatureResult::parting_draft_note);
    if let Some(core) = core {
        let note = match out.get("note").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            Some(other) => format!("{other} {core}"),
            None => core,
        };
        out["note"] = Value::String(note);
    }
    // What the feature did with each face.
    let faces = out
        .get("feature")
        .and_then(Value::as_u64)
        .and_then(|id| s.model.result(id).and_then(|res| res.state.parting_draft_report(id)).cloned())
        .map(|r| PartingDraftFaces {
            kept: r.kept,
            drafted: r.drafted,
            kept_taper: r.kept_taper,
            natural_draft: r.natural_draft,
            left_alone: r.left_alone,
        })
        .unwrap_or_default();
    out["faces"] = serde_json::to_value(faces).map_err(|e| crate::EngineError::Internal(cmd.into(), e.to_string()))?;
    Ok(out)
}

impl Session {
    /// Whether `plane` (as `solid.parting_draft` takes it) only touches `body` (or the only body):
    /// a flat-back pattern, drafted whole, with nothing to split. False when either can't be
    /// read, or the plane crosses the body or misses it. `editing`, the Parting Draft being
    /// edited: its body is read as it was before it (a split renamed it).
    ///
    /// `plane` is read as it is, in the active component's frame: it must already be mapped, as
    /// the command maps a construction plane of another (moved) component before it records it
    /// (`construction_planes_in_frame`). A raw name of another component's construction plane is
    /// read in that component's own frame, which is not where the view shows it; a plane picked
    /// in the view goes through [`Session::parting_draft_flat_back_shown`].
    pub fn parting_draft_flat_back(&self, plane: &Value, body: Option<&str>, editing: Option<u64>) -> bool {
        let given = serde_json::json!({ "plane": plane });
        let Ok((plane, _)) = super::features::draft_plane(self, &given, "solid.parting_draft", "plane", body) else { return false };
        let (vals, _) = self.doc.param_values();
        let st = match editing {
            Some(id) => self.model.state_before(id),
            None => self.model.state(),
        };
        let Ok(found) = self.doc.resolve_plane_in(&vals, &plane, 0, self.active_component, Some(&st)) else { return false };
        let plane = super::features::on_drafted_body(self, &st, &plane, found, body);
        let b = match body {
            Some(name) => st.body(name),
            None => match st.bodies.as_slice() {
                [only] => Some(only),
                _ => None,
            },
        };
        b.is_some_and(|b| solidcraft_doc::parting_draft::lies_on_a_face(&b.body, &plane))
    }

    /// [`Session::parting_draft_flat_back`] for a plane given where the view shows it (a plane
    /// picked in the dialog): first mapped into the body's frame, as the command maps it, so a
    /// body in a moved component is judged where it is built. False when the plane can't be
    /// mapped.
    pub fn parting_draft_flat_back_shown(&self, plane: &Value, body: Option<&str>, editing: Option<u64>) -> bool {
        let mut params = serde_json::json!({ "plane": plane });
        if let Some(name) = body {
            params["body"] = Value::from(name);
        }
        // editing the feature, mapped as its redefine is: through the state before it
        let (id, params) = match editing {
            Some(feature) => ("timeline.redefine", serde_json::json!({ "feature": feature, "command": "solid.parting_draft", "params": params })),
            None => ("solid.parting_draft", params),
        };
        let local = match crate::frames::to_local(self, id, &params) {
            Ok(Some(local)) => local,
            Ok(None) => params,
            Err(_) => return false,
        };
        let local = if editing.is_some() { local.get("params").cloned().unwrap_or(Value::Null) } else { local };
        // the body as the command names it once mapped: a second placement's world name becomes
        // its definition's
        let body = local.get("body").and_then(Value::as_str).or(body);
        local.get("plane").is_some_and(|plane| self.parting_draft_flat_back(plane, body, editing))
    }
}

#[cfg(test)]
#[path = "parting_draft_tests.rs"]
mod tests;
