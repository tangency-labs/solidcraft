//! A temporary picture of a comparison. Both panes use the same camera and the same
//! scale. The table owns the selection, and the renderer gets only display meshes.
use std::sync::{Arc, Weak};

use egui::{Color32, ColorImage, Sense, TextureHandle};
use solidcraft_engine::{CompareReview, params, schema::compare::CompareSide};
use solidcraft_theme::Tokens;
use solidcraft_viewport::{Camera, Rgb, Scene, SceneMesh, render, vec::Bounds};

use crate::{SolveApp, navigation, ui_kit};

pub(super) struct Preview {
    pub split: bool,
    pub opacity: f32,
    pub added: bool,
    pub removed: bool,
    /// The report's one-based region number.
    pub selected: Option<usize>,
    camera: Camera,
    drag: navigation::ViewDrag,
    source: Weak<CompareReview>,
    request: Option<View>,
    frame: Option<Frame>,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<(View, crate::starting::Worker<ColorImage>)>,
    failed: Option<View>,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            split: false,
            opacity: 0.3,
            added: true,
            removed: true,
            selected: None,
            camera: Camera::default(),
            drag: Default::default(),
            source: Weak::new(),
            request: None,
            frame: None,
            #[cfg(not(target_arch = "wasm32"))]
            pending: None,
            failed: None,
        }
    }
}

struct Frame {
    view: View,
    image: Arc<ColorImage>,
    texture: TextureHandle,
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    camera: Camera,
    size: [usize; 2],
    split: bool,
    opacity: f32,
    added: bool,
    removed: bool,
    selected: Option<usize>,
    background: (Rgb, Rgb),
    middle: Option<Rgb>,
    divider: Color32,
    body: Rgb,
    plus: Rgb,
    minus: Rgb,
}

impl Preview {
    /// The report can change after the canvas has drawn in this frame. Only
    /// export an image whose camera and controls still match the request.
    pub fn image(&self) -> Option<&ColorImage> {
        let frame = self.frame.as_ref()?;
        (self.request == Some(frame.view) && self.same_layers(&frame.view) && self.opacity == frame.view.opacity).then_some(&frame.image)
    }

    fn same_layers(&self, view: &View) -> bool {
        self.split == view.split && self.added == view.added && self.removed == view.removed && self.selected == view.selected
    }

    pub fn show(&mut self, app: &mut SolveApp, ui: &mut egui::Ui, review: &Arc<CompareReview>, height: f32) {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click_and_drag());
        if !rect.is_finite() || !rect.is_positive() {
            self.request = None;
            return;
        }
        crate::scenario::publish_rect("compare:canvas", rect);
        let fresh = !Weak::ptr_eq(&self.source, &Arc::downgrade(review));
        if fresh {
            self.source = Arc::downgrade(review);
            self.frame = None;
            self.drag = Default::default();
            self.camera = Camera { fov: 0.0, ..app.cam };
            self.failed = None;
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.pending = None;
            }
        }
        // Keep the pane where a drag started as the reference for the pointer.
        let (left, right) = rect.split_left_right_at_fraction(0.5);
        let pane = if self.split {
            let at = ui.input(|i| i.pointer.press_origin().or_else(|| i.pointer.hover_pos()));
            if at.is_some_and(|p| p.x >= rect.center().x) { right } else { left }
        } else {
            rect
        };
        if fresh || response.double_clicked() || self.request.is_none_or(|v| v.selected != self.selected || v.split != self.split) {
            self.camera.fit_aspect(&bounds(review, self.selected), f64::from(pane.aspect_ratio()));
        }
        let owns_pointer = response.contains_pointer() && ui.input(|i| i.pointer.press_origin().is_none_or(|p| response.interact_rect.contains(p)));
        if self.drag.active() || owns_pointer || response.is_pointer_button_down_on() {
            let mouse = app.viewport.mouse;
            self.drag.swap(app);
            navigation::with_camera(app, &mut self.camera, |app| {
                navigation::handle(app, ui, pane, &response, navigation::NavCaps { orbit: true, pick: false });
            });
            self.drag.swap(app);
            app.viewport.mouse = mouse;
        }

        // Keep drag frames small. When the gesture ends the next frame refines the image.
        let limit = if cfg!(target_arch = "wasm32") || self.drag.active() { 448 } else { 1024 };
        let limit = ui.input(|i| i.max_texture_side.min(limit));
        if limit < 3 {
            self.request = None;
            return;
        }
        let scale = ui.pixels_per_point().min(limit as f32 / rect.width().max(rect.height()));
        let size = [rect.width(), rect.height()].map(|n| ((n * scale).round() as usize).clamp(3, limit));
        let view = self.view(size);
        self.request = Some(view);
        self.update(ui.ctx(), review, view);
        let failed = self.failed == Some(view);
        if !failed && let Some(frame) = self.frame.as_ref().filter(|f| self.same_layers(&f.view)) {
            egui::Image::new(&frame.texture).paint_at(ui, rect);
            if self.split {
                ui_kit::comparison_badge(ui, left, tr!("compare.original"), false);
                ui_kit::comparison_badge(ui, right, tr!("compare.revised"), true);
            }
        } else {
            let t = Tokens::get();
            let status = if failed { tr!("render.image_failed") } else { tr!("render.image_running") };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, status, egui::FontId::proportional(t.font_label), t.text_dim);
        }
    }

    fn view(&self, size: [usize; 2]) -> View {
        let t = Tokens::get();
        let viewport = Tokens::view();
        let rgb = |c: Color32| Rgb(c.r(), c.g(), c.b());
        View {
            camera: self.camera,
            size,
            split: self.split,
            opacity: self.opacity,
            added: self.added,
            removed: self.removed,
            selected: self.selected,
            background: (rgb(viewport.viewport_top), rgb(viewport.viewport_bottom)),
            middle: viewport.viewport_middle.map(rgb),
            divider: t.border,
            body: rgb(viewport.text_dim),
            plus: rgb(t.sel_face_kept),
            minus: rgb(t.error),
        }
    }

    fn store(&mut self, ctx: &egui::Context, view: View, image: ColorImage) {
        let image = Arc::new(image);
        let texture = ctx.load_texture("compare-bodies", image.clone(), egui::TextureOptions::LINEAR);
        self.frame = Some(Frame { view, texture, image });
    }

    /// Keep a single render in flight and coalesce navigation while it runs.
    #[cfg(not(target_arch = "wasm32"))]
    fn update(&mut self, ctx: &egui::Context, review: &Arc<CompareReview>, view: View) {
        use crate::starting::{Poll, Worker};
        if let Some((old, worker)) = &self.pending {
            match worker.poll() {
                Poll::Running => return,
                Poll::Done(image) => {
                    if self.same_layers(old) && old.size.into_iter().all(|n| n <= ctx.input(|i| i.max_texture_side)) {
                        self.store(ctx, *old, image);
                    }
                }
                Poll::Failed => self.failed = Some(*old),
            }
            self.pending = None;
        }
        if self.failed == Some(view) || self.frame.as_ref().is_some_and(|f| f.view == view) {
            return;
        }
        self.failed = None;
        let review = review.clone();
        match Worker::spawn("compare-preview", ctx.clone(), move || view.draw(&review)) {
            Ok(worker) => self.pending = Some((view, worker)),
            Err(_) => self.failed = Some(view),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn update(&mut self, ctx: &egui::Context, review: &Arc<CompareReview>, view: View) {
        if self.frame.as_ref().is_none_or(|f| f.view != view) {
            self.store(ctx, view, view.draw(review));
        }
    }
}

fn bounds(review: &CompareReview, selected: Option<usize>) -> Bounds {
    if let Some(region) = review.report.regions.iter().find(|r| Some(r.index) == selected) {
        return Bounds { min: region.bbox.min.into(), max: region.bbox.max.into() };
    }
    let mut bounds = Bounds::EMPTY;
    for body in [&review.report.a, &review.report.b] {
        if let Some(bbox) = body.get("bbox") {
            for p in ["min", "max"].into_iter().filter_map(|k| bbox.get(k).and_then(params::vec3)) {
                bounds.add(p);
            }
        }
    }
    bounds
}

impl View {
    /// In the overlay the original supplies context. In the split picture each side
    /// shows its own body and only the material exclusive to that revision.
    fn scene(&self, review: &CompareReview, revised: bool) -> Scene {
        let mut scene = Scene {
            radius: bounds(review, None).diagonal(),
            background: Some(self.background),
            background_middle: self.middle,
            ..Default::default()
        };
        for (region, display) in review.report.regions.iter().zip(&review.regions) {
            let added = matches!(region.side, CompareSide::OnlyInB);
            if self.selected.is_some_and(|index| region.index != index) || (self.split && added != revised) {
                continue;
            }
            let color = match region.side {
                CompareSide::OnlyInA if self.removed => self.minus,
                CompareSide::OnlyInB if self.added => self.plus,
                _ => continue,
            };
            for mesh in &display.meshes {
                scene.meshes.push(if display.exact { SceneMesh::solid(mesh.clone(), color) } else { SceneMesh::sheet(mesh.clone(), color) });
            }
        }
        // On coincident faces the CPU depth test keeps the first mesh. Add the
        // neutral context last so the coloured change remains visible at full opacity.
        if self.opacity > 0.0 {
            let mesh = if revised { &review.b } else { &review.a };
            scene.meshes.push(SceneMesh { shown: self.opacity, ..SceneMesh::solid(mesh.clone(), self.body) });
        }
        scene
    }

    fn draw(&self, review: &CompareReview) -> ColorImage {
        let [width, height] = self.size;
        let pane = if self.split { (width - 1) / 2 } else { width };
        let original = render(&self.scene(review, false), &self.camera, pane, height);
        if !self.split {
            return ColorImage::from_rgba_unmultiplied(self.size, &original.rgba);
        }
        let revised = render(&self.scene(review, true), &self.camera, pane, height);
        let mut pixels = Vec::with_capacity(width * height * 4);
        for (left, right) in original.rgba.chunks_exact(4 * pane).zip(revised.rgba.chunks_exact(4 * pane)) {
            pixels.extend_from_slice(left);
            for _ in 2 * pane..width {
                pixels.extend_from_slice(&self.divider.to_srgba_unmultiplied());
            }
            pixels.extend_from_slice(right);
        }
        ColorImage::from_rgba_unmultiplied(self.size, &pixels)
    }
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_shows_changes_on_their_own_side_and_only_exports_the_current_view() {
        let mut h = crate::scenario::Harness::new();
        let session = &mut h.app.session;
        for (name, x) in [("A", 0), ("B", 3)] {
            session.execute("solid.box", &json!({"length":10,"width":8,"height":3,"corner":[x,0,0],"operation":"new","body_name":name})).unwrap();
        }
        let review = session.compare_review("A", "B", 0.01).unwrap();
        let mut preview = Preview { opacity: 0.0, ..Default::default() };
        let all = bounds(&review, None);
        assert!(preview.camera.fit_aspect(&all, 1.0));
        let overlay = preview.view([128, 64]);
        let both = overlay.scene(&review, false);
        assert!(both.meshes.iter().any(|m| m.color == overlay.minus));
        assert!(both.meshes.iter().any(|m| m.color == overlay.plus));

        preview.split = true;
        let split = preview.view(overlay.size);
        let left = split.scene(&review, false);
        let right = split.scene(&review, true);
        assert!(!left.meshes.is_empty() && left.meshes.iter().all(|m| m.color == split.minus));
        assert!(!right.meshes.is_empty() && right.meshes.iter().all(|m| m.color == split.plus));
        preview.request = Some(split);
        preview.store(&h.ctx, split, split.draw(&review));
        let image = preview.image().unwrap();
        assert_eq!(image.resolution(), split.size);
        assert!(image.pixels().as_chunks::<128>().0.iter().all(|row| row[63] == split.divider && row[64] == split.divider));

        preview.opacity = 0.5;
        assert!(preview.image().is_none());
        assert_eq!(preview.view(overlay.size).scene(&review, true).meshes.last().unwrap().shown, 0.5);
        preview.opacity = 0.0;
        preview.removed = false;
        assert!(preview.image().is_none());
        assert!(preview.view(overlay.size).scene(&review, false).meshes.is_empty());
        preview.removed = true;
        preview.selected = review.report.regions.iter().find(|r| matches!(r.side, CompareSide::OnlyInA)).map(|r| r.index);
        assert!(preview.image().is_none());
        assert!(preview.view(overlay.size).scene(&review, true).meshes.is_empty());
        let focus = bounds(&review, preview.selected);
        assert!(focus.diagonal() < all.diagonal());
        assert_ne!(focus.center(), all.center());
    }
}
