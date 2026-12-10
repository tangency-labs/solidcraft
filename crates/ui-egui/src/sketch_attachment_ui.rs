//! Reviewable sketch-plane rebinding. Saved lost planes are repair guides, never model geometry.

use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::{Control, Field};
use cad_values::{Plane, Vec3};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_engine::doc::face_anchor::plane_face_anchor;
use solidcraft_engine::doc::{Document, EmbossFace, FaceAttachmentStatus, FeatureKind, PlaneRef, mat_inverse};
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::ui_kit;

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
    /// `sketch.redefine`'s `offset` as typed: a length or expression along the new plane's
    /// normal; empty puts the sketch on the plane itself (#28821). It opens at zero in the
    /// design's unit, as the other dialogs' offset fields do (#30098).
    pub offset: String,
    /// The zero the Offset field opened with. Left as it is, it sends no offset, as an empty
    /// field does, even when the design's unit changes while the panel is open.
    zero: String,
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
        let zero = crate::length_input::default(&app.session.doc, "0");
        Self {
            sketch,
            candidate: None,
            label: String::new(),
            error: None,
            author_path,
            flip: Flip::Auto,
            offset: zero.clone(),
            zero,
            taken: picked_plane(app),
        }
    }

    fn choose(&mut self, plane: Value, label: String) {
        self.candidate = Some(plane);
        self.label = label;
        self.error = None;
    }

    pub fn commands(&self, doc: &Document) -> Option<Vec<(String, Value)>> {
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
        let offset = self.offset.trim();
        // The untouched zero is no offset, as an empty field is: the sketch goes on the plane
        // itself, with no offset input to name.
        if !offset.is_empty() && offset != self.zero {
            // A bare number is in the design's unit; the command reads bare lengths as mm.
            params["offset"] = json!(crate::length_input::expression(doc, offset, Kind::Length));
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
    (app.tree.redefine == Some(draft.sketch)).then(|| draft.commands(&app.session.doc)).flatten()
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
        Sel::Plane { name, feature } => {
            // A construction plane by its id when the pick carries one: another can share its name (#28984).
            let key = Sel::pick_key(name, *feature);
            let known = (feature.is_none() && Plane::named(name).is_some())
                || app.session.doc.find_feature(&key).is_some_and(|feature| matches!(feature.kind, FeatureKind::ConstructionPlane { .. }));
            known.then(|| (json!(key), app.preferences.origin_plane_names.label(name).to_owned()))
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
            // A sketch's plane: the sketch, by name, as a construction plane is.
            PlaneRef::Sketch { sketch } => {
                doc.feature(sketch.0).map(|f| f.name.clone()).unwrap_or_else(|| tr!("sketch_panel.plane_fixed").to_owned())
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
    let name = app.session.doc.feature(sketch).map(|feature| feature.name.as_str()).unwrap_or("Sketch");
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
    use crate::tool_form::host::{ToolActions, ToolHeader, ToolHost};
    let header = ToolHeader { icon: spec.as_ref().map_or("", |s| s.icon), title: &title };
    let host =
        ToolHost::new(panel, header, ToolActions::confirm(draft.candidate.is_some() && app.preview.error.is_none()), "sc_redefine", moved, docked);
    let mut painted = false;
    let response = host.panel.window(ctx).show(ctx, |ui| {
        painted = ui.is_visible() && !ui.is_sizing_pass();
        let (closed, action) = host.show(ui, None, |ui| {
            crate::dialogs::tool_body::desktop_fields(ui, |host| fields(app, &mut draft, host));
            ui_kit::ComputeStatus { text: None, busy: app.preview.busy, applying: false }
        });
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
    if apply && let Some(commands) = draft.commands(&app.session.doc) {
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

/// The same attachment choices and draft transitions for every tool host.
pub(crate) fn fields(app: &SolveApp, draft: &mut Draft, host: &mut impl ToolBody) {
    let sketch = draft.sketch;
    let status = attachment(app, sketch);
    let name = app.session.doc.feature(sketch).map(|feature| feature.name.as_str()).unwrap_or("Sketch");
    let selected = app.session.selection.iter().find(|selection| matches!(selection, Sel::Face { .. })).cloned();
    const HELP: &str = "Choose a new plane. Sketch geometry and dimensions stay unchanged in its two-dimensional coordinates.";
    render(host, [Field::hint("tool", solidcraft_ui_text::tr_label(HELP))]);
    let saved_plane = match &status {
        FaceAttachmentStatus::Healthy { plane, target, path } => {
            let attached = tr!("sketch_panel.attached", body = &target.body, path = &path_label(app, path));
            render(host, [Field::value("attachment", "Attachment", &attached)]);
            Some(*plane)
        }
        FaceAttachmentStatus::Lost { message, repair_plane } => {
            let repair_hint = if repair_plane.is_some() {
                "The dashed sketch is a saved plane guide. Select a new face to repair the attachment."
            } else {
                "The saved author occurrence is missing. Select a valid author placement before rebinding."
            };
            render(
                host,
                [
                    Field::error_status("attachment_error", solidcraft_ui_text::tr_label("Face attachment lost")),
                    Field::hint("attachment_reason", message),
                    Field::hint("repair", solidcraft_ui_text::tr_label(repair_hint)),
                ],
            );
            *repair_plane
        }
        FaceAttachmentStatus::Legacy { plane } => {
            render(
                host,
                [Field::hint(
                    "legacy_attachment",
                    solidcraft_ui_text::tr_label("Legacy face attachment. Rebinding to a certified face creates an exact attachment."),
                )],
            );
            *plane
        }
        FaceAttachmentStatus::Fixed { plane } => {
            if let Some(FeatureKind::Sketch { plane: on, .. }) = app.session.doc.feature(sketch).map(|f| &f.kind) {
                render(host, [Field::value("current_plane", "Current plane", &plane_description(&app.session.doc, on))]);
            }
            render(host, [Field::hint("fixed_attachment", solidcraft_ui_text::tr_label("Sketch plane has no body-face attachment."))]);
            *plane
        }
    };
    if matches!(&status, FaceAttachmentStatus::Lost { repair_plane: None, .. }) {
        let available = app.session.doc.feature(sketch).map(|feature| feature.component) == Some(app.session.active_component);
        let mut choose_author = false;
        render(host, [Field::action("choose_author", solidcraft_ui_text::tr_label("Use active author placement"), available, &mut choose_author)]);
        if choose_author {
            draft.author_path = Some(app.session.active_occurrence_path.clone().unwrap_or_default());
            draft.error = None;
        }
        if available && let Some(path) = &draft.author_path {
            render(host, [Field::hint("author", &tr!("sketch_panel.author", path = &path_label(app, path)))]);
        }
    }
    let filled = draft.candidate.is_some();
    let text = if filled { draft.label.as_str() } else { tr!("dialog.select") };
    let (mut pick_plane, mut clear) = (false, false);
    render(
        host,
        [Field::control(
            "plane",
            Control::Pick {
                label: "Plane",
                text,
                active: true,
                filled,
                tip: solidcraft_ui_text::tr_label(HELP),
                clear_tip: "",
                handles: ["dialog:Plane", ""],
                pick: &mut pick_plane,
                clear: &mut clear,
            },
        )],
    );
    if pick_plane && let Some((plane, label)) = draft.taken.as_ref().and_then(|selection| pick(app, selection)) {
        draft.choose(plane, label);
    }
    for plane in crate::prefs::OriginPlaneNames::PLANES {
        let label = app.preferences.origin_plane_names.label(plane);
        let mut choose = false;
        render(host, [Field::action(plane, &tr!("sketch_panel.use_plane", plane = label), true, &mut choose)]);
        if choose {
            draft.choose(json!(plane), label.into());
        }
    }
    for feature in &app.session.doc.features {
        if matches!(feature.kind, FeatureKind::ConstructionPlane { .. }) {
            let mut choose = false;
            render(host, [Field::action(&format!("construction_plane_{}", feature.id), &feature.name, true, &mut choose)]);
            if choose {
                draft.choose(json!(feature.name), feature.name.clone());
            }
        }
    }
    let before = draft.offset.clone();
    host.show([Field::expr("redefine_offset", tr!("constrain.offset"), &mut draft.offset, "")]);
    if draft.offset != before {
        draft.error = None;
    }
    let on_face = draft.candidate.as_ref().is_some_and(is_face);
    let options =
        [tr!("sketch_panel.flip_auto"), tr!("sketch_panel.flip_vertical"), tr!("sketch_panel.flip_horizontal"), tr!("sketch_panel.flip_off")];
    let mut chosen = Flip::ALL.iter().position(|flip| *flip == draft.flip).unwrap_or(0);
    let before = chosen;
    let hint = if on_face { tr!("sketch_panel.flip_on_face") } else { tr!("sketch_panel.flip_hint") };
    render(host, [Field::choice("redefine_flip", tr!("sketch_panel.flip"), &mut chosen, &options).enabled(!on_face), Field::hint("flip", hint)]);
    if chosen != before
        && let Some(flip) = Flip::ALL.get(chosen)
    {
        draft.flip = *flip;
        draft.error = None;
    }
    let (mut attach, mut saved, mut fixed) = (false, false, false);
    render(
        host,
        [
            Field::action("reattach", solidcraft_ui_text::tr_label("Reattach selected face"), selected.is_some(), &mut attach),
            Field::action("saved", solidcraft_ui_text::tr_label("Use saved fixed plane"), saved_plane.is_some(), &mut saved),
            Field::action("fixed", solidcraft_ui_text::tr_label("Use selected face as fixed plane"), selected.is_some(), &mut fixed),
        ],
    );
    if attach
        && let Some(selection @ Sel::Face { .. }) = &selected
        && let Some(plane) = face_plane(app, selection)
    {
        draft.choose(plane, face_label(app, selection));
    }
    if saved
        && let Some(plane) = saved_plane
        && let Err(error) = draft.choose_saved_fixed(app, plane)
    {
        draft.error = Some(error);
    }
    if fixed
        && let Some(selection) = &selected
        && let Some(mut plane) = face_plane(app, selection)
    {
        plane["fixed"] = json!(true);
        draft.choose(plane, "Fixed plane: independent of the selected body".into());
    }
    if draft.candidate.is_some() {
        render(host, [Field::value("preview", "Preview", solidcraft_ui_text::tr_label(&draft.label))]);
        if let Some(plane) = later_plane(&app.session.doc, sketch, draft.candidate.as_ref()) {
            render(host, [Field::hint("moves_sketch", &tr!("sketch_panel.redefine_moves_sketch", sketch = name, plane = &plane))]);
        }
    }
    if let Some(error) = draft.error.as_ref().or(app.preview.error.as_ref()) {
        render(host, [Field::error_status("error", error)]);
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
