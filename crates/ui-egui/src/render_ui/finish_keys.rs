//! Key the selected definition on a study, independently of static Replace.
use crate::{SolveApp, ui_kit};
use serde_json::json;
use solidcraft_engine::doc::{
    WorldNames,
    ids::ObjectId,
    motion_finish::{Curve, Input, Key, Missing, Owner, Sequence, Timeline, Track, Value},
};

#[derive(Clone, Debug, Default)]
pub(super) struct Editor {
    study: Option<u64>,
    clock: Option<(Option<u64>, u64, f64)>,
    scope: usize,
    input: usize,
    step: u32,
    curve: usize,
    amount: f64,
    color: [u8; 3],
    decal: usize,
    image: usize,
    sequence: Vec<ObjectId>,
    rate: f64,
    repeat: usize,
    missing: usize,
    loaded: Option<(u64, Option<u64>, Owner, Input, u32)>,
}

fn edit(t: &mut Timeline, owners: Vec<Owner>, input: Input, key: Key, sequence: Option<Sequence>, delete: bool) {
    // Splitting off one owner keeps the other keys and leaves its former group intact.
    let mut track = t.tracks.iter().find(|tr| tr.input == input && owners.first().is_some_and(|o| tr.owners.contains(o))).cloned().unwrap_or(Track {
        owners: Vec::new(),
        input,
        keys: Vec::new(),
        sequence: None,
    });
    for tr in t.tracks.iter_mut().filter(|tr| tr.input == input) {
        tr.owners.retain(|o| !owners.contains(o));
    }
    t.tracks.retain(|tr| !tr.owners.is_empty());
    track.owners = owners;
    track.keys.retain(|k| k.step != key.step);
    track.sequence = sequence;
    if input != Input::Image && !delete {
        track.keys.push(key);
        track.keys.sort_by_key(|k| k.step);
    }
    if !track.keys.is_empty() || track.sequence.is_some() {
        t.tracks.push(track)
    }
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, body: &str, ed: &mut Editor) {
    let title = tr!(app, "motion.finish_tracks").to_owned();
    ui_kit::editor_section(ui, "motion:finish", &title, false, |ui| {
        if let Err(why) = controls(app, ui, body, ed) {
            ui_kit::text(ui, &why, ui_kit::Text::Error("motion:finish:error"));
        }
    });
}

fn controls(app: &mut SolveApp, ui: &mut egui::Ui, name: &str, ed: &mut Editor) -> Result<(), String> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let world = crate::open_meshing::session_world(&app.session);
    let definition = world.body(name).and_then(|b| b.source_name.as_deref()).unwrap_or(name);
    let body = state.body(definition).ok_or_else(|| tr!(app, "render.inspector_pick_target").to_string())?;
    let studies = &doc.assembly.studies;
    let mut study = studies.iter().position(|m| Some(m.id) == ed.study).map_or(0, |i| i + 1);
    let names = std::iter::once(tr!(app, "New study")).chain(studies.iter().map(|m| m.name.as_str())).collect::<Vec<_>>();
    ui_kit::choice_row(ui, tr!(app, "cmd.motion_study"), "finish:study", &mut study, &names);
    let saved = study.checked_sub(1).and_then(|n| studies.get(n));
    ed.study = saved.map(|m| m.id);
    let mut timeline = saved.and_then(|m| m.finish.clone()).unwrap_or(Timeline { fps: 24., tracks: Vec::new() });
    if !matches!(ed.clock, Some((id, revision, _)) if id == ed.study && revision == app.session.revision) {
        ed.clock = Some((ed.study, app.session.revision, timeline.fps));
    }
    if let Some((_, _, fps)) = &mut ed.clock {
        ui_kit::row(ui, tr!(app, "ui.frame_rate"), |ui| ui_kit::number_field(ui, fps, 1.0..=50., 1., " fps"));
        timeline.fps = *fps;
    }
    let last = saved.map_or(47, |m| m.steps);
    ui_kit::row(ui, tr!(app, "dialog.step"), |ui| ui_kit::number_field(ui, &mut ed.step, 0..=last, 1., ""));
    let inputs = [
        Input::BaseColor,
        Input::Roughness,
        Input::EmissionColor,
        Input::Strength,
        Input::Mask,
        Input::OffsetX,
        Input::OffsetY,
        Input::Scale,
        Input::Angle,
        Input::Image,
    ];
    let labels = inputs.map(|input| crate::dialogs_motion::input_label(app, input));
    ui_kit::choice_row(ui, tr!(app, "motion.finish_input"), "finish:input", &mut ed.input, &labels);
    let Some(&input) = inputs.get(ed.input) else { return Ok(()) };
    let mut owner = Owner { body: definition.to_owned(), feature: body.feature, decal: None };
    if input.decal() {
        let decals = doc
            .canvases
            .iter()
            .filter(|c| c.on_face() && c.anchor.is_none() && doc.canvas_face(c, &state).is_some_and(|(b, _, _)| b.name == definition))
            .collect::<Vec<_>>();
        let names = decals.iter().map(|c| c.name.as_str()).collect::<Vec<_>>();
        if names.is_empty() {
            ui.small(tr!(app, "motion.finish_decal"));
            return Ok(());
        }
        ed.decal = ed.decal.min(names.len() - 1);
        ui_kit::choice_row(ui, tr!(app, "cmd.canvas_decal"), "finish:decal", &mut ed.decal, &names);
        owner.decal = decals.get(ed.decal).map(|c| c.id);
    }
    let linked = timeline.tracks.iter().find(|t| t.input == input && t.owners.contains(&owner));
    let look = doc.model_display_look(body);
    if let Some(seq) = linked.and_then(|t| t.sequence.as_ref())
        && !matches!(&ed.loaded, Some((_, id, target, param, _)) if *id == ed.study && target == &owner && *param == input)
    {
        ed.step = seq.start;
    }
    let load = (app.session.revision, ed.study, owner.clone(), input, ed.step);
    if ed.loaded.as_ref() != Some(&load) {
        ed.loaded = Some(load);
        ed.scope = 0;
        ed.amount = match input {
            Input::Strength => look.as_ref().and_then(|l| l.emissive).map_or(0., |e| e.strength()),
            Input::Roughness => look.as_ref().and_then(|l| l.pbr).unwrap_or_default().roughness(),
            Input::Scale => 1.,
            Input::Mask => doc.canvases.iter().find(|c| Some(c.id) == owner.decal).map_or(1., |c| c.opacity),
            _ => 0.,
        };
        ed.color =
            look.as_ref().map_or([255; 3], |l| if input == Input::EmissionColor { l.emissive.map_or([255; 3], |e| e.color()) } else { l.color });
        match linked.and_then(|t| t.sample(f64::from(ed.step))) {
            Some(Value::Number(n)) => ed.amount = n,
            Some(Value::Color(rgb)) => ed.color = rgb,
            None => {}
        }
        ed.curve = match linked.and_then(|t| t.keys.iter().find(|k| k.step == ed.step)).map(|k| k.curve) {
            Some(Curve::Hold) => 0,
            Some(Curve::Ease) => 2,
            _ => 1,
        };
        let seq = linked.and_then(|t| t.sequence.as_ref());
        ed.sequence = seq.map_or_else(Vec::new, |s| s.images.clone());
        ed.rate = seq.map_or(12., |s| s.fps);
        ed.repeat = usize::from(seq.is_some_and(|s| s.repeat));
        ed.missing = match seq.map(|s| s.missing) {
            Some(Missing::Hold) => 1,
            Some(Missing::Hide) => 2,
            _ => 0,
        };
    }
    let mut owners = vec![owner.clone()];
    if let Some(t) = linked {
        owners = t.owners.clone();
    } else if !input.decal()
        && let Some(source) = &look
    {
        for other in &state.bodies {
            if other.name != definition && doc.model_display_look(other).is_some_and(|l| l.matches(source)) {
                let candidate = Owner { body: other.name.clone(), feature: other.feature, decal: None };
                if !timeline.tracks.iter().any(|t| t.input == input && t.owners.contains(&candidate)) {
                    owners.push(candidate)
                }
            }
        }
    }
    if owners.len() > 1 {
        ui_kit::choice_row(
            ui,
            tr!(app, "render.inspector_applies_to"),
            "finish:scope",
            &mut ed.scope,
            &[tr!(app, "motion.finish_local"), tr!(app, "motion.finish_shared")],
        );
        if ed.scope == 0 {
            owners = vec![owner]
        }
    }
    let names = WorldNames::new(doc, &state);
    let placements = doc.placements();
    for o in &owners {
        let Some(b) = state.body(&o.body) else { return Err(tr!(app, "render.inspector_pick_target").into()) };
        let component = doc.model_body_component(b);
        let parts =
            placements.iter().filter(|(id, _, _)| *id == component).map(|(_, path, _)| names.name(&o.body, component, path)).collect::<Vec<_>>();
        ui.small(format!("{} · {}", o.body, parts.join(", ")));
    }
    let sequence = if input == Input::Image {
        let labels = doc.canvases.iter().map(|c| c.name.as_str()).collect::<Vec<_>>();
        ed.image = ed.image.min(labels.len().saturating_sub(1));
        ui_kit::choice_row(ui, tr!(app, "render.output_image"), "finish:image", &mut ed.image, &labels);
        if ui_kit::button(ui, tr!(app, "Add"), ui_kit::Button::Enabled(ed.sequence.len() < 10000)).clicked()
            && let Some(c) = doc.canvases.get(ed.image)
        {
            ed.sequence.push(c.id);
        }
        if ui_kit::button(ui, tr!(app, "motion.finish_pop"), ui_kit::Button::Enabled(!ed.sequence.is_empty())).clicked() {
            ed.sequence.pop();
        }
        let titles = ed
            .sequence
            .iter()
            .take(32)
            .map(|id| doc.canvases.iter().find(|c| c.id == *id).map_or_else(|| id.to_string(), |c| c.name.clone()))
            .collect::<Vec<_>>();
        ui.small(format!("{} · {}", ed.sequence.len(), titles.join(" → ")));
        ui_kit::row(ui, tr!(app, "motion.finish_rate"), |ui| ui_kit::number_field(ui, &mut ed.rate, 0.001..=240., 0.1, " fps"));
        ui_kit::choice_row(ui, tr!(app, "motion.finish_end"), "finish:end", &mut ed.repeat, &[tr!(app, "motion.finish_hold"), tr!(app, "Loop")]);
        ui_kit::choice_row(
            ui,
            tr!(app, "motion.finish_missing"),
            "finish:missing",
            &mut ed.missing,
            &[tr!(app, "ui.agent_chat_stop"), tr!(app, "motion.finish_hold"), tr!(app, "ui.hide")],
        );
        Some(Sequence {
            start: ed.step,
            fps: ed.rate,
            repeat: ed.repeat == 1,
            missing: match ed.missing {
                1 => Missing::Hold,
                2 => Missing::Hide,
                _ => Missing::Error,
            },
            images: ed.sequence.clone(),
        })
    } else {
        if let Some((lo, hi)) = input.limits() {
            let unit = match input {
                Input::Angle => "°",
                Input::OffsetX | Input::OffsetY => " mm",
                _ => "",
            };
            ui_kit::row(ui, crate::dialogs_motion::input_label(app, input), |ui| ui_kit::number_field(ui, &mut ed.amount, lo..=hi, 0.01, unit));
        } else {
            ui_kit::row(ui, crate::dialogs_motion::input_label(app, input), |ui| ui_kit::mixed_color_field(ui, &mut ed.color, None, None));
        }
        ui_kit::choice_row(
            ui,
            tr!(app, "motion.finish_curve"),
            "finish:curve",
            &mut ed.curve,
            &[tr!(app, "motion.finish_hold"), tr!(app, "forms.soft.linear"), tr!(app, "forms.soft.smooth")],
        );
        None
    };
    ui.small(tr!(app, "motion.finish_help"));
    let add = ui_kit::button(ui, tr!(app, "Add Key"), ui_kit::Button::Enabled(sequence.as_ref().is_none_or(|s| !s.images.is_empty()))).clicked();
    let at_key = linked.is_some_and(|tr| tr.keys.iter().any(|k| k.step == ed.step) || tr.sequence.is_some());
    let delete = ui_kit::button(ui, tr!(app, "motion.delete_key"), ui_kit::Button::Enabled(at_key)).clicked();
    if add || delete {
        let value = if input.limits().is_some() { Value::Number(ed.amount) } else { Value::Color(ed.color) };
        let curve = match ed.curve {
            0 => Curve::Hold,
            2 => Curve::Ease,
            _ => Curve::Linear,
        };
        edit(&mut timeline, owners, input, Key { step: ed.step, value, curve }, if delete { None } else { sequence }, delete);
        let mut p = json!({"finish":timeline,"steps":last});
        if let Some(id) = ed.study {
            p["study"] = json!(id);
        }
        let reply = app.run("motion.study", p)?;
        ed.study = reply["study"].as_u64();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_key_splits_the_shared_track_and_keeps_earlier_keys() {
        let lamp = Owner { body: "Lamp".into(), feature: 7, decal: None };
        let other = Owner { body: "Other".into(), feature: 8, decal: None };
        let mut t = Timeline { fps: 24., tracks: Vec::new() };
        let off = Key { step: 0, value: Value::Number(0.), curve: Curve::Linear };
        let on = Key { step: 24, value: Value::Number(4.), curve: Curve::Linear };
        edit(&mut t, vec![lamp.clone(), other.clone()], Input::Strength, off, None, false);
        edit(&mut t, vec![lamp.clone()], Input::Strength, on, None, false);
        t.check(47).unwrap();
        assert_eq!(t.tracks.len(), 2);
        let at = |o| t.tracks.iter().find(|tr| tr.owners.contains(o)).unwrap().sample(12.);
        assert_eq!(at(&lamp), Some(Value::Number(2.)));
        assert_eq!(at(&other), Some(Value::Number(0.)));
        edit(&mut t, vec![lamp.clone()], Input::Strength, on, None, true);
        edit(&mut t, vec![lamp], Input::Strength, off, None, true);
        assert_eq!(t.tracks.len(), 1);
        assert_eq!(t.tracks[0].owners, [other]);
    }
}
