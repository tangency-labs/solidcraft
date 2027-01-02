//! Reviewable sketch-plane rebinding. Saved lost planes are repair guides, never model geometry.

use crate::dialogs::attachment::{self as placement, Form, Reference};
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
    /// normal; empty puts the sketch on the plane itself (#28821). With no new plane chosen it
    /// moves the sketch along the plane it is on, and empty leaves the sketch where it is (#30297).
    pub offset: String,
    /// The plane or face picked in the view that the Plane field last took (#12540): a new pick
    /// fills the field, one that was already selected when the panel opened does not.
    taken: Option<Sel>,
    saved: Option<Box<Form>>,
    local: Option<Box<Form>>,
    pub(crate) attachment_pick: Option<usize>,
    /// The face or plane the sketch is built on now, as the view lights it until a new plane is
    /// chosen (#30297). Found again only when the design changes ([`Draft::current_at`]).
    current: Vec<Sel>,
    /// The session revision `current` was found at.
    current_at: u64,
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
        let saved = app.session.doc.feature(sketch).and_then(|feature| {
            let FeatureKind::Sketch { plane: PlaneRef::Attached { attachment, .. }, .. } = &feature.kind else { return None };
            let frame = author_path
                .as_deref()
                .and_then(|path| EmbossFace::component_frame(&app.session.placed_document(), feature.component, path).ok())
                .unwrap_or_else(|| crate::dialogs::feature_frame(&app.session, feature.component));
            Some(Box::new(Form::from_saved(&app.session, attachment, &frame)))
        });
        Self {
            local: saved.clone(),
            saved,
            attachment_pick: None,
            sketch,
            candidate: None,
            label: String::new(),
            error: None,
            author_path,
            flip: Flip::Auto,
            offset: String::new(),
            taken: picked_plane(app),
            current: current_plane(app, sketch),
            current_at: app.session.revision,
        }
    }

    fn choose(&mut self, plane: Value, label: String) {
        self.attachment_pick = None;
        self.candidate = Some(plane);
        self.label = label;
        self.error = None;
    }

    /// Whether the sketch will be on a face: on the plane picked, else on the one it is on now. A
    /// face already faces outward, so Flip is not offered there and not sent.
    fn on_face(&self, doc: &Document) -> bool {
        match &self.candidate {
            Some(plane) => is_face(plane),
            None => current_ref(doc, self.sketch).is_some_and(|plane| plane_face_anchor(plane).is_some()),
        }
    }

    pub fn commands(&self, doc: &Document) -> Option<Vec<(String, Value)>> {
        let offset = self.offset.trim();
        let mut params = json!({"sketch":self.sketch});
        if self.local != self.saved {
            params["attachment"] = match &self.local {
                Some(form) => {
                    let value = form.value(doc);
                    if value.is_null() {
                        return None;
                    }
                    value
                }
                None => Value::Null,
            };
        }
        if let Some(path) = &self.author_path {
            params["author_path"] = json!(path);
        }
        match &self.candidate {
            Some(plane) => params["plane"] = plane.clone(),
            // A local edit keeps the exact support: flip and offset don't go with it.
            None if self.local != self.saved => {
                return (self.flip == Flip::Auto && offset.is_empty()).then(|| vec![("sketch.redefine".into(), params)]);
            }
            // Only the offset is new: the sketch stays on its plane or face.
            None if offset.is_empty() => return None,
            None => {}
        }
        if !self.on_face(doc)
            && let Some(flip) = self.flip.param()
        {
            params["flip"] = flip;
        }
        if !offset.is_empty() {
            // A bare number is in the design's unit; the command reads bare lengths as mm.
            params["offset"] = json!(crate::length_input::expression(doc, offset, Kind::Length));
        }
        Some(vec![("sketch.redefine".into(), params)])
    }

    fn take_selection(&mut self, app: &SolveApp) {
        let Some(index) = self.attachment_pick else {
            let picked = picked_plane(app);
            if picked != self.taken {
                self.taken.clone_from(&picked);
                if let Some((plane, label)) = picked.as_ref().and_then(|selection| pick(app, selection)) {
                    self.choose(plane, label);
                }
            }
            return;
        };
        let picked = app.session.selection.last();
        if picked == self.taken.as_ref() {
            return;
        }
        self.taken = picked.cloned();
        let (Some(item), Some(form)) = (picked, &mut self.local) else { return };
        let item = match item {
            Sel::ExternalSketchPoint { sketch, id } => Sel::SketchPoint { id: format!("{sketch}:{id}") },
            Sel::ExternalSketchCurve { sketch, id } if index == 1 => Sel::SketchCurve { sketch: Some(*sketch), id: id.clone() },
            Sel::Axis { .. } | Sel::Edge { .. } | Sel::SketchCurve { .. } if index == 1 => item.clone(),
            item if crate::selection::is_point(item) => item.clone(),
            _ => return,
        };
        match Reference::pick(app, index, &item) {
            Ok(reference) => {
                form.refs[index] = Some(reference);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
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

/// The Offset field's hint while it is empty: zero in the design's unit, "0 mm" or "0 in".
pub(crate) fn offset_hint(doc: &Document) -> String {
    crate::length_input::default(doc, "0")
}

/// The plane sketch `sketch` is on, as the design keeps it.
fn current_ref(doc: &Document, sketch: u64) -> Option<&PlaneRef> {
    match &doc.feature(sketch)?.kind {
        FeatureKind::Sketch { plane, .. } => Some(plane),
        _ => None,
    }
}

/// The offset sketch `sketch` has from the plane it is on, as the Offset field shows it while no
/// new plane is chosen; `None` on the plane itself.
fn current_offset(doc: &Document, sketch: u64) -> Option<String> {
    let plane = match current_ref(doc, sketch)?.support() {
        PlaneRef::Flipped { base, .. } => base.as_ref(),
        plane => plane,
    };
    match plane {
        PlaneRef::Offset { distance, .. } => Some(crate::length_input::stored(doc, distance.as_str())),
        _ => None,
    }
}

/// What the view lights while the panel is open (#30297): the face or plane the sketch is built
/// on now, so the user sees where the sketch is before choosing where it goes. Nothing once a new
/// plane is chosen: the selection and the preview show that one.
pub(crate) fn highlighted(app: &SolveApp) -> Vec<Sel> {
    match app.tree.redefine_draft.as_ref() {
        Some(draft) if app.tree.redefine == Some(draft.sketch) && draft.candidate.is_none() => draft.current.clone(),
        _ => Vec::new(),
    }
}

/// The face or plane sketch `sketch` is built on, as the view lights it: through any offset,
/// turn or flip to the plane they start from. An origin plane of the design, a construction
/// plane, or the face a sketch is attached to as the shown model has it now. Empty for other
/// planes, which have nothing of their own drawn in the view, and for a face that is gone.
fn current_plane(app: &SolveApp, sketch: u64) -> Vec<Sel> {
    let Some(feature) = app.session.doc.feature(sketch) else { return Vec::new() };
    let FeatureKind::Sketch { plane, .. } = &feature.kind else { return Vec::new() };
    let mut base = plane;
    for _ in 0..8 {
        match base {
            PlaneRef::Offset { base: b, .. }
            | PlaneRef::Flipped { base: b, .. }
            | PlaneRef::AtAngle { base: b, .. }
            | PlaneRef::Attached { base: b, .. }
            | PlaneRef::ThroughPoint { base: b, .. } => base = b.as_ref(),
            _ => break,
        }
    }
    match base {
        // A component's own origin planes are not the design's, which are the ones drawn. The
        // view draws them as XY, XZ and YZ; a sketch may keep an alias (`TOP`).
        PlaneRef::Origin { name } if feature.component == 0 => {
            let drawn = match name.trim().to_ascii_uppercase().as_str() {
                "XY" | "TOP" => "XY",
                "XZ" | "FRONT" => "XZ",
                "YZ" | "RIGHT" => "YZ",
                _ => return Vec::new(),
            };
            vec![Sel::Plane { name: drawn.into(), feature: None }]
        }
        PlaneRef::Construction { feature: id, .. } => solidcraft_engine::view::construction_planes(&app.session)
            .into_iter()
            .find(|(plane, _, _)| *plane == id.0)
            .map(|(plane, name, _)| Sel::Plane { name, feature: Some(plane) })
            .into_iter()
            .collect(),
        PlaneRef::Face { anchor: Some(anchor), .. } => anchored_faces(app, anchor),
        _ => Vec::new(),
    }
}

/// The faces an exact attachment holds on the bodies of its own placement, found by the
/// attachment's identity as the model is now, as the sketch finds them
/// ([`solidcraft_engine::doc::Document::anchored_body`]): on the body it was attached on while
/// that body has the face, else on the one piece a join split off that took it. The whole model,
/// not the bodies meshed so far while a design opens. That lookup includes the cap an edit of
/// its sketch replaced ([`solidcraft_engine::doc::Document::anchored_face_indices`]'s note),
/// which the sketch is placed on too, so it is lit. Empty when the sketch keeps only its saved
/// plane: no face holds it then, and nothing is lit rather than a guess.
fn anchored_faces(app: &SolveApp, anchor: &solidcraft_engine::doc::FaceAnchor) -> Vec<Sel> {
    let doc = app.session.placed_document();
    let placement: std::collections::HashSet<String> = doc
        .body_frames_with_source(&app.session.model.state())
        .into_iter()
        .filter(|(_, _, _, path, _)| *path == anchor.path)
        .map(|(world, _, _, _, _)| world)
        .collect();
    let world = crate::open_meshing::session_world(&app.session);
    let target = &anchor.target;
    let faces = |body: &solidcraft_engine::doc::ModelBody| doc.anchored_face_indices(&world, body, target).ok().map(|(indices, _)| indices);
    let ours: Vec<&solidcraft_engine::doc::ModelBody> = world.bodies.iter().filter(|body| placement.contains(&body.name)).collect();
    let found = ours.iter().filter(|body| body.definition_name() == target.body).find_map(|body| Some((*body, faces(body)?))).or_else(|| {
        let mut pieces = ours.iter().filter(|body| body.definition_name() != target.body).filter_map(|body| Some((*body, faces(body)?)));
        match (pieces.next(), pieces.next()) {
            (Some(piece), None) => Some(piece),
            _ => None,
        }
    });
    let Some((body, indices)) = found else { return Vec::new() };
    indices
        .into_iter()
        .map(|index| {
            let point = solidcraft_engine::doc::face_anchor::face_centroid(body, &[index]).unwrap_or(Vec3::ZERO);
            Sel::Face { body: body.name.clone(), index, point }
        })
        .collect()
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
            // A bare number is millimetres, as the design keeps it: shown with its unit (#30297).
            PlaneRef::Offset { base: b, distance } => {
                tr!("sketch_panel.plane_offset", plane = &base(b), distance = &crate::length_input::stored(doc, distance.as_str()))
            }
            PlaneRef::Attached { base: b, .. } => base(b),
            PlaneRef::AtAngle { base: b, angle, .. } => tr!("sketch_panel.plane_angle", plane = &base(b), angle = angle),
            PlaneRef::Flipped { base: b, .. } => tr!("sketch_panel.plane_flipped", plane = &base(b)),
            // A face a sketch is attached to: its body, and the placement holding it when the body
            // is inside a component (#30297).
            PlaneRef::Face { anchor: Some(anchor), .. } if anchor.path.is_empty() => tr!("sketch_panel.plane_face", body = &anchor.target.body),
            PlaneRef::Face { anchor: Some(anchor), .. } => {
                tr!("sketch_panel.plane_face_in", body = &anchor.target.body, path = &solidcraft_engine::doc::project::path_label(doc, &anchor.path))
            }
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
    draft.take_selection(app);
    let mut apply = false;
    let mut cancel = false;
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        app.tree.redefine_draft = Some(draft);
        return;
    }
    let side = crate::frame::Side::Right;
    let top = crate::shell::panel_top(app, viewport, viewport.bottom(), side);
    let edge = egui::pos2(side.anchor_x(viewport), top);
    let moved = crate::frame::dock_offset(ctx, "sc_redefine");
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let by_bar = crate::dialogs::bar_docked(
        app,
        ctx,
        "sketch.redefine",
        egui::Id::unique("sc_redefine"),
        drag_bounds,
        egui::vec2(crate::frame::DIALOG_MIN_W, 200.0),
    );
    let docked = by_bar.map_or(edge, |b| b.at);
    let card_room = by_bar.filter(|_| moved == egui::Vec2::ZERO).map_or(drag_bounds, |b| b.room);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let frame = ui_kit::Panel::feature_frame(ctx, app.ui.layout, side);
    let spec = solidcraft_engine::find_command("sketch.redefine");
    let command = spec.as_ref().map_or("", |s| solidcraft_ui_text::tr_command(s.id, s.label));
    let title = tr!("sketch_panel.redefine_title", command = command, name = name);
    let panel = ui_kit::Panel::new(&title, egui::Id::unique("sc_redefine"), anchor, card_room, side, frame);
    use crate::tool_form::host::{ToolActions, ToolHeader, ToolHost};
    let header = ToolHeader { icon: spec.as_ref().map_or("", |s| s.icon), title: &title };
    let ready = draft.commands(&app.session.doc).is_some() && app.preview.error.is_none();
    let host = ToolHost::new(panel, header, ToolActions::confirm(ready), "sc_redefine", moved, docked);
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
    crate::dialogs::settle_bar_docked(ctx, by_bar, moved, app.viewport.dialog_rect);
    if let (Some(by), Some(rect)) = (crate::frame::dock_dropped(ctx, "sc_redefine"), app.viewport.dialog_rect) {
        let offset = crate::frame::dock_offset(ctx, "sc_redefine");
        crate::dialogs::bar_drop(app, ctx, ("sketch.redefine", "sc_redefine"), drag_bounds, rect.translate(by), offset, docked - edge);
    }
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
    // An undo or a rebuild while the panel is open can move or renumber the lit face. Not while a
    // new plane is chosen, when nothing is lit and the preview changes the design.
    if draft.candidate.is_none() && draft.current_at != app.session.revision {
        draft.current = current_plane(app, sketch);
        draft.current_at = app.session.revision;
    }
    let status = attachment(app, sketch);
    let name = app.session.doc.feature(sketch).map(|feature| feature.name.as_str()).unwrap_or("Sketch");
    let selected = app.session.selection.iter().find(|selection| matches!(selection, Sel::Face { .. })).cloned();
    const HELP: &str = "Choose a new plane. Sketch geometry and dimensions stay unchanged in its two-dimensional coordinates.";
    let help = if draft.local.is_some() && draft.candidate.is_none() { tr!("attachment.keep") } else { solidcraft_ui_text::tr_label(HELP) };
    render(host, [Field::hint("tool", help)]);
    let saved_plane = match &status {
        // Where the sketch is, in the words the other planes get: "A face of Body1, offset by
        // 10 mm" (#30297), instead of the body and its placement path.
        FaceAttachmentStatus::Healthy { plane, .. } => {
            if let Some(FeatureKind::Sketch { plane: on, .. }) = app.session.doc.feature(sketch).map(|f| &f.kind) {
                render(host, [Field::value("current_plane", "Current plane", &plane_description(&app.session.doc, on))]);
            }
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
    local_fields(app, draft, host);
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
                active: draft.attachment_pick.is_none(),
                filled,
                tip: solidcraft_ui_text::tr_label(HELP),
                clear_tip: "",
                handles: ["dialog:Plane", ""],
                pick: &mut pick_plane,
                clear: &mut clear,
            },
        )],
    );
    if clear {
        draft.candidate = None;
        draft.label.clear();
        draft.error = None;
        draft.taken = picked_plane(app);
    }
    if pick_plane {
        draft.attachment_pick = None;
        draft.taken = picked_plane(app);
        if let Some((plane, label)) = draft.taken.as_ref().and_then(|selection| pick(app, selection)) {
            draft.choose(plane, label);
        }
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
    // Empty is no offset; the hint says so in the design's unit, as other offset fields read
    // (#30098), without changing what the field holds. Until a new plane is chosen, empty is the
    // offset the sketch has, and another one moves it along the plane it is on (#30297).
    let current = if draft.candidate.is_none() { current_offset(&app.session.doc, sketch) } else { None };
    let empty = current.unwrap_or_else(|| offset_hint(&app.session.doc));
    host.show([Field::expr("redefine_offset", tr!("constrain.offset"), &mut draft.offset, &empty)]);
    let from = if draft.candidate.is_some() { tr!("sketch_panel.offset_from_new") } else { tr!("sketch_panel.offset_from_current") };
    render(host, [Field::hint("offset_from_new", from)]);
    if draft.offset != before {
        draft.error = None;
    }
    let on_face = draft.on_face(&app.session.doc);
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

fn local_fields(app: &SolveApp, draft: &mut Draft, host: &mut impl ToolBody) {
    let enabled = placement::enabled(host, draft.local.is_some());
    if enabled != draft.local.is_some() {
        draft.local = enabled.then(|| draft.saved.clone().unwrap_or_default());
        draft.attachment_pick = None;
        draft.taken = picked_plane(app);
        draft.error = None;
    }
    let Some(form) = &mut draft.local else { return };
    for (index, (id, label)) in [("attachment_origin", tr!("ui.origin")), ("attachment_direction", tr!("ui.direction"))].into_iter().enumerate() {
        let slot = &mut form.refs[index];
        let text = slot.as_ref().map(|reference| match &reference.item {
            Sel::Vertex { point, .. } => crate::snap_wake::label(*point),
            item => crate::select_other::label(app, item),
        });
        let (mut pick, mut clear) = (false, false);
        render(
            host,
            [Field::control(
                id,
                Control::Pick {
                    label,
                    text: text.as_deref().unwrap_or(tr!("dialog.select")),
                    active: draft.attachment_pick == Some(index),
                    filled: slot.is_some(),
                    tip: tr!("attachment.help"),
                    clear_tip: tr!("ui.clear"),
                    handles: [&format!("dialog:{id}"), &format!("dialog:clear_{id}")],
                    pick: &mut pick,
                    clear: &mut clear,
                },
            )],
        );
        if clear {
            *slot = None;
            draft.error = None;
        }
        if pick || clear {
            draft.attachment_pick = Some(index);
            draft.taken = app.session.selection.last().cloned();
        }
    }
    let directed = form.refs[1].is_some();
    form.placement(host, &app.session.doc, directed);
    if form.value(&app.session.doc).is_null() {
        render(host, [Field::hint("attachment_empty", tr!("attachment.empty"))]);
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
