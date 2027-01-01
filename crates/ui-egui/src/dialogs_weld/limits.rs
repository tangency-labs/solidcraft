//! From/To's limits picked in the view (#24180 W32): a box clicked takes the next pick, as Size up to's does,
//! and that pick is no pick of the joint.

use super::*;
use crate::weld_panel::limits::LimitBox;
use solidcraft_engine::doc::weld_limits::{LimitAt, WeldLimit};

/// A pick as weld.create's `from` and `to` take it, and what the panel calls it. None for one a weld cannot run to.
fn limit_of(sel: &Sel) -> Option<(Value, String)> {
    match sel {
        Sel::Face { .. } => Some((pick_of(sel)?, chip(sel)?)),
        Sel::Vertex { body, .. } => {
            let mut corner = pick_of(sel)?;
            if !body.is_empty() {
                corner["body"] = json!(body);
            }
            Some((corner, chip(sel)?))
        }
        Sel::Plane { name, feature } => Some((json!({"plane": name, "feature": feature}), name.clone())),
        _ => None,
    }
}

/// The box From or To was clicked in is armed for the next pick, or let go where it was; and a pick made since
/// goes into it.
pub(super) fn follow(app: &mut SolveApp, d: &mut Dialog) {
    let count = d.inputs.first().map_or(0, |input| input.items.len());
    let Kind::Weld(state) = &mut d.kind else { return };
    // (Size up to's box clicked meanwhile, From/To unticked, or another type: let go)
    let shown = state.panel.extent && state.panel.extent_built() && !state.panel.edits_other();
    if state.panel.limits.active.is_some() && (state.size_from.is_none() || state.panel.size_target_active || !shown) {
        state.panel.limits.active = None;
        if !state.panel.size_target_active {
            state.size_from = None;
        }
    }
    if let Some(to) = state.panel.limits.clicked.take() {
        let again = state.panel.limits.active == Some(to);
        (state.size_from, state.panel.limits.active, state.panel.size_target_active) = (None, None, false);
        if again {
            return;
        }
        if count == 0 {
            d.refuse(app, "From and To: pick the joint first, then click this box and pick what the weld runs from or to.".into());
            return;
        }
        (state.size_from, state.panel.limits.active) = (Some(count), Some(to));
        app.set_status("Pick a face, a corner or a plane for the weld to run from or to. It is not added to the picks.".to_owned(), false);
        return;
    }
    let (Some(to), Some(before)) = (state.panel.limits.active, state.size_from) else { return };
    if count == before {
        return;
    }
    (state.size_from, state.panel.limits.active) = (None, None);
    let Some(input) = d.inputs.first_mut().filter(|_| count > before) else { return };
    let Some(picked) = input.items.last().cloned() else { return };
    if input.chain != Some(true) || take_last_pick(input).is_none() {
        input.items.truncate(before);
    }
    match limit_of(&picked) {
        Some((limit, name)) => {
            state.panel.limit_picked(to, limit, name);
            state.panel.limits.at(to).sel = Some(picked);
        }
        None => d.refuse(app, "From and To: pick a face, a corner or a plane.".into()),
    }
}

/// The limits of the saved weld `s` in the panel, its lengths read already.
pub(super) fn load(app: &SolveApp, p: &mut WeldPanelState, s: &solidcraft_engine::doc::weld::WeldSettings) {
    let Some(limits) = &s.limits else { return };
    let offset = |limit: &WeldLimit| if limit.offset == 0.0 { String::new() } else { p.shown(limit.offset) };
    let of = |limit: &Option<WeldLimit>| {
        let Some(limit) = limit else { return LimitBox::default() };
        let sel = match &limit.at {
            LimitAt::Face(pick) => {
                let (Some(body), Some(index), Some(at)) = (pick.body.clone(), pick.index, pick.face) else { return LimitBox::default() };
                Sel::Face { body, index, point: at.into() }
            }
            LimitAt::Vertex { point, body, .. } => Sel::Vertex { body: body.clone(), point: (*point).into() },
            LimitAt::Origin(name) => Sel::Plane { name: name.clone(), feature: None },
            LimitAt::Plane(id) => {
                let name = app.session.doc.feature(*id).map_or_else(|| "Plane".to_owned(), |f| f.name.clone());
                Sel::Plane { name, feature: Some(*id) }
            }
        };
        let Some((picked, name)) = limit_of(&sel) else { return LimitBox::default() };
        LimitBox { picked: Some(picked), name, offset: offset(limit), sel: Some(sel), lost: false }
    };
    let (from, to) = (of(&limits.from), of(&limits.to));
    p.take_limits(from, to, limits.to_end);
}
