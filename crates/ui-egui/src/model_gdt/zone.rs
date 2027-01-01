//! A placed frame's tolerance zone, only while its editor is open. The planes come from
//! annotation.zone. The display mesh only trims the two pictures to the face, including holes.

use std::sync::Arc;

use cad_values::Vec3;
use solidcraft_engine::Session;
use solidcraft_engine::doc::{apply_point, drawing::dimension::faces_named};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::schema::annotation_zone::{ZoneDescription, ZoneFreedom, ZoneParams, ZoneShapeWord};
use solidcraft_theme::Tokens;

use super::{Field, Proj, SolveApp, ToolBody};
use crate::gpu::GpuScene;

/// The most triangles of a face the zone is filled with. The highlight scene is built again when the
/// pointer lights something else and when the view zooms, so a larger face shows its outline only.
pub(super) const MAX_FILL: usize = 100_000;

/// The most points of a face's rims a suggested frame's zone is outlined with, each frame anew.
const MAX_OUTLINE: usize = 20_000;

/// How much larger a suggested frame's zone is drawn: a zone is hundredths of a millimetre wide.
const SUGGESTED: u32 = 50;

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
pub(crate) struct Picture {
    pub(super) zone: ZoneDescription,
    datums: Vec<String>,
    fill: Vec<[Vec3; 3]>,
    pub(super) rims: Vec<Vec<Vec3>>,
    /// The corners of the box round `rims`: where the zone is on the screen, without going through them.
    corners: [Vec3; 8],
}

impl Picture {
    pub(super) fn read(app: &SolveApp, frame: u64) -> Result<Self, String> {
        Self::read_in(app, &app.session, frame)
    }

    /// The zone of a frame of `session`, which can be a copy with suggested frames on it.
    pub(crate) fn read_in(app: &SolveApp, session: &Session, frame: u64) -> Result<Self, String> {
        let reply = session.annotation_zone(ZoneParams { frame, occurrence: None }).map_err(|e| e.to_string())?;
        let missing = || tr!(app, "ui.model_zone.missing").to_owned();
        let Some(zone) = reply.zone else { return Err(reply.why.unwrap_or_else(missing)) };
        let ZoneShapeWord::BetweenTwoPlanes = zone.shape;
        let doc = session.design_document();
        let state = session.model.state();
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
        let mut rims: Vec<Vec<Vec3>> = Vec::new();
        for i in mesh.face_edges(face_id) {
            let edge = mesh.edges.get(i).ok_or_else(missing)?;
            if edge.len() >= 2 {
                rims.push(edge.iter().copied().map(world).collect());
            }
        }
        if fill.is_empty() || rims.is_empty() {
            return Err(missing());
        }
        let mut bounds = Aabb3::EMPTY;
        rims.iter().flatten().for_each(|p| bounds.add(*p));
        let Aabb3 { min, max } = bounds;
        let corners = std::array::from_fn(|i| {
            Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z })
        });
        Ok(Self { zone, datums: reply.datums, fill: kept_fill(fill), rims, corners })
    }

    /// The outline of both boundaries and the label, without the highlight scene: what a suggested
    /// frame would allow.
    pub(crate) fn outline(&self, app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
        let points: usize = self.rims.iter().map(Vec::len).sum();
        if points > MAX_OUTLINE || self.displaced(app) {
            return;
        }
        let t = Tokens::get();
        for (offset, ink) in self.offsets(f64::from(SUGGESTED)).into_iter().zip([t.preview_cut, t.accent]) {
            for rim in &self.rims {
                let seen = rim.iter().map(|p| proj.to_screen(*p + offset)).collect::<Option<Vec<_>>>();
                painter.extend(seen.map(|seen| egui::Shape::line(seen, egui::Stroke::new(1.6, ink))));
            }
        }
        self.paint(app, painter, proj, SUGGESTED);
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

    /// Both boundaries, drawn over the model.
    fn light(&self, scene: &mut GpuScene, factor: u32) {
        let t = Tokens::get();
        for (offset, ink) in self.offsets(f64::from(factor)).into_iter().zip([t.preview_cut, t.accent]) {
            let fill = scene.color(crate::viewport::c4(ink.gamma_multiply(0.13)));
            for corner in self.fill.iter().flatten() {
                scene.xray_tri((*corner + offset).to_f32(), [0.0; 3], fill);
            }
            let line = scene.color(crate::viewport::c4(ink));
            for pair in self.rims.iter().flat_map(|rim| rim.windows(2)) {
                if let &[a, b] = pair {
                    scene.line((a + offset).to_f32(), (b + offset).to_f32(), line, 1.6, true);
                }
            }
        }
    }

    /// The label. The boundaries are in the highlight scene ([`Preview::light`]).
    fn paint(&self, app: &SolveApp, painter: &egui::Painter, proj: &Proj, factor: u32) {
        let t = Tokens::get();
        let mut bounds = egui::Rect::NOTHING;
        for offset in self.offsets(f64::from(factor)) {
            for corner in self.corners {
                if let Some(at) = proj.to_screen(corner + offset) {
                    bounds.extend_with(at);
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

pub(super) fn kept_fill(fill: Vec<[Vec3; 3]>) -> Vec<[Vec3; 3]> {
    if fill.len() > MAX_FILL { Vec::new() } else { fill }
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

    /// The picture to draw for the frame being edited, when it is that frame's and up to date.
    fn picture(&self, app: &SolveApp, frame: Option<u64>) -> Option<(&Cached, &Picture)> {
        let cache = self.cache.as_ref().filter(|c| self.shown && frame == Some(c.frame) && c.revision == app.session.revision)?;
        let picture = cache.picture.as_ref().ok()?;
        (!app.session.model.is_stale() && !picture.displaced(app)).then_some((cache, picture))
    }

    /// What [`Preview::light`] draws, for the highlight scene's key: the scene is built again when
    /// this changes, not when the view turns.
    pub(super) fn key(&self, app: &SolveApp, frame: Option<u64>) -> Option<(u64, u64, u32)> {
        self.picture(app, frame).map(|(c, _)| (c.frame, c.revision, self.factor()))
    }

    pub(super) fn light(&self, app: &SolveApp, scene: &mut GpuScene, frame: Option<u64>) {
        if let Some((_, picture)) = self.picture(app, frame) {
            picture.light(scene, self.factor());
        }
    }

    pub(super) fn paint(&self, app: &SolveApp, painter: &egui::Painter, proj: &Proj, frame: Option<u64>) {
        if let Some((_, picture)) = self.picture(app, frame) {
            picture.paint(app, painter, proj, self.factor());
        }
    }
}
