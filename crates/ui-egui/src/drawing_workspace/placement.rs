use cad_values::Vec2;
use egui::{Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::drawing::{
    Drawing,
    fold::Axonometry,
    view::{Beside, kept_turn},
};
use solidcraft_engine::doc::drawing_view::ViewDirection;
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::geom::Vec3Geom;
use solidcraft_engine::geom::drawing_view::{NamedView, ProjectedSide, Scale};
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_engine::geom::paper::Scene;
use solidcraft_engine::render::VisualStyle;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id;

use crate::{SolveApp, drawing_sheet_page::Marks, ui_kit};

pub(super) const PRINCIPAL_ORIENTATIONS: [(NamedView, &str, &str); 6] = [
    (NamedView::Front, "front", "ui.front"),
    (NamedView::Top, "top", "ui.top"),
    (NamedView::Right, "right", "ui.right"),
    (NamedView::Left, "left", "ui.drawing_panel.left"),
    (NamedView::Bottom, "bottom", "ui.bottom"),
    (NamedView::Back, "back", "ui.back"),
];

pub(super) const ISOMETRIC_ORIENTATIONS: [(NamedView, &str, &str); 4] = [
    (NamedView::IsoFrontRight, "iso_front_right", "ui.drawing_panel.iso_front_right"),
    (NamedView::IsoFrontLeft, "iso_front_left", "ui.drawing_panel.iso_front_left"),
    (NamedView::IsoBackRight, "iso_back_right", "ui.drawing_panel.iso_back_right"),
    (NamedView::IsoBackLeft, "iso_back_left", "ui.drawing_panel.iso_back_left"),
];

const QUARTER_TURNS: [(f64, &str); 4] = [(0.0, "0°"), (90.0, "90°"), (180.0, "180°"), (270.0, "270°")];
/// The reductions and enlargements of ISO 5455, with 1:4 and 4:1 (#32932). After them the list
/// has one more entry, for a scale typed in.
const SCALES: [&str; 15] = ["1:200", "1:100", "1:50", "1:20", "1:10", "1:5", "1:4", "1:2", "1:1", "2:1", "4:1", "5:1", "10:1", "20:1", "50:1"];
/// Where the panel starts: 1:1.
const FULL_SIZE: usize = 8;
const STYLES: [VisualStyle; 2] = [VisualStyle::Visible, VisualStyle::VisibleHidden];

/// Parse an angle typed in degrees (with an optional `°` or `deg` suffix), normalized to
/// `0..360°` in steps of `0.01°` via [`kept_turn`].
pub(super) fn parse_angle_deg(typed: &str) -> Option<f64> {
    let stripped = typed.trim().trim_end_matches('°').trim().trim_end_matches("deg").trim();
    ui_kit::parse_number(stripped).map(kept_turn)
}

/// Format a normalized angle (`0..360°`, `0.01°` precision) without trailing decimal zeros.
pub(super) fn format_angle_deg(degrees: f64) -> String {
    let kept = kept_turn(degrees);
    let formatted = format!("{kept:.2}");
    formatted.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Result of [`orientation_picker`]: whether the angle can be used, and whether a chip, quarter-turn
/// or Enter in the angle field should apply the orientation now.
pub(super) struct OrientationPick {
    pub valid: bool,
    pub apply: bool,
}

/// Orientation chips (all six principal views and all four isometric corners) and in-plane
/// rotation controls (`0°`, `90°`, `180°`, `270°` quick buttons plus a custom angle in degrees),
/// shared between the Base View placement panel and the Edit View panel.
pub(super) fn orientation_picker(ui: &mut egui::Ui, prefix: &str, selected: &mut Option<NamedView>, angle: &mut String) -> OrientationPick {
    let mut apply = false;
    let mut chip_group = |ui: &mut egui::Ui, items: &[(NamedView, &str, &str)]| {
        ui.horizontal_wrapped(|ui| {
            for &(view, slug, label) in items {
                let style = if *selected == Some(view) { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small };
                let response = ui_kit::button(ui, tr_by_id(label), style);
                crate::scenario::publish_target(&format!("{prefix}:orientation:{slug}"), response.rect);
                if response.clicked() {
                    *selected = Some(view);
                    apply = true;
                }
            }
        });
    };
    chip_group(ui, &PRINCIPAL_ORIENTATIONS);
    chip_group(ui, &ISOMETRIC_ORIENTATIONS);
    if selected.is_none() {
        ui_kit::text(ui, tr!("ui.drawing_panel.custom_orientation"), ui_kit::Text::Note("base_view_custom_orientation"));
        return OrientationPick { valid: true, apply: false };
    }
    let parsed = parse_angle_deg(angle);
    ui.horizontal_wrapped(|ui| {
        for &(deg, label) in &QUARTER_TURNS {
            let style = if parsed == Some(deg) { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small };
            let response = ui_kit::button(ui, label, style);
            crate::scenario::publish_target(&format!("{prefix}:angle:{}", deg as i32), response.rect);
            if response.clicked() {
                *angle = format_angle_deg(deg);
                apply = true;
            }
        }
    });
    let angle_row = ui.scope(|ui| ui_kit::text_row(ui, tr!("ui.drawing_panel.angle"), angle, "0°"));
    crate::scenario::publish_handle(&format!("{prefix}:angle"), angle_row.response.rect.right_center() - vec2(12.0, 0.0));
    let (enter, _) = angle_row.inner;
    let valid = parse_angle_deg(angle).is_some();
    if !valid {
        ui_kit::text(ui, tr!("ui.drawing_panel.angle_invalid"), ui_kit::Text::Error("base_view_angle_invalid"));
    }
    if enter && valid {
        apply = true;
    }
    OrientationPick { valid, apply: apply && valid }
}

/// Writes a base view's direction through `drawing.view.edit`. One undo step.
pub(super) fn apply_orientation(app: &mut SolveApp, view: u64, named: NamedView, degrees: f64) -> bool {
    match app.run("drawing.view.edit", json!({"view": encode(view), "set": {"view": ViewDirection::rotated(named, degrees)}})) {
        Ok(_) => true,
        Err(error) => {
            super::say_refused(app, "drawing.view.edit", &error);
            false
        }
    }
}

/// What a base view can draw: the whole design, then every component occurrence nested ones
/// included, parents before their children, each with the occurrence path `drawing.view.base`
/// takes as `source.occurrences`.
pub(super) fn sources(doc: &Document) -> Vec<(String, Option<Vec<u64>>)> {
    let mut found: Vec<(Vec<u64>, String)> =
        doc.occurrences.iter().filter_map(|occurrence| Some((doc.occurrence_path(occurrence.id)?, occurrence.name.clone()))).collect();
    found.sort();
    let mut list = vec![(doc.name.clone(), None)];
    list.extend(found.into_iter().map(|(path, name)| (name, Some(path))));
    list
}

pub(super) struct Placement {
    owner: (u64, u64, u64),
    orientation: NamedView,
    angle: String,
    /// The design's named view a base view looks along, by name, in place of `orientation` and `angle`.
    saved: Option<String>,
    scale: usize,
    /// The scale typed in, used when `scale` is the entry after [`SCALES`].
    typed_scale: String,
    /// Whether a base view follows its sheet's scale, when the sheet has one; `scale` otherwise.
    as_sheet: bool,
    style: usize,
    parent: Option<u64>,
    /// Whether the Orientation buttons can act: on the base view being placed, or on a parent that
    /// is a base view. A projected parent looks from its side of its own parent, and the command
    /// refuses to turn it (#31852).
    orientable: bool,
    /// The occurrence path a base view draws (`None`: the whole design).
    source: Option<Vec<u64>>,
    key: Option<(u64, Value)>,
    preview: Option<Marks>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<std::sync::mpsc::Receiver<Option<Marks>>>,
    #[cfg(not(target_arch = "wasm32"))]
    starter: crate::worker::Starter,
}

impl Placement {
    pub(super) fn new(app: &SolveApp) -> Option<Self> {
        Some(Self {
            owner: (app.session.uid, app.session.drawing("drawing.view.base").ok()?.id, super::active_sheet(app)?),
            orientation: NamedView::Front,
            angle: "0".into(),
            saved: None,
            scale: FULL_SIZE,
            typed_scale: String::new(),
            as_sheet: true,
            style: 0,
            parent: None,
            orientable: true,
            source: None,
            key: None,
            preview: None,
            #[cfg(not(target_arch = "wasm32"))]
            worker: None,
            #[cfg(not(target_arch = "wasm32"))]
            starter: crate::worker::Starter::default(),
        })
    }

    pub(super) fn from_parent(app: &SolveApp, parent: u64) -> Option<Self> {
        let mut placement = Self::new(app)?;
        let drawing = app.session.drawing("drawing.view.projected").ok()?;
        if drawing.view(parent)?.sheet != placement.owner.2 {
            return None;
        }
        drawing.can_project_from(parent).ok()?;
        placement.parent = Some(parent);
        placement.orientable = matches!(drawing.view(parent)?.kind, solidcraft_engine::doc::drawing::view::ViewKind::Base { .. });
        Some(placement)
    }

    /// The named view the Orientation buttons show as chosen.
    #[cfg(test)]
    pub(super) fn orientation(&self) -> NamedView {
        self.orientation
    }

    /// Draw the whole design (`None`) or one occurrence path, as the model drop-down does.
    #[cfg(test)]
    pub(super) fn choose_source(&mut self, path: Option<Vec<u64>>) {
        self.source = path;
    }

    #[cfg(test)]
    pub(super) fn request(&self, drawing: &Drawing) -> Option<Value> {
        self.request_at(drawing, Vec2::new(0.0, 0.0))
    }

    /// The request the preview snapshots with the pointer at `cursor` on the sheet.
    #[cfg(test)]
    pub(super) fn request_at(&self, drawing: &Drawing, cursor: Vec2) -> Option<Value> {
        self.target(drawing, cursor).map(|(_, _, request)| request)
    }

    /// Base View's placement looking isometric from the front right: the ribbon's Pictorial View (#18995).
    pub(super) fn pictorial(app: &SolveApp) -> Option<Self> {
        let mut placement = Self::new(app)?;
        placement.orientation = NamedView::IsoFrontRight;
        Some(placement)
    }

    /// The `view` the commands take: the named view chosen, or the orientation at its angle.
    fn direction(&self) -> Option<Value> {
        if let Some(name) = &self.saved {
            return Some(json!({"saved": name}));
        }
        let degrees = parse_angle_deg(&self.angle)?;
        Some(json!(ViewDirection::rotated(self.orientation, degrees)))
    }

    /// The scale of the sheet it places on.
    pub(super) fn sheet_scale(&self, drawing: &Drawing) -> Option<Scale> {
        drawing.own_scale(self.owner.2)
    }

    /// The scale of its sheet that the view being placed follows.
    fn followed(&self, drawing: &Drawing) -> Option<Scale> {
        self.sheet_scale(drawing).filter(|_| self.as_sheet && self.parent.is_none())
    }

    /// The scale chosen in the list when the view does not follow its sheet's: the listed one, or
    /// the one typed in when it reads as a scale (`None` when it does not).
    fn own_scale(&self) -> Option<String> {
        match SCALES.get(self.scale) {
            Some(listed) => Some((*listed).to_owned()),
            None => super::panels::typed_scale(&self.typed_scale).map(|scale| scale.to_string()),
        }
    }

    /// The scale a base view is placed at: its sheet's when it follows that, else its own (`None`
    /// when a typed scale does not read as one: nothing is previewed or placed until it does).
    fn scale(&self, drawing: &Drawing) -> Option<String> {
        match self.followed(drawing) {
            Some(scale) => Some(scale.to_string()),
            None => self.own_scale(),
        }
    }

    /// Stop following the sheet's scale, choose the list's last entry and type `text` as the scale.
    #[cfg(test)]
    pub(super) fn type_scale(&mut self, text: &str) {
        self.as_sheet = false;
        self.scale = SCALES.len();
        self.typed_scale = text.to_owned();
    }

    /// Stop following the sheet's scale and choose a listed scale by its text.
    #[cfg(test)]
    pub(super) fn choose_scale(&mut self, listed: &str) -> bool {
        let found = SCALES.iter().position(|scale| *scale == listed);
        self.as_sheet = false;
        self.scale = found.unwrap_or(self.scale);
        found.is_some()
    }

    /// The Scale choice: on a sheet with a scale, following it comes first; after the listed
    /// scales comes one more entry, for a scale typed in (#32932).
    fn scale_field(&mut self, ui: &mut egui::Ui, sheet: Option<Scale>) {
        let as_sheet = sheet.map(|scale| tr!("ui.drawing_panel.scale_as_sheet", scale = &scale.to_string()));
        let first = usize::from(as_sheet.is_some());
        let other = tr!("ui.drawing_panel.scale_other");
        let labels: Vec<&str> = as_sheet.as_deref().into_iter().chain(SCALES).chain(std::iter::once(other)).collect();
        let mut chosen = if first == 1 && self.as_sheet { 0 } else { self.scale + first };
        let row = ui_kit::choice_row(ui, tr!("ui.scale"), "base_view_scale", &mut chosen, &labels);
        crate::scenario::publish_handle("drawing:placement:scale", row.rect.right_center() - vec2(12.0, 0.0));
        if first == 1 {
            self.as_sheet = chosen == 0;
        }
        if let Some(scale) = chosen.checked_sub(first) {
            self.scale = scale;
        }
        let follows = first == 1 && self.as_sheet;
        if !follows && self.scale >= SCALES.len() {
            ui_kit::text_row(ui, tr!("ui.drawing_panel.scale_typed"), &mut self.typed_scale, "1:50");
            if self.own_scale().is_none() && !self.typed_scale.trim().is_empty() {
                ui_kit::text(ui, tr!("ui.drawing_panel.scale_unread"), ui_kit::Text::Error("ui.drawing_panel.scale_unread"));
            }
        }
    }

    /// The Saved view choice: none, or one of the design's named views. With none saved there is
    /// nothing to choose. Until the view is placed, one deleted or renamed since it was chosen is no
    /// longer chosen.
    fn saved_field(&mut self, ui: &mut egui::Ui, doc: &Document) {
        let names = doc.named_views.iter().map(|view| view.name.as_str());
        let labels: Vec<&str> = std::iter::once(tr!("ui.drawing_panel.none")).chain(names).collect();
        let mut chosen = self.saved.as_ref().and_then(|name| doc.named_views.iter().position(|view| view.name == *name)).map_or(0, |at| at + 1);
        let row = ui
            .add_enabled_ui(labels.len() > 1, |ui| {
                ui_kit::choice_row(ui, tr!("ui.drawing_panel.saved_view"), "base_view_saved", &mut chosen, &labels)
            })
            .inner;
        crate::scenario::publish_handle("drawing:placement:saved_view", row.rect.right_center() - vec2(12.0, 0.0));
        // A placed view keeps the direction it copied, whatever becomes of the named view.
        if self.parent.is_none() {
            self.saved = chosen.checked_sub(1).and_then(|at| doc.named_views.get(at)).map(|view| view.name.clone());
        }
    }

    fn style(&self) -> VisualStyle {
        STYLES.get(self.style).copied().unwrap_or_default()
    }

    fn target(&self, drawing: &Drawing, cursor: Vec2) -> Option<(Vec2, Option<Beside>, Value)> {
        let Some(parent) = self.parent else {
            let direction = self.direction()?;
            let mut request = json!({"view":direction,"scale":self.scale(drawing)?,"visual_style":self.style()});
            if let Some(path) = &self.source {
                request["source"] = json!({"occurrences":[path]});
            }
            return Some((cursor, None, request));
        };
        let centre = drawing.view_centre(parent).ok()?;
        let beside = Beside::of_offset(cursor - centre)?;
        drawing.can_project_from(parent).ok()?;
        let resolved = drawing.resolve_view(parent).ok()?;
        // The tool places a diagonal's pictorial view isometric, as drawing.view.projected does by default.
        let basis = beside.basis(&resolved.basis, drawing.projection, Axonometry::Isometric).ok()?;
        let at = match beside {
            Beside::Side(ProjectedSide::Left | ProjectedSide::Right) => Vec2::new(cursor.x, centre.y),
            Beside::Side(ProjectedSide::Above | ProjectedSide::Below) => Vec2::new(centre.x, cursor.y),
            Beside::Diagonal(_) => cursor,
        };
        let direction = basis.y.cross(basis.x);
        let request = json!({
            "view":{"direction":[direction.x,direction.y,direction.z],"up":[basis.y.x,basis.y.y,basis.y.z]},
            "scale":resolved.scale.value.to_string(),
            "visual_style":resolved.visual_style.value
        });
        Some((at, Some(beside), request))
    }

    /// Draws the Base View fields. When a chip, quarter-turn or committed angle should take effect
    /// now, returns the placed base view (if any) with that named view and in-plane turn.
    pub(super) fn fields(&mut self, ui: &mut egui::Ui, doc: &Document, sheet_scale: Option<Scale>) -> Option<(Option<u64>, NamedView, f64)> {
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.orientation"));
        ui_kit::text(
            ui,
            tr_by_id(if self.parent.is_some() { "ui.drawing_placement.projected" } else { "ui.drawing_placement.base" }),
            ui_kit::Text::Note("drawing_placement"),
        );
        if self.parent.is_none() {
            ui_kit::text(ui, tr!("ui.drawing_panel.face_pick"), ui_kit::Text::Note("base_view_face_pick"));
        }
        // A named view looks its own way: no button shows as chosen, and there is no angle to give.
        let mut selected = self.saved.is_none().then_some(self.orientation);
        let pick = ui.add_enabled_ui(self.orientable, |ui| orientation_picker(ui, "drawing:placement", &mut selected, &mut self.angle)).inner;
        if let Some(chosen) = selected {
            self.orientation = chosen;
            self.saved = None;
        }
        ui.add_enabled_ui(self.parent.is_none(), |ui| {
            self.saved_field(ui, doc);
            ui_kit::section_heading(ui, tr!("ui.drawing_panel.view"));
            let choices = sources(doc);
            let mut chosen = choices.iter().position(|(_, path)| *path == self.source).unwrap_or(0);
            let labels: Vec<String> = choices
                .iter()
                .enumerate()
                .map(|(index, (name, path))| {
                    let depth = path.as_ref().map_or(0, Vec::len);
                    let name = if index == 0 { doc.name.as_str() } else { name.as_str() };
                    format!("{}{name}", "    ".repeat(depth))
                })
                .collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            ui_kit::choice_row(ui, tr!("ui.drawing_panel.model"), "base_view_model", &mut chosen, &labels);
            self.source = choices.get(chosen).and_then(|(_, path)| path.clone());
            self.scale_field(ui, sheet_scale);
            let styles = ["ui.drawing_panel.visible", "ui.drawing_panel.hidden"].map(tr_by_id);
            ui_kit::choice_row(ui, tr!("ui.drawing_panel.visual_style"), "base_view_style", &mut self.style, &styles);
        });
        if self.parent.is_none() {
            super::panels::pending(ui, tr!("ui.drawing_panel.standard_views"));
        }
        if pick.apply { parse_angle_deg(&self.angle).map(|degrees| (self.parent, self.orientation, degrees)) } else { None }
    }

    fn update_preview(&mut self, app: &SolveApp, ctx: &egui::Context, mut params: Value) {
        params["position_mm"] = json!([0.0, 0.0]);
        params["scene"] = json!(true);
        params["chord_mm"] = json!(0.1);
        let key = (app.session.revision, params);
        let changed = self.key.as_ref() != Some(&key);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(receiver) = &self.worker {
                match receiver.try_recv() {
                    Ok(preview) if !changed => self.preview = preview,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(std::time::Duration::from_millis(16));
                        if changed {
                            self.preview = None;
                        }
                        return;
                    }
                    _ => {}
                }
                self.worker = None;
            }
            if changed {
                self.preview = None;
                let (tx, rx) = std::sync::mpsc::channel();
                if self.starter.wait().is_none() {
                    let job = (app.session.scratch(), key.1.clone(), ctx.clone());
                    let started = self.starter.start("drawing placement preview", job, move |(session, request, repaint)| {
                        let preview = snapshot_marks(session, &request);
                        let _ = tx.send(preview);
                        repaint.request_repaint();
                    });
                    if started.is_ok() {
                        self.worker = Some(rx);
                    }
                }
                if let Some(wait) = self.starter.wait() {
                    // Not started: nothing is shown for any key, so the next try is for what is asked then.
                    self.key = None;
                    ctx.request_repaint_after(wait);
                    return;
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (ctx, changed);
        self.key = Some(key);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn snapshot_marks(mut session: solidcraft_engine::Session, request: &Value) -> Option<Marks> {
    // The transient snapshot reads the model. Only the scratch session leaves the drawing.
    session.open_drawing = None;
    let mut reply = session.execute("drawing.view.snapshot", request).ok()?;
    let scene = serde_json::from_value::<Scene>(reply["scene"].take()).ok()?;
    Some(Marks::of(&scene, 0, 0.1))
}

pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    screen: crate::drawing_sheet_page::OnScreen,
    drawing: &Drawing,
    sheet: u64,
    cursor: Option<Vec2>,
    clicked: bool,
) -> bool {
    let Some(mut placement) = app.drawing_workspace.placement.take() else { return false };
    if placement.owner != (app.session.uid, drawing.id, sheet) || placement.parent.is_some_and(|id| drawing.view(id).is_none()) {
        super::close_panel(app);
        return false;
    }
    if let Some((at, beside, request)) = cursor.and_then(|cursor| placement.target(drawing, cursor)) {
        placement.update_preview(app, painter.ctx(), request.clone());
        let t = Tokens::get();
        let point = screen.screen(at);
        if let Some(parent) = placement.parent.and_then(|id| drawing.view_centre(id).ok()) {
            painter.line_segment([screen.screen(parent), point], Stroke::new(1.0, t.accent.gamma_multiply(0.45)));
        }
        if let Some(preview) = &placement.preview {
            screen.paint_preview(painter, preview, at, t.accent);
        }
        let radius = t.space_6;
        for axis in [vec2(radius, 0.0), vec2(0.0, radius)] {
            painter.line_segment([point - axis, point + axis], Stroke::new(1.0, t.accent));
        }
        if clicked {
            let (command, params) = if let (Some(parent), Some(beside)) = (placement.parent, beside) {
                let place = match beside {
                    Beside::Side(side) => json!({"aligned":side.along(at)}),
                    Beside::Diagonal(_) => json!({"at":[at.x,at.y]}),
                };
                ("drawing.view.projected", json!({"parent":encode(parent),"side":beside,"place":place}))
            } else {
                let mut request = request;
                // Given no scale, the view follows its sheet's.
                if placement.followed(drawing).is_some()
                    && let Some(request) = request.as_object_mut()
                {
                    request.remove("scale");
                }
                request["sheet"] = json!(encode(sheet));
                request["position_mm"] = json!([at.x, at.y]);
                ("drawing.view.base", request)
            };
            match app.run(command, params) {
                Ok(reply) if placement.parent.is_none() => {
                    placement.parent = reply["view"].as_str().and_then(solidcraft_engine::doc::ids::decode);
                    if placement.parent.is_none() {
                        super::close_panel(app);
                        return true;
                    }
                }
                Ok(_) => {}
                Err(error) => super::say_refused(app, command, &error),
            }
            painter.ctx().request_repaint();
        }
    }
    app.drawing_workspace.placement = Some(placement);
    true
}

/// What each number field here reads `typed` as, for `typed_number_tests`.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    vec![("angle", parse_angle_deg(typed))]
}

#[cfg(test)]
mod scale_tests {
    use super::*;

    /// A preview whose thread did not start is asked for again, also for what was shown before (#44490).
    #[test]
    fn a_preview_whose_thread_did_not_start_is_tried_again() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        h.frames(4);
        let ctx = h.ctx.clone();
        let mut tool = Placement::new(&h.app).unwrap();
        let request = |tool: &mut Placement, orientation: NamedView| {
            tool.orientation = orientation;
            tool.request(h.app.session.drawing("drawing.inspect").unwrap()).unwrap()
        };
        let (front, top) = (request(&mut tool, NamedView::Front), request(&mut tool, NamedView::Top));
        assert_ne!(front, top);
        let shown = |tool: &mut Placement| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while tool.preview.is_none() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
                tool.update_preview(&h.app, &ctx, front.clone());
            }
            tool.preview.is_some()
        };
        assert!(shown(&mut tool), "the front view");
        crate::worker::refused(|| tool.update_preview(&h.app, &ctx, top.clone()));
        assert!(tool.preview.is_none() && tool.worker.is_none(), "no thread for the top view");
        // At once it is too soon, whether or not there is room by now.
        tool.update_preview(&h.app, &ctx, front.clone());
        assert!(tool.worker.is_none(), "it waits");
        tool.starter.waited();
        assert!(shown(&mut tool), "the front view again");
    }

    #[test]
    fn the_scale_list_starts_at_full_size_and_the_command_takes_every_entry() {
        assert_eq!(SCALES.get(FULL_SIZE), Some(&"1:1"));
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        for scale in SCALES {
            h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": scale, "position_mm": [200, 150]})).unwrap();
        }
    }
}
