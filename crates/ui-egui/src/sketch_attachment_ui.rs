//! Reviewable sketch-plane rebinding. Saved lost planes are repair guides, never model geometry.

use crate::ui_kit::BackingTooltipExt as _;
use egui::RichText;
use serde_json::{Value, json};
use solidcore_record::{Plane, Vec3};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::face_anchor::plane_face_anchor;
use solidcraft_engine::doc::{EmbossFace, FaceAttachmentStatus, FeatureKind, PlaneRef, mat_inverse};
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::ui_kit;
use solidcraft_theme::Tokens;

/// Which way the sketch is turned on its new plane: `sketch.redefine`'s `flip` (#25157). On the
/// XZ plane a sketch's y axis runs along -Z, so a sketch moved there from XY stands upside down
/// unless the user turns it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flip {
    /// The command decides: it turns the sketch only when the new plane faces the other way.
    #[default]
    Auto,
    /// Turned about the sketch's x axis, so its y axis runs the other way.
    Vertical,
    /// Turned about the sketch's y axis, so its x axis runs the other way.
    Horizontal,
    /// The new plane's own side, not turned.
    Off,
}

impl Flip {
    pub const ALL: [Flip; 4] = [Flip::Auto, Flip::Vertical, Flip::Horizontal, Flip::Off];

    /// The `flip` parameter for `sketch.redefine`; `None` leaves the choice to the command.
    pub fn param(self) -> Option<Value> {
        match self {
            Flip::Auto => None,
            Flip::Vertical => Some(json!("x")),
            Flip::Horizontal => Some(json!("y")),
            Flip::Off => Some(json!(false)),
        }
    }
}

/// Whether a `sketch.redefine` plane is a picked face. A face already faces outward, so the
/// command refuses a `flip` on it.
fn is_face(plane: &Value) -> bool {
    plane.get("face").is_some()
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub sketch: u64,
    pub candidate: Option<Value>,
    pub label: String,
    pub error: Option<String>,
    pub author_path: Option<Vec<u64>>,
    pub flip: Flip,
    /// The plane or face picked in the view that the Plane field last took (#12540): a new pick
    /// fills the field, one that was already selected when the panel opened does not.
    taken: Option<Sel>,
}

impl Draft {
    pub fn new(app: &SolveApp, sketch: u64) -> Self {
        let author_path = app.session.doc.feature(sketch).and_then(|feature| match &feature.kind {
            FeatureKind::Sketch { plane, .. } if plane_face_anchor(plane).is_some() => {
                plane_face_anchor(plane).map(|anchor| anchor.author_path.clone())
            }
            _ if feature.component == app.session.active_component => app.session.active_occurrence_path.clone(),
            _ => None,
        });
        Self { sketch, candidate: None, label: String::new(), error: None, author_path, flip: Flip::Auto, taken: picked_plane(app) }
    }

    fn choose(&mut self, plane: Value, label: String) {
        self.candidate = Some(plane);
        self.label = label;
        self.error = None;
    }

    pub fn commands(&self) -> Option<Vec<(String, Value)>> {
        let plane = self.candidate.as_ref()?;
        let mut params = json!({"sketch":self.sketch,"plane":plane});
        if let Some(path) = &self.author_path {
            params["author_path"] = json!(path);
        }
        if !is_face(plane)
            && let Some(flip) = self.flip.param()
        {
            params["flip"] = flip;
        }
        Some(vec![("sketch.redefine".into(), params)])
    }

    pub fn choose_saved_fixed(&mut self, app: &SolveApp, world: Plane) -> Result<(), String> {
        let doc = app.session.placed_document();
        let owner = doc.feature(self.sketch).ok_or("Sketch no longer exists")?.component;
        let path = self.author_path.clone().unwrap_or_else(|| doc.first_path(owner));
        if self.author_path.is_none()
            && path.iter().any(|id| {
                doc.occurrences
                    .iter()
                    .find(|o| o.id == *id)
                    .is_none_or(|selected| doc.occurrences.iter().filter(|o| o.component == selected.component).count() != 1)
            })
        {
            return Err("Select an exact author placement before converting this plane".into());
        }
        let frame = EmbossFace::component_frame(&doc, owner, &path).map_err(|error| error.to_string())?;
        mat_inverse(&frame).ok_or("Sketch author frame is invalid")?;
        self.author_path = Some(path);
        // Public commands take world geometry. Session maps Custom planes into
        // this exact author placement once, including redefine's saved path.
        self.choose(fixed_plane(world), "Fixed plane: independent of the source body".into());
        Ok(())
    }
}

pub fn clear(app: &mut SolveApp) {
    app.viewport.dialog_rect = None;
    app.tree.redefine = None;
    app.tree.redefine_draft = None;
}

pub fn commands(app: &SolveApp) -> Option<Vec<(String, Value)>> {
    let draft = app.tree.redefine_draft.as_ref()?;
    (app.tree.redefine == Some(draft.sketch)).then(|| draft.commands()).flatten()
}

fn attachment(app: &SolveApp, sketch: u64) -> FaceAttachmentStatus {
    app.session.placed_document().sketch_face_attachment(sketch, &app.session.model)
}

fn fixed_plane(plane: Plane) -> Value {
    json!({"origin":plane.origin,"x_dir":plane.x,"y_dir":plane.y})
}

/// A successful explicit pick is new even when it selects the same plane or face again.
pub(crate) fn selection_picked(app: &mut SolveApp) {
    if let Some(draft) = app.tree.redefine_draft.as_mut() {
        draft.taken = None;
    }
}

/// The selected item the Plane field can take: the first selected face, as the field always
/// took, else the first origin or construction plane.
fn picked_plane(app: &SolveApp) -> Option<Sel> {
    let selection = &app.session.selection;
    selection
        .iter()
        .find(|item| matches!(item, Sel::Face { .. }))
        .or_else(|| selection.iter().find(|item| matches!(item, Sel::Plane { .. })))
        .cloned()
}

/// What `sketch.redefine` gets for a picked face or plane, with the field's label.
fn pick(app: &SolveApp, selection: &Sel) -> Option<(Value, String)> {
    match selection {
        Sel::Face { .. } => Some((face_plane(app, selection)?, face_label(app, selection))),
        Sel::Plane { name } => {
            let known = Plane::named(name).is_some()
                || app.session.doc.find_feature(name).is_some_and(|feature| matches!(feature.kind, FeatureKind::ConstructionPlane { .. }));
            known.then(|| (json!(name), app.preferences.origin_plane_names.label(name).to_owned()))
        }
        _ => None,
    }
}

pub fn face_plane(app: &SolveApp, selection: &Sel) -> Option<Value> {
    match selection {
        Sel::Face { body, index, point } => {
            let doc = app.session.placed_document();
            let (_, _, _, path, _) = doc.body_frames_with_source(&app.session.model.state()).into_iter().find(|(world, _, _, _, _)| world == body)?;
            Some(json!({"face":point,"body":body,"index":index,"path":path}))
        }
        _ => None,
    }
}

/// What a sketch's plane is, for the Redefine Sketch Plane panel: `XY`, a construction plane's
/// name, or the plane it's offset from, turned from or flipped from (#5103).
pub(crate) fn plane_description(doc: &solidcraft_engine::doc::Document, plane: &PlaneRef) -> String {
    fn describe(doc: &solidcraft_engine::doc::Document, plane: &PlaneRef, depth: usize) -> String {
        let base = |b: &PlaneRef| if depth < 8 { describe(doc, b, depth + 1) } else { tr!("sketch_panel.plane_fixed").to_owned() };
        match plane {
            PlaneRef::Origin { name } => tr!("sketch_panel.plane_origin", plane = name),
            PlaneRef::Construction { feature, .. } => {
                doc.feature(feature.0).map(|f| f.name.clone()).unwrap_or_else(|| tr!("sketch_panel.plane_fixed").to_owned())
            }
            PlaneRef::Offset { base: b, distance } => tr!("sketch_panel.plane_offset", plane = &base(b), distance = distance),
            PlaneRef::AtAngle { base: b, angle, .. } => tr!("sketch_panel.plane_angle", plane = &base(b), angle = angle),
            PlaneRef::Flipped { base: b, .. } => tr!("sketch_panel.plane_flipped", plane = &base(b)),
            _ => tr!("sketch_panel.plane_fixed").to_owned(),
        }
    }
    describe(doc, plane, 0)
}

/// The name of the construction plane `candidate` names when it comes after `sketch` in the
/// timeline: Redefine then moves the sketch to just after it (#14675).
pub(crate) fn later_plane(doc: &solidcraft_engine::doc::Document, sketch: u64, candidate: Option<&Value>) -> Option<String> {
    let name = candidate?.as_str()?;
    let here = doc.feature_index(sketch)?;
    let at = doc.features.iter().position(|f| f.name == name && matches!(f.kind, FeatureKind::ConstructionPlane { .. }))?;
    (at > here).then(|| name.to_string())
}

fn face_label(app: &SolveApp, selection: &Sel) -> String {
    let Sel::Face { body, .. } = selection else { return String::new() };
    let placed = app.session.placed_document();
    if let Some((_, source, _, path, _)) =
        placed.body_frames_with_source(&app.session.model.state()).into_iter().find(|(world, _, _, _, _)| world == body)
    {
        format!("Face on {source} / {}", path_label(app, &path))
    } else {
        format!("Face on {body}")
    }
}

fn path_label(app: &SolveApp, path: &[u64]) -> String {
    if path.is_empty() {
        return "Root".into();
    }
    (1..=path.len())
        .map(|end| app.session.occurrence_placement(&path[..end]).map(|placement| placement.name).unwrap_or_else(|_| "Missing occurrence".into()))
        .collect::<Vec<_>>()
        .join(" / ")
}

pub fn panel(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(sketch) = app.tree.redefine else { return };
    if app.session.doc.feature(sketch).is_none() {
        clear(app);
        return;
    }
    let mut draft = app.tree.redefine_draft.take().filter(|draft| draft.sketch == sketch).unwrap_or_else(|| Draft::new(app, sketch));
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let status = attachment(app, sketch);
    let name = app.session.doc.feature(sketch).map(|feature| feature.name.as_str()).unwrap_or("Sketch");
    let selected = app.session.selection.iter().find(|selection| matches!(selection, Sel::Face { .. })).cloned();
    // A face or plane picked in the view while the panel is open fills the Plane field (#12540).
    let picked = picked_plane(app);
    if picked != draft.taken {
        draft.taken.clone_from(&picked);
        if let Some((plane, label)) = picked.as_ref().and_then(|selection| pick(app, selection)) {
            draft.choose(plane, label);
        }
    }
    let mut apply = false;
    let mut cancel = false;
    let t = Tokens::get();
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        app.tree.redefine_draft = Some(draft);
        return;
    }
    let side = crate::frame::Side::Right;
    let top = crate::shell::panel_top(app, viewport, viewport.bottom(), side);
    let docked = egui::pos2(side.anchor_x(viewport), top);
    let moved = crate::frame::dock_offset(ctx, "sc_redefine");
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let frame = ui_kit::Panel::feature_frame(ctx, app.ui.layout, side);
    let spec = solidcraft_engine::find_command("sketch.redefine");
    let command = spec.as_ref().map_or("", |s| solidcraft_ui_text::tr_command(s.id, s.label));
    let title = tr!("sketch_panel.redefine_title", command = command, name = name);
    let panel = ui_kit::Panel::new(&title, egui::Id::unique("sc_redefine"), anchor, drag_bounds, side, frame);
    let mut painted = false;
    let response = panel.window(ctx).show(ctx, |ui| {
        painted = ui.is_visible() && !ui.is_sizing_pass();
        let (closed, action) = panel.feature(
            ui,
            ui_kit::FeatureOptions {
                icon: spec.as_ref().map_or("", |s| s.icon),
                title: &title,
                drag_key: "sc_redefine",
                moved,
                docked,
                apply_label: None,
            },
            false,
            draft.candidate.is_some() && app.preview.error.is_none(),
            |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui_kit::text(
                    ui,
                    solidcraft_ui_text::tr_label(
                        "Choose a new plane. Sketch geometry and dimensions stay unchanged in its two-dimensional coordinates.",
                    ),
                    ui_kit::Text::Hint("tool"),
                );
                let saved_plane = match &status {
                    FaceAttachmentStatus::Healthy { plane, target, path } => {
                        let attached = tr!("sketch_panel.attached", body = &target.body, path = &path_label(app, path));
                        ui_kit::value_row(ui, "Attachment", &attached);
                        Some(*plane)
                    }
                    FaceAttachmentStatus::Lost { message, repair_plane } => {
                        ui.label(RichText::new(solidcraft_ui_text::tr_label("Face attachment lost")).color(t.error));
                        ui.label(message);
                        if repair_plane.is_some() {
                            ui.label(solidcraft_ui_text::tr_label(
                                "The dashed sketch is a saved plane guide. Select a new face to repair the attachment.",
                            ));
                        } else {
                            ui.label(solidcraft_ui_text::tr_label(
                                "The saved author occurrence is missing. Select a valid author placement before rebinding.",
                            ));
                        }
                        *repair_plane
                    }
                    FaceAttachmentStatus::Legacy { plane } => {
                        ui.label(solidcraft_ui_text::tr_label("Legacy face attachment. Rebinding to a certified face creates an exact attachment."));
                        *plane
                    }
                    FaceAttachmentStatus::Fixed { plane } => {
                        // Name the plane it's on now: an origin or construction plane (#5103).
                        if let Some(FeatureKind::Sketch { plane: on, .. }) = app.session.doc.feature(sketch).map(|f| &f.kind) {
                            let now = plane_description(&app.session.doc, on);
                            ui_kit::value_row(ui, "Current plane", &now);
                        }
                        ui.label(solidcraft_ui_text::tr_label("Sketch plane has no body-face attachment."));
                        *plane
                    }
                };
                ui_kit::divider(ui, "attachment");
                if matches!(&status, FaceAttachmentStatus::Lost { repair_plane: None, .. }) {
                    let author = app.session.doc.feature(sketch).map(|feature| feature.component);
                    let available = author == Some(app.session.active_component);
                    if ui
                        .add_enabled_ui(available, |ui| {
                            ui_kit::button(ui, solidcraft_ui_text::tr_label("Use active author placement"), ui_kit::Button::Normal)
                        })
                        .inner
                        .clicked()
                    {
                        draft.author_path = Some(app.session.active_occurrence_path.clone().unwrap_or_default());
                        draft.error = None;
                    }
                    if available && let Some(path) = &draft.author_path {
                        ui.label(tr!("sketch_panel.author", path = &path_label(app, path)));
                    }
                }
                ui_kit::row(ui, "Plane", |ui| {
                    let text = if draft.candidate.is_some() { draft.label.as_str() } else { tr!("dialog.select") };
                    let response = ui_kit::selection_field(ui, text, ui_kit::Selection { active: true, filled: draft.candidate.is_some() });
                    if response
                        .backing_on_hover_text(solidcraft_ui_text::tr_label(
                            "Choose a new plane. Sketch geometry and dimensions stay unchanged in its two-dimensional coordinates.",
                        ))
                        .clicked()
                        && let Some((plane, label)) = picked.as_ref().and_then(|selection| pick(app, selection))
                    {
                        draft.choose(plane, label);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    // The command takes the plane's id; the button and the choice show its name.
                    for plane in crate::prefs::OriginPlaneNames::PLANES {
                        let label = app.preferences.origin_plane_names.label(plane);
                        if ui_kit::button(ui, tr!("sketch_panel.use_plane", plane = label), ui_kit::Button::Normal).clicked() {
                            draft.choose(json!(plane), label.into());
                        }
                    }
                });
                for feature in &app.session.doc.features {
                    if matches!(feature.kind, FeatureKind::ConstructionPlane { .. })
                        && ui_kit::button(ui, &feature.name, ui_kit::Button::Normal).clicked()
                    {
                        draft.choose(json!(feature.name), feature.name.clone());
                    }
                }
                // Which way the sketch faces on its new plane (#25157), right under the plane
                // choices so it is in view at 1280x720. A face already faces outward, so the
                // choice stays visible but unavailable there.
                if let Some(candidate) = &draft.candidate {
                    let on_face = is_face(candidate);
                    let options = [
                        tr!("sketch_panel.flip_auto"),
                        tr!("sketch_panel.flip_vertical"),
                        tr!("sketch_panel.flip_horizontal"),
                        tr!("sketch_panel.flip_off"),
                    ];
                    let targets = ["redefine:flip:auto", "redefine:flip:vertical", "redefine:flip:horizontal", "redefine:flip:off"];
                    let reason = on_face.then(|| tr!("sketch_panel.flip_on_face"));
                    let mut chosen = Flip::ALL.iter().position(|flip| *flip == draft.flip).unwrap_or(0);
                    // The four choices take the panel's whole width: in the value column of a row
                    // their labels ran into each other at 1280x720.
                    ui.label(tr!("sketch_panel.flip"));
                    let changed = ui_kit::segmented(
                        ui,
                        &mut chosen,
                        &options,
                        ui_kit::Segments { enabled: &[!on_face; 4], disabled: &[reason; 4], targets: &targets, ..Default::default() },
                    );
                    if changed && let Some(flip) = Flip::ALL.get(chosen) {
                        draft.flip = *flip;
                        draft.error = None;
                    }
                    ui_kit::text(ui, tr!("sketch_panel.flip_hint"), ui_kit::Text::Hint("flip"));
                }
                if ui
                    .add_enabled_ui(selected.is_some(), |ui| {
                        ui_kit::button(ui, solidcraft_ui_text::tr_label("Reattach selected face"), ui_kit::Button::Normal)
                    })
                    .inner
                    .clicked()
                    && let Some(selection @ Sel::Face { .. }) = &selected
                    && let Some(plane) = face_plane(app, selection)
                {
                    let label = face_label(app, selection);
                    draft.choose(plane, label);
                }
                if ui
                    .add_enabled_ui(saved_plane.is_some(), |ui| {
                        ui_kit::button(ui, solidcraft_ui_text::tr_label("Use saved fixed plane"), ui_kit::Button::Normal)
                    })
                    .inner
                    .clicked()
                    && let Some(plane) = saved_plane
                    && let Err(error) = draft.choose_saved_fixed(app, plane)
                {
                    draft.error = Some(error);
                }
                if ui
                    .add_enabled_ui(selected.is_some(), |ui| {
                        ui_kit::button(ui, solidcraft_ui_text::tr_label("Use selected face as fixed plane"), ui_kit::Button::Normal)
                    })
                    .inner
                    .clicked()
                    && let Some(selection) = &selected
                    && let Some(mut plane) = face_plane(app, selection)
                {
                    plane["fixed"] = json!(true);
                    draft.choose(plane, "Fixed plane: independent of the selected body".into());
                }
                if draft.candidate.is_some() {
                    ui_kit::divider(ui, "attachment");
                    ui_kit::row(ui, "Preview", |ui| {
                        ui.label(solidcraft_ui_text::tr_label(&draft.label));
                    });
                    // A construction plane made after the sketch: the sketch moves after it (#14675).
                    if let Some(plane) = later_plane(&app.session.doc, sketch, draft.candidate.as_ref()) {
                        ui_kit::text(
                            ui,
                            &tr!("sketch_panel.redefine_moves_sketch", sketch = name, plane = &plane),
                            ui_kit::Text::Hint("moves_sketch"),
                        );
                    }
                }
                if let Some(error) = draft.error.as_ref().or(app.preview.error.as_ref()) {
                    ui.label(RichText::new(error).color(t.error));
                }
                ui_kit::ComputeStatus { text: None, busy: app.preview.busy, applying: false }
            },
        );
        cancel |= closed || action == ui_kit::Action::Cancel;
        apply |= action == ui_kit::Action::Ok;
    });
    app.viewport.dialog_rect = response.filter(|_| painted).map(|r| r.response.rect);
    if let Some(rect) = app.viewport.dialog_rect {
        crate::scenario::publish_rect("dialog:outer", rect);
        crate::scenario::publish_rect("dialog:card", rect);
    }
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        cancel = true;
        app.esc_handled = true;
    }
    if apply && let Some(commands) = draft.commands() {
        for (command, params) in commands {
            match app.run(&command, params) {
                Ok(_) => cancel = true,
                Err(error) => draft.error = Some(error),
            }
        }
    }
    if cancel {
        clear(app);
    } else {
        app.tree.redefine_draft = Some(draft);
    }
}

/// Only a lost reference's explicit saved author frame supplies a guide. It is
/// absent from ModelState, selection, snapping and all downstream evaluation.
pub fn lost_guide(app: &SolveApp) -> Option<(Plane, &solidcraft_engine::sketch::Sketch)> {
    let sketch = app.tree.redefine?;
    let FaceAttachmentStatus::Lost { repair_plane: Some(plane), .. } = attachment(app, sketch) else { return None };
    let FeatureKind::Sketch { sketch, .. } = &app.session.doc.feature(sketch)?.kind else { return None };
    Some((plane, sketch))
}

pub fn guide_lines(app: &SolveApp) -> Vec<Vec<Vec3>> {
    let Some((plane, sketch)) = lost_guide(app) else { return Vec::new() };
    (0..sketch.curves.len())
        .flat_map(|index| sketch.segs(index))
        .map(|segment| segment.polyline(0.05).into_iter().map(|point| plane.to_world(point)).collect())
        .collect()
}

pub fn display_guide_lines(app: &SolveApp, proj: &crate::viewport::Proj) -> Vec<Vec<Vec3>> {
    let Some((plane, sketch)) = lost_guide(app) else { return Vec::new() };
    let mut budget = solidcraft_engine::render::SamplingBudget::new(65_536, 262_144);
    (0..sketch.curves.len())
        .flat_map(|index| crate::sketch_display::curve_with_budget(sketch, index, &plane, proj, app.viewport.pixels_per_point(), &mut budget).parts)
        .collect()
}
