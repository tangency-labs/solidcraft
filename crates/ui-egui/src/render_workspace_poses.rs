//! A shot owns these rigid adjustments. Keep edits local until one explicit Apply.
use super::shot;
use crate::{SolveApp, ui_kit};
use serde_json::json;
use solidcraft_engine::{
    Sel,
    doc::{
        Document,
        render_settings::{PresentationPose as Pose, validate_poses},
        render_surface::RenderBodyTarget as Target,
    },
    product_scene,
};
use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    sync::{Arc, Weak},
};

#[derive(Clone, Debug, Default)]
pub(super) struct View {
    document: Weak<Document>,
    sources: BTreeMap<Target, String>,
    edit: Option<Edit>,
}

#[derive(Clone, Debug)]
struct Edit {
    shot: String,
    index: Option<usize>,
    pose: Pose,
    others: Vec<Target>,
    step: f64,
}

pub(super) fn hash(rows: &[Pose], state: &mut impl Hasher) {
    for row in rows {
        row.target.definition.hash(state);
        row.target.feature.hash(state);
        row.target.component.hash(state);
        row.target.occurrence_path.hash(state);
        row.copy.hash(state);
        row.translation_mm.map(f64::to_bits).hash(state);
        row.pivot_mm.map(f64::to_bits).hash(state);
        row.axis.map(f64::to_bits).hash(state);
        row.angle_deg.to_bits().hash(state);
    }
}

pub(super) fn label(app: &SolveApp, row: &Pose) -> String {
    let kind = if row.copy == 0 { app.tr_by_id("render.pose.part").to_owned() } else { format!("{} {}", tr!(app, "render.pose.copy"), row.copy) };
    let path = row.target.occurrence_path.iter().map(u64::to_string).collect::<Vec<_>>().join("/");
    if path.is_empty() { format!("{kind} · {}", row.target.definition) } else { format!("{kind} · {} ({path})", row.target.definition) }
}

pub(crate) fn hash_picks(app: &SolveApp, state: &mut impl Hasher) {
    if super::active(app) {
        hash(&app.render_workspace.view.draft.poses, state);
    }
}

/// Move the existing picking frames along with their visible occurrences.
/// Display-only copies stay in the shot tree and never create design picks.
pub(crate) fn pick_frames(app: &SolveApp) -> Option<BTreeMap<String, solidcraft_engine::doc::Mat>> {
    let rows = &app.render_workspace.view.draft.poses;
    if !super::active(app) || !rows.iter().any(|pose| pose.copy == 0) {
        return None;
    }
    let sources = product_scene::pose_sources(&app.session).ok()?;
    let mut frames = BTreeMap::new();
    for pose in rows.iter().filter(|pose| pose.copy == 0) {
        if !sources.get(&pose.target).is_some_and(|body| app.session.body_visible(body)) {
            continue;
        }
        let matrix = pose.matrix();
        for (target, body) in &sources {
            if pose.includes(target) {
                frames.insert(body.clone(), matrix);
            }
        }
    }
    Some(frames)
}

fn selected(sources: &BTreeMap<Target, String>, picks: &[Sel]) -> Vec<Target> {
    let mut result = Vec::new();
    for pick in picks {
        let Some((target, _)) = sources.iter().find(|(t, name)| match pick {
            Sel::Occurrence { path } => &t.occurrence_path == path,
            Sel::Body { name: body } | Sel::Face { body, .. } | Sel::Vertex { body, .. } | Sel::Edge { body, .. } => *name == body,
            _ => false,
        }) else {
            continue;
        };
        if !result
            .iter()
            .any(|other: &Target| other == target || (!target.occurrence_path.is_empty() && other.occurrence_path == target.occurrence_path))
        {
            result.push(target.clone());
        }
    }
    result
}

fn new_edit(shot: &str, targets: &[Target], rows: &[Pose], copy: bool) -> Option<Edit> {
    let (first, others) = targets.split_first()?;
    let pose = Pose { target: first.clone(), copy: 0, translation_mm: [0.; 3], pivot_mm: [0.; 3], axis: [0., 0., 1.], angle_deg: 0. };
    let mut edit = Edit { shot: shot.into(), index: None, pose, others: others.to_vec(), step: 0. };
    if copy {
        edit.pose.copy = (1..=u16::MAX).find(|n| !rows.iter().any(|row| row.copy == *n))?;
    } else if others.is_empty()
        && let Some((index, row)) = rows.iter().enumerate().find(|(_, r)| r.copy == 0 && &r.target == first)
    {
        edit.index = Some(index);
        edit.pose = row.clone();
    }
    Some(edit)
}

fn changed(edit: &Edit, mut rows: Vec<Pose>) -> Result<Vec<Pose>, String> {
    if let Some(index) = edit.index {
        let Some(row) = rows.get_mut(index) else { return Err(tr!("render.pose.missing").into()) };
        *row = edit.pose.clone();
    } else {
        for (i, target) in std::iter::once(&edit.pose.target).chain(&edit.others).enumerate() {
            let mut pose = edit.pose.clone();
            pose.target = target.clone();
            pose.translation_mm[0] += edit.step * i as f64;
            if let Some(row) = rows.iter_mut().find(|row| row.copy == pose.copy && &row.target == target) {
                *row = pose;
            } else {
                rows.push(pose);
            }
        }
    }
    validate_poses(&rows).map_err(|e| e.to_string())?;
    Ok(rows)
}

fn save(app: &mut SolveApp, shot: &str, rows: Vec<Pose>) -> Result<(), String> {
    shot::edit_settings(app, shot, json!({"poses":rows}))?;
    Ok(())
}

pub(super) fn controls(app: &mut SolveApp, ui: &mut egui::Ui, name: &str) {
    let title = tr!(app, "render.pose.title").to_owned();
    ui_kit::editor_section(ui, "render:poses", &title, false, |ui| {
        let mut view = std::mem::take(&mut app.render_workspace.view.poses);
        if let Err(error) = editor(app, ui, name, &mut view) {
            ui_kit::text(ui, &error, ui_kit::Text::Error("render:pose:error"));
        }
        app.render_workspace.view.poses = view;
    });
}

fn editor(app: &mut SolveApp, ui: &mut egui::Ui, name: &str, view: &mut View) -> Result<(), String> {
    let Some(setup) = app.session.doc.render.setups.get(name) else {
        ui_kit::text(ui, tr!(app, "render.pose.save_first"), ui_kit::Text::Note("render.pose.save_first"));
        return Ok(());
    };
    let mut rows = setup.poses.clone();
    let floor = setup.stage.iter().find(|p| p.id == "ground").map(|p| p.center_mm[2]);
    if !view.document.ptr_eq(&Arc::downgrade(&app.session.doc)) {
        view.edit = None;
        view.sources = product_scene::pose_sources(&app.session).map_err(|e| e.to_string())?;
        view.document = Arc::downgrade(&app.session.doc);
    }
    let picks = if app.session.selected_count().unwrap_or_default() <= solidcraft_engine::doc::render_settings::MAX_POSES {
        app.session.selected_items().unwrap_or_default()
    } else {
        Vec::new()
    };
    let visible = |target: &Target| view.sources.get(target).is_some_and(|body| app.session.body_visible(body));
    let mut targets = selected(&view.sources, &picks);
    targets.retain(visible);
    let motion = !app.session.drag_moves().is_empty()
        || app.session.pending_poses.is_some()
        || app.session.play_preview.as_ref().is_some_and(|play| Arc::ptr_eq(&play.design, &app.session.doc));
    let status = if motion { "render.pose.motion" } else { "render.pose.design" };
    ui_kit::text(ui, app.tr_by_id(status), ui_kit::Text::Note(status));
    if view.edit.as_ref().is_some_and(|e| e.shot != name) {
        view.edit = None;
    }
    if view.edit.is_none() {
        ui.horizontal_wrapped(|ui| {
            for (key, copy) in [("render.pose.move", false), ("render.pose.copy", true)] {
                let button = ui_kit::button(ui, app.tr_by_id(key), ui_kit::Button::Enabled(!targets.is_empty()));
                crate::scenario::publish_target(key, button.rect);
                if button.clicked() {
                    view.edit = new_edit(name, &targets, &rows, copy);
                }
            }
        });
        let mut remove = None;
        for (index, pose) in rows.iter().enumerate() {
            ui.push_id(index, |ui| {
                ui_kit::text(ui, &label(app, pose), ui_kit::Text::Note("render:pose:source"));
                let missing = !visible(&pose.target);
                if missing {
                    ui_kit::text(ui, tr!(app, "render.pose.missing"), ui_kit::Text::Error("render:pose:missing"));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::button(ui, tr!(app, "ui.edit"), ui_kit::Button::Enabled(!missing)).clicked() {
                        view.edit = Some(Edit { shot: name.into(), index: Some(index), pose: pose.clone(), others: Vec::new(), step: 0. });
                    }
                    if let [target] = targets.as_slice()
                        && (missing || !pose.includes(target))
                        && ui_kit::button(ui, tr!(app, "render.pose.relink"), ui_kit::Button::Normal).clicked()
                    {
                        let mut replacement = pose.clone();
                        replacement.target = target.clone();
                        view.edit = Some(Edit { shot: name.into(), index: Some(index), pose: replacement, others: Vec::new(), step: 0. });
                    }
                    let reset = ui_kit::button(ui, tr!(app, "ui.reset"), ui_kit::Button::Normal);
                    crate::scenario::publish_target(&format!("render:pose:reset:{index}"), reset.rect);
                    if reset.clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            rows.remove(index);
            return save(app, name, rows);
        }
    }
    let Some(edit) = &mut view.edit else { return Ok(()) };
    ui_kit::text(ui, &label(app, &edit.pose), ui_kit::Text::Note("render:pose:edit"));
    let length = |ui: &mut egui::Ui, value: &mut f64| {
        ui_kit::bounded_length_field(ui, value, &app.session.doc.units, app.preferences.length_decimals, -1e9..=1e9, 0.1)
    };
    for (label, values) in [(tr!(app, "ui.offset"), &mut edit.pose.translation_mm), (tr!(app, "Pivot"), &mut edit.pose.pivot_mm)] {
        for (axis, value) in ["X", "Y", "Z"].into_iter().zip(values) {
            ui_kit::row(ui, &format!("{label} {axis}"), |ui| length(ui, value));
        }
    }
    if !edit.others.is_empty() {
        ui_kit::row(ui, tr!(app, "render.pose.step"), |ui| length(ui, &mut edit.step));
    }
    ui_kit::row(ui, tr!(app, "ui.axis"), |ui| ui_kit::vector3_field(ui, &mut edit.pose.axis, -1.0..=1.0, ""));
    ui_kit::row(ui, tr!(app, "ui.angle"), |ui| ui_kit::number_field(ui, &mut edit.pose.angle_deg, -360.0..=360.0, 1.0, "°"));
    if let [pick] = picks.as_slice()
        && let Sel::Vertex { point, .. } | Sel::Face { point, .. } | Sel::Edge { point, .. } = pick
    {
        if ui_kit::button(ui, tr!(app, "render.pose.pivot"), ui_kit::Button::Normal).clicked() {
            edit.pose.pivot_mm = (*point).into();
        }
        let key = if matches!(pick, Sel::Face { .. }) { "render.pose.floor" } else { "render.pose.edge" };
        if !matches!(pick, Sel::Vertex { .. })
            && targets.first().is_some_and(|target| edit.pose.includes(target))
            && ui_kit::button(ui, app.tr_by_id(key), ui_kit::Button::Normal).clicked()
            && !product_scene::align_pose(&app.session, &mut edit.pose, pick, floor)
        {
            app.set_status(tr!(app, "render.pose.unsupported").to_owned(), true);
        }
    }
    let mut apply = false;
    ui.horizontal_wrapped(|ui| {
        let button = ui_kit::primary_button(ui, tr!(app, "ui.apply"));
        crate::scenario::publish_target("render:pose:apply", button.rect);
        apply = button.clicked();
        if ui_kit::button(ui, tr!(app, "ui.cancel"), ui_kit::Button::Normal).clicked() {
            view.edit = None;
        }
    });
    if apply && let Some(edit) = &view.edit {
        save(app, name, changed(edit, rows)?)?;
        view.edit = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentation_poses_space_distinct_paths_without_replacing_a_parent_or_stale_anchor() {
        let first = Target { definition: "Cover".into(), feature: 4, component: 5, occurrence_path: vec![1, 3] };
        let second = Target { occurrence_path: vec![2, 3], ..first.clone() };
        let sources = BTreeMap::from([(first.clone(), "Cover".into()), (second.clone(), "Cover @2".into())]);
        let picks = [Sel::Body { name: "Cover".into() }, Sel::Occurrence { path: vec![1, 3] }, Sel::Occurrence { path: vec![2, 3] }];
        let targets = selected(&sources, &picks);
        assert_eq!(targets, [first.clone(), second.clone()]);
        let mut edit = new_edit("Shot", &targets, &[], false).unwrap();
        edit.step = 50.;
        let rows = changed(&edit, vec![]).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].translation_mm, [0.; 3]);
        assert_eq!(rows[1].translation_mm, [50., 0., 0.]);
        let copy = new_edit("Shot", &targets, &rows, true).unwrap();
        let copied = changed(&copy, rows.clone()).unwrap();
        assert_eq!(copied[..2], rows);
        assert!(copied[2..].iter().all(|row| row.copy == 1));
        assert_eq!(new_edit("Shot", &targets, &copied, true).unwrap().pose.copy, 2);
        for source in [Target { feature: 9, ..first.clone() }, Target { occurrence_path: vec![1], ..first.clone() }] {
            let existing = vec![Pose { target: source, ..rows[0].clone() }];
            for picks in [&targets[..1], &targets[..]] {
                let edit = new_edit("Shot", picks, &existing, false).unwrap();
                assert!(changed(&edit, existing.clone()).is_err());
            }
        }
    }
}
