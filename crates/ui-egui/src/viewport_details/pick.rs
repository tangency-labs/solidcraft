//! A pending direction belongs to the open Inspect card. It never replaces the design selection.
use super::{DetailEvent, DetailValue, Details, Sel, SolveApp, StatusItem, StatusSetting, Vec3, direction_of, direction_params, field};
use crate::viewport::Hit;
use crate::viewport_status::identity;
use solidcraft_engine::geom::{PlaneGeom, Vec3Geom};

#[derive(Clone, Copy)]
enum Candidate {
    Waiting,
    Invalid,
    Single(Vec3, Vec3),
    Curved { point: Vec3, axis: Option<Vec3>, normal: Option<Vec3>, choice: usize },
}

pub(crate) struct Pick {
    owner: String,
    session: u64,
    revision: u64,
    analysis: solidcraft_engine::SurfaceAnalysis,
    candidate: Candidate,
    reverse: bool,
}

pub(crate) fn available(app: &SolveApp, effect: &StatusItem) -> bool {
    app.preferences.viewport_status_details && app.dialog.is_none() && app.tool.is_none() && direction_of(effect).is_some()
}

impl Pick {
    fn current(&self, app: &SolveApp) -> bool {
        app.preferences.viewport_status_details
            && app.dialog.is_none()
            && app.tool.is_none()
            && app.session.uid == self.session
            && app.session.model_revision() == self.revision
            && app.viewport_status.open_key.as_ref() == Some(&self.owner)
            && app.session.analysis == Some(self.analysis)
    }

    fn arrow(&self) -> Option<(Vec3, Vec3)> {
        let (point, vector) = match self.candidate {
            Candidate::Single(point, v) => (point, v),
            Candidate::Curved { point, axis, choice: 1, .. } => (point, axis?),
            Candidate::Curved { point, normal, choice: 2, .. } => (point, normal?),
            _ => return None,
        };
        if !point.is_finite() || !vector.is_finite() || vector == Vec3::ZERO {
            return None;
        }
        Some((point, if self.reverse { Vec3::ZERO - vector } else { vector }))
    }
}

pub(crate) fn active(app: &SolveApp) -> bool {
    app.viewport.inspect_pick.as_ref().is_some_and(|p| p.current(app))
}

pub(crate) fn reconcile(app: &mut SolveApp) {
    if !active(app) {
        app.viewport.inspect_pick = None;
    }
    app.viewport_status.picking = app.viewport.inspect_pick.is_some();
}

pub(crate) fn preview(app: &SolveApp) -> Option<(Vec3, Vec3)> {
    let pick = app.viewport.inspect_pick.as_ref()?;
    if !pick.current(app) {
        return None;
    }
    pick.arrow()
}

/// The viewport supplies the clicked face and its ray. A browser row or a saved
/// selection cannot stand in for a point. Use the exact hit on that same world face,
/// never a triangle normal or the face centre. A section can expose a later
/// crossing of the same face. Use the displayed hit only to identify the crossing.
fn face(app: &SolveApp, body: &str, index: usize, displayed: Vec3, ray: (Vec3, Vec3)) -> Option<Candidate> {
    let world = crate::open_meshing::session_world(&app.session);
    let shape = &world.body(body)?.body;
    if shape.is_mesh() {
        return None;
    }
    let (o, d) = ray;
    let cuts = crate::viewport::section_planes(app);
    if !displayed.is_finite() || !crate::view_pick::section_keeps(&cuts, displayed) {
        return None;
    }
    let point = shape
        .face_hits_by_ray(o.into(), d.into())
        .ok()?
        .into_iter()
        .filter(|hit| hit.face == index)
        .map(|hit| Vec3::from(hit.point))
        .filter(|p| p.is_finite())
        .min_by(|a, b| a.dist(displayed).total_cmp(&b.dist(displayed)))?;
    // At a cut rim the mesh can still be visible while the exact point is
    // clipped. Reject it instead of switching to the opposite wall.
    if !crate::view_pick::section_keeps(&cuts, point) {
        return None;
    }
    if let Some((_, n)) = crate::dialogs::planar_face(&app.session, body, index) {
        return Some(Candidate::Single(point, n));
    }
    let axis = crate::dialogs::round_axis(&app.session, &Sel::Face { body: body.into(), index, point }).map(|(_, v)| v);
    let normal = shape.face_normal_at(index, point).ok().flatten().and_then(|n| solidcraft_kernel::affine::directed_unit(n.into())).map(Vec3::from);
    let choice = match (axis, normal) {
        (None, None) => return None,
        (Some(_), Some(_)) => 0,
        (Some(_), None) => 1,
        (None, Some(_)) => 2,
    };
    Some(Candidate::Curved { point, axis, normal, choice })
}

pub(crate) fn viewport_click(app: &mut SolveApp, hit: Option<&Hit>, ray: (Vec3, Vec3)) -> bool {
    if !active(app) {
        return false;
    }
    let candidate = hit.and_then(|hit| match hit {
        Hit::Face { body, index, point } => face(app, body, *index, *point, ray),
        Hit::SketchCurve { sketch, id, point, ink_frame, .. } => {
            let (_, dir) = super::reference_direction(app, &Sel::SketchCurve { sketch: Some(*sketch), id: id.clone() })?;
            let shown = ink_frame.as_ref().map_or(dir, |placement| solidcraft_engine::doc::apply_vector(&placement.frame, dir));
            Some(Candidate::Single(*point, shown))
        }
        Hit::Edge { point, .. } | Hit::Plane { point, .. } => {
            let (_, dir) = super::reference_direction(app, &crate::viewport::hit_sel(hit)?)?;
            Some(Candidate::Single(*point, dir))
        }
        _ => reference(app, &crate::viewport::hit_sel(hit)?),
    });
    replace(app, candidate);
    true
}

// Origin rows already encode their occurrence in their name. Construction rows
// share a feature id, so place the definition once at the row's full path.
fn browser_reference(app: &SolveApp, item: &Sel, path: Option<&[u64]>) -> Option<Candidate> {
    use solidcraft_engine::doc::construct::ConstructGeom;
    let feature = match item {
        Sel::Axis { feature, .. } | Sel::Plane { feature, .. } => *feature,
        _ => return None,
    };
    let (Some(id), Some(path)) = (feature, path.filter(|p| !p.is_empty())) else {
        return reference(app, item);
    };
    let placement = app.session.shown_occurrence_placement(path).ok()?;
    let f = app.session.doc.feature(id)?;
    if f.suppressed || f.component != placement.component {
        return None;
    }
    let state = app.session.model.state();
    let local = state.construct.iter().find(|c| c.feature == id)?;
    match local.geom.placed(&placement.world) {
        ConstructGeom::Axis { origin, dir } => Some(Candidate::Single(origin, dir)),
        ConstructGeom::Plane(plane) => Some(Candidate::Single(plane.origin, plane.normal())),
        ConstructGeom::Point(_) => None,
    }
}

pub(crate) fn browser_click(app: &mut SolveApp, item: Option<&Sel>, path: Option<&[u64]>) -> bool {
    if !active(app) {
        return false;
    }
    let candidate = item.and_then(|item| browser_reference(app, item, path));
    replace(app, candidate);
    true
}

fn reference(app: &SolveApp, item: &Sel) -> Option<Candidate> {
    let (point, vector) = super::reference_direction(app, item)?;
    Some(Candidate::Single(point, vector))
}

pub(crate) fn invalidate(app: &mut SolveApp) {
    replace(app, None);
}

fn replace(app: &mut SolveApp, candidate: Option<Candidate>) {
    if let Some(p) = &mut app.viewport.inspect_pick {
        p.candidate = candidate.unwrap_or(Candidate::Invalid);
        p.reverse = false;
    }
}

pub(super) fn details(app: &SolveApp, effect: &StatusItem) -> Option<Details> {
    let p = app.viewport.inspect_pick.as_ref().filter(|p| p.current(app) && p.owner == identity(effect))?;
    let mut details = Details::default();
    let hint = match p.candidate {
        Candidate::Waiting => tr!("inspect_pick.prompt"),
        Candidate::Invalid => tr!("inspect_pick.invalid"),
        Candidate::Curved { axis: Some(_), normal: Some(_), choice, .. } => {
            let options = [tr!("inspect_pick.choose"), tr!("inspect_pick.axis"), tr!("inspect_pick.normal")].into_iter().map(str::to_owned).collect();
            details.settings.push(field("pick_kind", "inspect_pick.use", DetailValue::Choice { selected: choice, options }));
            tr!("inspect_pick.curved")
        }
        Candidate::Curved { normal: None, .. } => tr!("inspect_pick.axis_only"),
        Candidate::Curved { .. } => tr!("inspect_pick.normal"),
        Candidate::Single(..) => tr!("inspect_pick.preview"),
    };
    details.caption = Some(hint.into());
    if let Some((_, v)) = p.arrow() {
        let label = match effect.setting {
            StatusSetting::Draft { .. } => tr!("ui.details_pull"),
            StatusSetting::Accessibility { .. } => tr!("ui.details_direction"),
            StatusSetting::Overhang { .. } => tr!("ui.details_build_direction"),
            _ => return None,
        };
        details.readout.push((label.into(), crate::viewport_status::direction([v.x, v.y, v.z])));
        details.settings.push(field("pick_reverse", "Reverse", DetailValue::Check(p.reverse)));
        details.actions.push(("pick_apply".into(), tr!("inspect_pick.apply").into()));
    }
    details.actions.push(("pick_cancel".into(), tr!("inspect_pick.cancel").into()));
    Some(details)
}

pub(super) fn dispatch(app: &mut SolveApp, effect: &StatusItem, event: &DetailEvent) -> bool {
    if matches!(event, DetailEvent::Action(id) if id == "direction_pick") {
        let owner = identity(effect);
        if available(app, effect)
            && app.viewport_status.open_key.as_ref() == Some(&owner)
            && let Some(analysis) = app.session.analysis
        {
            app.viewport_status.focus_field = None;
            app.viewport.inspect_pick = Some(Pick {
                owner,
                session: app.session.uid,
                revision: app.session.model_revision(),
                analysis,
                candidate: Candidate::Waiting,
                reverse: false,
            });
        }
        return true;
    }
    let Some(p) = app.viewport.inspect_pick.as_ref().filter(|p| p.current(app) && p.owner == identity(effect)) else { return false };
    match event {
        DetailEvent::Action(id) if id == "pick_apply" => {
            if let Some((_, v)) = p.arrow()
                && let Some(params) = direction_params(effect, v)
            {
                app.viewport.inspect_pick = None;
                if let Err(error) = app.run(&effect.command, params) {
                    app.set_status(error, true);
                }
            }
        }
        DetailEvent::Action(id) if id == "pick_cancel" => app.viewport.inspect_pick = None,
        DetailEvent::Change(id, DetailValue::Choice { selected, .. }) if id == "pick_kind" => {
            if let Some(p) = &mut app.viewport.inspect_pick
                && let Candidate::Curved { choice, axis: Some(_), normal: Some(_), .. } = &mut p.candidate
            {
                *choice = *selected;
                p.reverse = false;
            }
        }
        DetailEvent::Change(id, DetailValue::Check(reverse)) if id == "pick_reverse" => {
            if let Some(p) = &mut app.viewport.inspect_pick {
                p.reverse = *reverse;
            }
        }
        _ => {}
    }
    true
}
