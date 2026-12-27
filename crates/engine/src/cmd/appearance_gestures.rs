//! Assignment tools share the existing look parser, chain and atomic assignment command.
use crate::{
    Result, Session,
    params::bad,
    schema::appearance::{AppearanceCopyResult, AppearancePaintResult, AppearancePickUpResult, LookReply},
};
use serde_json::{Value, json};
use solidcraft_doc::appearance::Look;

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

pub(in crate::cmd) fn paint(_s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("done").and_then(Value::as_bool) == Some(true) {
        return reply("appearance.paint", AppearancePaintResult { done: Some(true), look: None, param_warnings: Vec::new() });
    }
    let look = super::appearance_look("appearance.paint", p)?.ok_or_else(|| bad("appearance.paint", "choose a look first"))?;
    reply("appearance.paint", AppearancePaintResult { done: None, look: Some(LookReply::from(&look)), param_warnings: Vec::new() })
}

fn resolved(s: &mut Session, p: &Value) -> Result<Look> {
    let chain = super::appearance_chain::chain(s, p)?;
    let value = chain["steps"].as_array().and_then(|steps| steps.iter().find(|step| !step["look"].is_null())).map(|step| step["look"].clone());
    if let Some(value) = value {
        return super::appearance_look("appearance.pick_up", &super::held_look_params(value))?
            .ok_or_else(|| bad("appearance.pick_up", "target has no look"));
    }
    // Imported paint is outside the four-step chain, but remains the display fallback.
    let state = s.model.state();
    let body = p
        .pointer("/target/body")
        .and_then(Value::as_str)
        // A placed copy's name means the body it shows, as the chain takes it (#9740).
        .and_then(|name| s.own_body_name(name))
        .and_then(|name| state.body(&name))
        .ok_or_else(|| bad("appearance.pick_up", "target has no resolved look"))?;
    // The chain above accepted the target, so a face given by name finds its index again.
    let face = match p.pointer("/target/face") {
        Some(face) => Some(super::appearance_chain::face_index(s, "appearance.pick_up", &body.name, face)?),
        None => None,
    };
    let displayed = face.map_or_else(|| s.doc.model_display_look(body), |face| s.doc.model_face_look(body, face));
    if let Some(look) = displayed {
        return Ok(look);
    }
    let fallback = crate::view::colors::BODY;
    let color =
        s.doc.body_color(body).map(|rgb| rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).unwrap_or([fallback.0, fallback.1, fallback.2]);
    Ok(Look { name: "Default".into(), color, opacity: 1.0, pbr: None, origin: None })
}

pub(in crate::cmd) fn pick_up(s: &mut Session, p: &Value) -> Result<Value> {
    if p.as_object().is_some_and(|p| p.is_empty()) {
        return reply("appearance.pick_up", AppearancePickUpResult { tool: Some("pick_up"), look: None, param_warnings: Vec::new() });
    }
    let look = resolved(s, p)?;
    reply("appearance.pick_up", AppearancePickUpResult { tool: None, look: Some(LookReply::from(&look)), param_warnings: Vec::new() })
}

pub(in crate::cmd) fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    let look = resolved(s, p)?;
    let copied = AppearanceCopyResult { look: LookReply::from(&look), param_warnings: Vec::new() };
    s.appearance_clipboard = Some(look);
    reply("appearance.copy", copied)
}

pub(in crate::cmd) fn favorite(_s: &mut Session, p: &Value) -> Result<Value> {
    #[derive(solidcraft_derive::DeserializePath)]
    #[serde(deny_unknown_fields)]
    struct Request {
        look: Value,
        favorite: bool,
    }
    let request: Request = solidcraft_geom::path_de::from_value(p.clone()).map_err(|e| bad("appearance.favorite", e.to_string()))?;
    let look = super::appearance_look("appearance.favorite", &request.look)?.ok_or_else(|| bad("appearance.favorite", "give a look"))?;
    Ok(json!({"look":super::look_json(&look), "favorite":request.favorite}))
}

pub(in crate::cmd) fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    let look = s.appearance_clipboard.as_ref().ok_or_else(|| bad("appearance.paste", "copy a look first"))?;
    let mut params = p.as_object().cloned().ok_or_else(|| bad("appearance.paste", "give assignment targets"))?;
    for key in ["appearance", "name", "color", "opacity", "pbr"] {
        params.remove(key);
    }
    for (key, value) in super::held_look_params(super::look_json(look)).as_object().into_iter().flatten() {
        params.insert(key.clone(), value.clone());
    }
    super::appearance(s, &Value::Object(params))
}
