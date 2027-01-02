//! A weld's From and To limits (#24180 W32) on the model: checked and named as the weld is made, and
//! found again at every build, as its picks are. Only the model knows where a plane is, so it is given
//! to the builder here ([`WeldLimit::now`](crate::weld_limits::WeldLimit::now)). A limit that is gone
//! does not lose the weld, whose joint is still there: the builder is told, and lays it as last measured.

use std::borrow::Cow;

use cad_values::Vec3;
use solidcraft_geom::prelude::*;

use super::{WeldStatus, follow_pick, nearest_on, saved_point_on, snap_picks};
use crate::construct::ConstructGeom;
use crate::naming::{face_names, locate_vertex, vertex_names, vertex_near};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_limits::{LimitAt, LimitNow, WeldLimit, WeldLimits};
use crate::{ModelBody, ModelState};

/// The plane `at` names, on `state`, or that it is gone; `None` for a face or a corner.
fn plane_now(at: &LimitAt, state: &ModelState) -> Option<LimitNow> {
    let plane = |point: Vec3, normal: Vec3| LimitNow::Plane { point: point.into(), normal: normal.into() };
    match at {
        LimitAt::Origin(name) => Some(plane(
            Vec3::ZERO,
            match name.as_str() {
                "XY" => Vec3::Z,
                "XZ" => Vec3::Y,
                _ => Vec3::X,
            },
        )),
        LimitAt::Plane(feature) => Some(match state.construct.iter().find(|c| c.feature == *feature).map(|c| &c.geom) {
            Some(ConstructGeom::Plane(p)) => plane(p.origin, p.normal()),
            _ => LimitNow::Lost("its construction plane is gone".into()),
        }),
        LimitAt::Face(_) | LimitAt::Vertex { .. } => None,
    }
}

/// `settings` with the planes its limits name where they are on `state`, for [`follow_weld`](super::follow_weld),
/// which finds the rest by name.
pub fn with_planes<'a>(settings: &'a WeldSettings, state: &ModelState) -> Cow<'a, WeldSettings> {
    if settings.limits.is_none() {
        return Cow::Borrowed(settings);
    }
    let mut now = settings.clone();
    for limit in now.limits.iter_mut().flat_map(WeldLimits::each_mut) {
        limit.now = plane_now(&limit.at, state);
    }
    Cow::Owned(now)
}

/// `build` with `settings` whose limits are where they are on `state`; they are left as they were asked.
pub fn with_limits<R>(settings: &mut WeldSettings, state: &ModelState, build: impl FnOnce(&mut WeldSettings) -> R) -> R {
    if settings.limits.is_none() {
        return build(settings);
    }
    let parts: Vec<&ModelBody> = state.bodies.iter().collect();
    let mut now = with_planes(settings, state).into_owned();
    follow_limits(&mut now, &parts);
    let asked = std::mem::replace(&mut settings.limits, now.limits);
    let built = build(settings);
    settings.limits = asked;
    built
}

/// The faces and corners the limits of `settings` name found again on `parts`, the ones that are gone told
/// as such.
pub(super) fn follow_limits(settings: &mut WeldSettings, parts: &[&ModelBody]) {
    for limit in settings.limits.iter_mut().flat_map(WeldLimits::each_mut) {
        let found = match &mut limit.at {
            LimitAt::Face(pick) => follow_face(pick, parts),
            LimitAt::Vertex { point, body, name } => match parts.iter().find(|part| part.name == *body) {
                Some(part) => match locate_vertex(part, name, Vec3::from(*point)) {
                    Ok(hit) => {
                        *point = hit.point.into();
                        Ok(())
                    }
                    Err(_) => Err(format!("its corner of part `{body}` is gone")),
                },
                None => Err(format!("part `{body}` is gone")),
            },
            LimitAt::Origin(_) | LimitAt::Plane(_) => Ok(()),
        };
        if let Err(why) = found {
            limit.now = Some(LimitNow::Lost(why));
        }
    }
}

/// `settings` as they are saved: without what its limits were given for a build.
pub(super) fn settled(mut settings: WeldSettings) -> WeldSettings {
    if let Some(limits) = &mut settings.limits {
        limits.last = None;
        limits.each_mut().for_each(|limit| limit.now = None);
    }
    settings
}

/// The face a limit is on found again; of one cut in pieces, which are all of the one face, the piece
/// nearest the click.
fn follow_face(pick: &mut WeldPick, parts: &[&ModelBody]) -> Result<(), String> {
    let found = follow_pick(pick, true, parts);
    // (a place on a face is kept by its edges; a limit's click only tells which crossing is meant)
    pick.from_edges = None;
    match found {
        Ok(_) => Ok(()),
        Err(WeldStatus::Ambiguous { part, faces, .. }) => {
            let part = parts.iter().find(|b| b.name == part).ok_or("its part is gone")?;
            let at = pick.face.map(Vec3::from).unwrap_or(Vec3::ZERO);
            let near = faces.into_iter().filter_map(|face| Some((face, nearest_on(part, face, at)?)));
            let (face, on) = near.min_by(|a, b| a.1.dist(at).total_cmp(&b.1.dist(at))).ok_or("its face is gone")?;
            (pick.index, pick.face) = (Some(face), Some(on.into()));
            Ok(())
        }
        Err(WeldStatus::Lost(why) | WeldStatus::Failed(why) | WeldStatus::Suppressed(why) | WeldStatus::NoLongerFits { why, .. }) => Err(why),
        Err(WeldStatus::Built) => Err("it is not found".into()),
    }
}

/// The limits asked for in `settings`, a weld being made or edited, checked on `state`: each click put on its
/// exact face or corner, and that named, so that it is found again. One the edit leaves as it is in `saved`
/// stays though it is gone.
///
/// # Errors
/// In words, for a face, a corner or a plane that is not there.
pub fn take_limits(settings: &mut WeldSettings, saved: Option<&WeldLimits>, state: &ModelState) -> Result<(), String> {
    snap_picks(settings, state);
    let Some(limits) = &mut settings.limits else { return Ok(()) };
    let bare = |limit: &WeldLimit| WeldLimits { from: Some(limit.clone()), ..WeldLimits::default() }.unnamed().from.map(|l| l.at);
    let kept = [saved.and_then(|s| s.from.as_ref()), saved.and_then(|s| s.to.as_ref())];
    for (limit, kept) in [&mut limits.from, &mut limits.to].into_iter().zip(kept) {
        let Some(limit) = limit else { continue };
        if let Err(why) = take(&mut limit.at, state) {
            let same = kept.filter(|kept| bare(kept) == bare(limit)).ok_or(why)?;
            limit.at = same.at.clone();
        }
    }
    Ok(())
}

fn take(at: &mut LimitAt, state: &ModelState) -> Result<(), String> {
    match at {
        LimitAt::Face(pick) => {
            let part = pick.body.as_deref().and_then(|name| state.body(name)).ok_or("the part a limit is on does not exist")?;
            let face = pick.index.filter(|&face| !part.body.is_mesh() && face < part.body.face_count());
            let face = face.ok_or("a limit needs a face of an exact body")?;
            if !saved_point_on(part, pick, face) {
                return Err(format!("the limit's point is not on face {face} of part `{}`: pick on the face itself", part.name));
            }
            pick.name = face_names(part).get(face).filter(|name| !name.is_empty()).cloned();
        }
        LimitAt::Vertex { point, body, name } => {
            let at = Vec3::from(*point);
            let near = |part: &ModelBody| vertex_near(part, at).map(|(vertex, off)| (off, vertex));
            let parts = state.bodies.iter().filter(|part| body.is_empty() || part.name == *body);
            let found = parts.filter_map(|part| Some((part, near(part)?))).min_by(|a, b| a.1.0.total_cmp(&b.1.0));
            let (part, (_, vertex)) = found.ok_or("a limit's point is a corner of a part")?;
            let named = vertex_names(part).get(vertex).filter(|name| !name.is_empty()).cloned();
            *point = part.body.vertex_point(vertex).ok_or("a limit's point is a corner of a part")?.into();
            *name = named.ok_or("this corner has no name to find it again by: pick a face or a plane")?;
            body.clone_from(&part.name);
        }
        LimitAt::Origin(_) | LimitAt::Plane(_) => {
            if let Some(LimitNow::Lost(_)) = plane_now(at, state) {
                return Err("the plane a limit is on does not exist".into());
            }
        }
    }
    Ok(())
}

/// Whether the planes the limits of `s` name are on `was` where they are on `now`: a construction plane that
/// moves changes no part, and still ends the weld elsewhere.
pub fn same_planes(s: &WeldSettings, was: &ModelState, now: &ModelState) -> bool {
    s.limits.iter().flat_map(WeldLimits::each).all(|limit| plane_now(&limit.at, was) == plane_now(&limit.at, now))
}
