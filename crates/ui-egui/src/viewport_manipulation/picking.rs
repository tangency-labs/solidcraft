//! Selection arbitration and point input for the shared viewport controls.
//! The existing viewport owns preselection, area gestures and snap wake-up.
use super::{Candidate, Drag, Index, Key, Pos2, Press, Sample, Snap};
use crate::{SolveApp, select_other, snap_wake, viewport};

/// A fresh press cannot take a gesture already owned by model selection.
/// Once captured, subsequent motion stays with the original Drag.
pub fn available(app: &SolveApp) -> bool {
    app.viewport.boxsel.is_none()
        && app.viewport.context_menu.is_none()
        && !select_other::holding(app)
        && !select_other::is_open(app)
        && !viewport::sketch_dragging(app)
}

/// Keep model rows in Select Other order, including its through-selection
/// preference. An operation is never converted into a document selection.
#[derive(Clone, Debug)]
pub struct Choices {
    pub(crate) point: Pos2,
    pub(crate) precision: solidcraft_ui_intent::PointerPrecision,
    pub marks: Vec<Key>,
    pub model: Vec<select_other::Row>,
    pub total: usize,
}

impl Index {
    /// Preserve snap-wake distance order among points in this pane.
    pub(crate) fn first_in_view(&self, mut points: impl Iterator<Item = cad_values::Vec3>) -> Option<cad_values::Vec3> {
        points.find(|&at| self.proj.to_screen(at).is_some_and(|p| self.proj.rect.contains(p)))
    }

    /// Call on a primary press or an explicit disambiguation request, never
    /// on every hover. Recheck availability and visibility before Begin.
    pub fn choices(&self, app: &SolveApp, press: Press, visible: impl Fn(&Key) -> bool) -> Option<Choices> {
        if !available(app) {
            return None;
        }
        let marks = self.hits(press, visible);
        if marks.is_empty() || crate::canvas::owns_pointer(app, &self.proj, press.point) {
            return None;
        }
        let (model, total) = select_other::rows_capped(app, &self.proj, press.point, app.preferences.select_other_hidden);
        Some(Choices { point: press.point, precision: press.precision, marks: marks.into_iter().cloned().collect(), model, total })
    }
}

impl Drag {
    /// Use the common sketch-point picker, retaining the exact model reference.
    pub(super) fn surface_snap(
        &self,
        index: &Index,
        app: &SolveApp,
        point: Pos2,
    ) -> Result<Option<(solidcraft_ui_intent::NodeId, [f64; 3])>, String> {
        if !app.preferences.snap_points || !self.proj.rect.contains(point) {
            return Ok(None);
        }
        if index.proj.rect != self.proj.rect || index.proj.vp != self.proj.vp || index.proj.cam != self.proj.cam {
            return Err("surface snap view changed".into());
        }
        for hit in viewport::pick_3d(app, &self.proj, point) {
            let (sketch, id) = match hit {
                viewport::Hit::SketchPoint { sketch, id, .. } | viewport::Hit::SketchPoint3d { sketch, id, .. } => (sketch, id),
                _ => continue,
            };
            let attachment = solidcraft_ui_intent::manipulation::surface::sketch_point_attachment(sketch, &id).map_err(|e| e.to_string())?;
            let state = crate::open_meshing::session_world(&app.session);
            let at = solidcraft_engine::doc::construct::sketch_point_position(&state, sketch, &id).ok_or("surface snap point is stale")?;
            return Ok(Some((attachment, at.into())));
        }
        Ok(None)
    }

    /// Consume the current hover pass. Never keep a snap across samples.
    /// The resolver projects the actual 3D point in the captured operation's
    /// frame, preserving grab offset. A screen ray through it would lose depth.
    pub(super) fn woken(&mut self, index: &Index, app: &SolveApp, point: Pos2) -> Option<Candidate> {
        if !self.belongs_to(index)
            || index.proj.rect != self.proj.rect
            || index.proj.vp != self.proj.vp
            || index.proj.cam != self.proj.cam
            || !self.proj.rect.contains(point)
            || app.viewport.woken.revision != app.session.revision
            || !snap_wake::wanted(app)
        {
            return None;
        }
        let target = index.targets.iter().find(|t| t.key == self.key)?;
        let current = target.set.operations.iter().find(|op| op.id == self.key.operation)?;
        if current != &self.operation {
            return None;
        }
        // hits filters hidden sources, respects reach and orders by distance.
        // Fall back to the ordinary pointer if this point is inadmissible
        // (for example the centre of a turn). A failed solve cannot advance it.
        let hits = snap_wake::hits(app, &self.proj, point);
        let at = index.first_in_view(hits.into_iter().filter_map(|(_, hit, _)| match hit {
            viewport::Hit::Vertex { point, .. } => Some(point),
            _ => None,
        }))?;
        let input = Sample::Point([at.x, at.y, at.z]);
        self.resolve_sample(input, Snap::Free).ok()
    }

    /// After snap_wake::update, use the active input's point policy before the
    /// ordinary step policy. For free movement use update with Snap::Free.
    pub fn update_with_hover(&mut self, index: &Index, app: &SolveApp, point: Pos2, fallback: Snap<'_>) -> Result<Candidate, String> {
        self.send(index, point, fallback, false, Some(app))
    }

    /// Resolve again at release. A vanished point must not commit a stale snap.
    pub fn release_with_hover(mut self, index: &Index, app: &SolveApp, point: Pos2, fallback: Snap<'_>) -> Result<Candidate, String> {
        self.send(index, point, fallback, true, Some(app))
    }
}
