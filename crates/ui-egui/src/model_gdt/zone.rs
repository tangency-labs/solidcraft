//! A placed frame's tolerance zone, only while its editor is open. The planes come from
//! annotation.zone. The display mesh only trims the two pictures to the face, including holes.

use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_engine::doc::{apply_point, drawing::dimension::faces_named};
use solidcraft_engine::schema::annotation_zone::{ZoneDescription, ZoneFreedom, ZoneParams, ZoneShapeWord};
use solidcraft_theme::Tokens;

use super::{Field, Proj, SolveApp, ToolBody};

#[derive(Clone, Debug)]
pub(super) struct Preview {
    shown: bool,
    pub(super) scale: usize,
    cache: Option<Arc<Cached>>,
}

impl Default for Preview {
    fn default() -> Self {
        Self { shown: false, scale: 2, cache: None }
    }
}

#[derive(Debug)]
struct Cached {
    frame: u64,
    revision: u64,
    picture: Result<Picture, String>,
}

#[derive(Debug)]
pub(super) struct Picture {
    pub(super) zone: ZoneDescription,
    datums: Vec<String>,
    fill: Vec<[Vec3; 3]>,
    pub(super) rims: Vec<Vec<Vec3>>,
}

impl Picture {
    pub(super) fn read(app: &SolveApp, frame: u64) -> Result<Self, String> {
        let reply = app.session.annotation_zone(ZoneParams { frame, occurrence: None }).map_err(|e| e.to_string())?;
        let missing = || tr!(app, "ui.model_zone.missing").to_owned();
        let Some(zone) = reply.zone else { return Err(reply.why.unwrap_or_else(missing)) };
        let ZoneShapeWord::BetweenTwoPlanes = zone.shape;
        let doc = app.session.design_document();
        let state = app.session.model.state();
        let face = &zone.covers;
        let body = state.body(&face.body).ok_or_else(missing)?;
        let (indices, _) = faces_named(body, &face.face);
        let &[index] = indices.as_slice() else { return Err(missing()) };
        let transform = if face.path.is_empty() {
            doc.body_frame_at(body, &[]).map_err(|_| missing())?
        } else {
            // A flexible assembly can give this copy its own pose.
            let placement = doc.path_transform(doc.model_body_component(body), &face.path).ok_or_else(missing)?;
            doc.placed_body_frame(body, &placement)
        };
        let world = |p| apply_point(&transform, p);
        let mesh = body.mesh();
        let face_id = u32::try_from(index).map_err(|_| missing())?;
        let fill = mesh.face_facets(face_id, world).ok_or_else(missing)?;
        let mut rims = Vec::new();
        for i in mesh.face_edges(face_id) {
            let edge = mesh.edges.get(i).ok_or_else(missing)?;
            if edge.len() >= 2 {
                rims.push(edge.iter().copied().map(world).collect());
            }
        }
        if fill.is_empty() || rims.is_empty() {
            return Err(missing());
        }
        Ok(Self { zone, datums: reply.datums, fill, rims })
    }

    // Display-only moves can change without invalidating the saved zone or its cache.
    pub(super) fn displaced(&self, app: &SolveApp) -> bool {
        self.zone
            .covers
            .path
            .iter()
            .any(|id| app.session.exploded.get(id).is_some_and(|placement| app.session.pending_moves.get(id) == Some(placement)))
    }

    pub(super) fn offsets(&self, factor: f64) -> [Vec3; 2] {
        let half = Vec3::from(self.zone.middle.normal) * (self.zone.width_mm * 0.5 * factor);
        [-half, half]
    }

    fn legend(&self, app: &SolveApp, host: &mut impl ToolBody, factor: u32) {
        let width = self.zone.width_mm;
        let total = tr!(app, "ui.model_zone.width", width = &width.to_string(), half = &(width * 0.5).to_string());
        host.show([Field::hint("model_zone_width", &total)]);
        if factor != 1 {
            host.show([Field::hint("model_zone_factor", &enlarged(app, factor))]);
        }
        let list = |items: &[ZoneFreedom]| {
            items
                .iter()
                .map(|item| match item {
                    ZoneFreedom::Angle => tr!(app, "ui.model_zone.angle"),
                    ZoneFreedom::Direction => tr!(app, "ui.model_zone.direction"),
                    ZoneFreedom::Turn => tr!(app, "ui.model_zone.turn"),
                    ZoneFreedom::Position => tr!(app, "ui.model_zone.position"),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !self.zone.held.is_empty() {
            let held = tr!(app, "ui.model_zone.held", datums = &self.datums.join(", "));
            host.show([Field::value("model_zone_held", &held, &list(&self.zone.held))]);
        }
        host.show([Field::value("model_zone_free", tr!(app, "ui.model_zone.free"), &list(&self.zone.free))]);
    }

    fn paint(&self, app: &SolveApp, painter: &egui::Painter, proj: &Proj, factor: u32) {
        let t = Tokens::get();
        let mut bounds = egui::Rect::NOTHING;
        for (offset, ink) in self.offsets(f64::from(factor)).into_iter().zip([t.preview_cut, t.accent]) {
            let screen = |p: Vec3| proj.to_screen(p + offset);
            let mut fill = egui::Mesh::default();
            for triangle in &self.fill {
                let [Some(a), Some(b), Some(c)] = triangle.map(screen) else { continue };
                let Ok(start) = u32::try_from(fill.vertices.len()) else { break };
                let Some(last) = start.checked_add(2) else { break };
                for point in [a, b, c] {
                    fill.colored_vertex(point, ink.gamma_multiply(0.13));
                }
                fill.add_triangle(start, start + 1, last);
            }
            painter.add(fill);
            for edge in &self.rims {
                for pair in edge.windows(2) {
                    if let &[a, b] = pair
                        && let (Some(a), Some(b)) = (screen(a), screen(b))
                    {
                        bounds.extend_with(a);
                        bounds.extend_with(b);
                        painter.line_segment([a, b], egui::Stroke::new(1.6, ink));
                    }
                }
            }
        }
        if !bounds.intersects(painter.clip_rect()) {
            return;
        }
        crate::scenario::publish_rect("viewport:model_zone", bounds);
        if factor != 1 {
            let text = painter.layout_no_wrap(enlarged(app, factor), egui::FontId::proportional(t.font_body), t.text);
            let clip = painter.clip_rect().shrink(6.0);
            let at = bounds.center_top() - egui::vec2(0.0, text.size().y * 0.5 + 9.0);
            let rect = egui::Rect::from_center_size(at, text.size());
            let pos = rect.min.min(clip.max - rect.size()).max(clip.min);
            painter.rect_filled(egui::Rect::from_min_size(pos, rect.size()).expand(4.0), 3.0, t.panel);
            painter.galley(pos, text, t.text);
        }
    }
}

fn enlarged(app: &SolveApp, factor: u32) -> String {
    tr!(app, "ui.model_zone.enlarged", factor = &factor.to_string())
}

impl Preview {
    fn factor(&self) -> u32 {
        [1, 10, 50, 100].get(self.scale).copied().unwrap_or(1)
    }

    pub(super) fn rows(&mut self, app: &SolveApp, host: &mut impl ToolBody, frame: u64) {
        host.show([Field::toggle("model_zone_show", tr!(app, "ui.model_zone.show"), &mut self.shown)]);
        if !self.shown {
            self.cache = None;
            return;
        }
        // Unlike a command, a repaint does not bring an unevaluated model up to date.
        if app.session.model.is_stale() {
            self.cache = None;
            host.show([Field::hint("model_zone_reason", tr!(app, "ui.model_zone.missing"))]);
            return;
        }
        let revision = app.session.revision;
        if self.cache.as_ref().is_none_or(|c| (c.frame, c.revision) != (frame, revision)) {
            self.cache = Some(Arc::new(Cached { frame, revision, picture: Picture::read(app, frame) }));
        }
        let Some(c) = &self.cache else { return };
        match &c.picture {
            Ok(picture) if picture.displaced(app) => {
                host.show([Field::hint("model_zone_reason", tr!(app, "ui.model_zone.exploded"))]);
            }
            Ok(picture) => {
                host.show([Field::choice("model_zone_scale", tr!(app, "ui.model_zone.scale"), &mut self.scale, &["1×", "10×", "50×", "100×"])]);
                picture.legend(app, host, self.factor());
            }
            Err(why) => {
                host.show([Field::hint("model_zone_reason", why)]);
            }
        }
    }

    pub(super) fn paint(&self, app: &SolveApp, painter: &egui::Painter, proj: &Proj, frame: Option<u64>) {
        if self.shown
            && !app.session.model.is_stale()
            && let Some(cache) = &self.cache
            && frame == Some(cache.frame)
            && cache.revision == app.session.revision
            && let Ok(picture) = &cache.picture
            && !picture.displaced(app)
        {
            picture.paint(app, painter, proj, self.factor());
        }
    }
}
