use egui::{Stroke, vec2};
use serde_json::{Value, json};
use solidcore_record::Vec2;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::drawing::{Drawing, fold::Axonometry, view::Beside};
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::geom::Vec3Geom;
use solidcraft_engine::geom::drawing_view::ProjectedSide;
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_engine::geom::paper::Scene;
use solidcraft_engine::render::VisualStyle;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id;

use crate::{SolveApp, drawing_sheet_page::Marks, ui_kit};

const ORIENTATIONS: [(&str, &str); 7] = [
    ("front", "ui.front"),
    ("top", "ui.top"),
    ("right", "ui.right"),
    ("left", "ui.drawing_panel.left"),
    ("bottom", "ui.bottom"),
    ("back", "ui.back"),
    ("iso", "ui.drawing_panel.iso"),
];
const SCALES: [&str; 5] = ["1:4", "1:2", "1:1", "2:1", "4:1"];
const STYLES: [VisualStyle; 2] = [VisualStyle::Visible, VisualStyle::VisibleHidden];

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
    orientation: usize,
    scale: usize,
    style: usize,
    parent: Option<u64>,
    /// The occurrence path a base view draws (`None`: the whole design).
    source: Option<Vec<u64>>,
    key: Option<(u64, Value)>,
    preview: Option<Marks>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<std::sync::mpsc::Receiver<Option<Marks>>>,
}

impl Placement {
    pub(super) fn new(app: &SolveApp) -> Option<Self> {
        Some(Self {
            owner: (app.session.uid, app.session.drawing("drawing.view.base").ok()?.id, super::active_sheet(app)?),
            orientation: 0,
            scale: 2,
            style: 0,
            parent: None,
            source: None,
            key: None,
            preview: None,
            #[cfg(not(target_arch = "wasm32"))]
            worker: None,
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
        Some(placement)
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

    /// Base View's placement with the Iso chip chosen: the ribbon's Pictorial View (#18995).
    pub(super) fn pictorial(app: &SolveApp) -> Option<Self> {
        let mut placement = Self::new(app)?;
        placement.orientation = ORIENTATIONS.iter().position(|(orientation, _)| *orientation == "iso")?;
        Some(placement)
    }

    fn orientation(&self) -> &str {
        ORIENTATIONS.get(self.orientation).unwrap_or(&ORIENTATIONS[0]).0
    }

    fn scale(&self) -> &str {
        SCALES.get(self.scale).copied().unwrap_or("1:1")
    }

    fn style(&self) -> VisualStyle {
        STYLES.get(self.style).copied().unwrap_or_default()
    }

    fn target(&self, drawing: &Drawing, cursor: Vec2) -> Option<(Vec2, Option<Beside>, Value)> {
        let Some(parent) = self.parent else {
            let mut request = json!({"view":self.orientation(),"scale":self.scale(),"visual_style":self.style()});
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

    pub(super) fn fields(&mut self, ui: &mut egui::Ui, doc: &Document) {
        ui_kit::section_heading(ui, tr!("ui.drawing_panel.orientation"));
        ui_kit::text(
            ui,
            tr_by_id(if self.parent.is_some() { "ui.drawing_placement.projected" } else { "ui.drawing_placement.base" }),
            ui_kit::Text::Note("drawing_placement"),
        );
        if self.parent.is_none() {
            ui_kit::text(ui, tr!("ui.drawing_panel.face_pick"), ui_kit::Text::Note("base_view_face_pick"));
        }
        ui.add_enabled_ui(self.parent.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (index, (orientation, label)) in ORIENTATIONS.iter().enumerate() {
                    let style = if index == self.orientation { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small };
                    let response = ui_kit::button(ui, tr_by_id(label), style);
                    crate::scenario::publish_target(&format!("drawing:placement:orientation:{orientation}"), response.rect);
                    if response.clicked() {
                        self.orientation = index;
                    }
                }
            });
            ui.add_enabled_ui(false, |ui| {
                ui_kit::choice_row(ui, tr!("ui.drawing_panel.saved_view"), "base_view_saved", &mut 0, &[tr!("ui.drawing_panel.none")]);
            });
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
            ui_kit::choice_row(ui, tr!("ui.scale"), "base_view_scale", &mut self.scale, &SCALES);
            let styles = ["ui.drawing_panel.visible", "ui.drawing_panel.hidden"].map(tr_by_id);
            ui_kit::choice_row(ui, tr!("ui.drawing_panel.visual_style"), "base_view_style", &mut self.style, &styles);
        });
        if self.parent.is_none() {
            super::panels::pending(ui, tr!("ui.drawing_panel.standard_views"));
        }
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
                let session = app.session.scratch();
                let request = key.1.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let repaint = ctx.clone();
                if std::thread::Builder::new()
                    .name("drawing placement preview".into())
                    .spawn(move || {
                        let preview = snapshot_marks(session, &request);
                        let _ = tx.send(preview);
                        repaint.request_repaint();
                    })
                    .is_ok()
                {
                    self.worker = Some(rx);
                }
                self.preview = None;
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
                Err(error) => app.set_status(error, true),
            }
            painter.ctx().request_repaint();
        }
    }
    app.drawing_workspace.placement = Some(placement);
    true
}
