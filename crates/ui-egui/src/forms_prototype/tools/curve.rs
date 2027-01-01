//! Ordered transient Insert Point clicks consume the shared exact-curve cache.
use super::*;
use cad_geom::det;
use std::collections::VecDeque;
/// A pick: the edge, the share of the way along it, and the place on the surface.
pub(super) type Point = ([usize; 2], f64, Vec3);
struct Click {
    source: curves::Key,
    projection: Proj,
    position: Pos2,
}
#[derive(Default)]
pub(super) struct State {
    clicks: VecDeque<Click>,
    chain_source: Option<curves::Key>,
    commit: bool,
}
fn fail(app: &mut SolveApp, message: String) {
    app.forms_prototype.tools.curve.clicks.clear();
    app.forms_prototype.tools.curve.commit = false;
    app.set_status(message, true);
}
/// The nearest edge under the cursor. The first edge of the chain, picked again, closes the cut where it began.
fn pick(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Point> {
    let point = curves::nearest(app, proj, pos)?;
    let chain = &app.forms_prototype.tools.chain;
    Some(chain.first().filter(|first| chain.len() > 1 && first.0 == point.0).copied().unwrap_or(point))
}
/// The point that two edges beside each other share.
fn corner((from, ..): Point, (to, ..): Point) -> Option<usize> {
    from.into_iter().find(|id| from != to && to.contains(id))
}
/// Moves the points of a chain with a corner to where its cut lands. The cut splits the cage edges, and the
/// surface runs past the new points: on regular faces a third of the way towards the middle of the edge. A
/// sharp point holds the surface: each step of its sharpness, which it has from the ends of the edge, halves
/// that way.
pub(super) fn show_landing(app: &SolveApp, points: &mut [Point]) {
    let Some(form) = &app.session.forms_prototype else { return };
    let sharpness = |id: usize| form.cage.vertex_creases.iter().find(|crease| crease.vertex == id).map_or(0.0, |crease| crease.sharpness);
    if points.windows(2).any(|pair| corner(pair[0], pair[1]).is_some()) {
        for (edge, share, place) in points {
            let [from, to] = edge.map(sharpness);
            let way = (0.5 - *share) / 3.0 * det::exp2(-(from + (to - from) * *share));
            let landing = curves::get(app, *edge).and_then(|curve| curve.at(*share + way).ok());
            *place = landing.unwrap_or(*place);
        }
    }
}
/// The cut from one point to the next: straight, or around the corner that their edges share.
pub(super) fn between(app: &SolveApp, from: Point, to: Point) -> Vec<Vec3> {
    let (a, b) = (from.2, to.2);
    match corner(from, to).and_then(|id| app.session.forms_prototype.as_ref()?.surface.vertices.get(id)) {
        Some(&corner) => vec![a, a + b - corner, b],
        None => vec![a, b],
    }
}
pub(super) fn point(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, pos: Pos2, clicked: bool) -> Option<Point> {
    if super::needs_symmetry_off(app) {
        if clicked {
            super::refuse_symmetry(app);
        }
        return None;
    }
    if clicked {
        if app.forms_prototype.tools.curve.clicks.len() + app.forms_prototype.tools.chain.len() >= 32 {
            app.set_status(tr!(app, "forms.prototype.insert_point_limit").to_owned(), true);
            return None;
        }
        if let Some(source) = curves::source(app) {
            app.forms_prototype.tools.curve.clicks.push_back(Click { source, projection: *proj, position: pos });
            curves::prepare_explicit(app, ctx);
        }
    }
    tick(app, ctx);
    pick(app, proj, pos)
}
pub(super) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    curves::tick(app, ctx);
    let current = curves::source(app);
    if app.forms_prototype.tools.curve.chain_source.as_ref().is_some_and(|given| Some(given) != current.as_ref()) {
        app.forms_prototype.tools.chain.clear();
        app.forms_prototype.tools.curve.chain_source = None;
    }
    while let Some(click) = app.forms_prototype.tools.curve.clicks.pop_front() {
        if Some(&click.source) != current.as_ref() {
            fail(app, tr!(app, "forms.prototype.changed_during_fit").to_owned());
            break;
        }
        match curves::ready(app) {
            None => {
                app.forms_prototype.tools.curve.clicks.push_front(click);
                break;
            }
            Some(Err(error)) => {
                let error = error.to_owned();
                fail(app, error);
                break;
            }
            Some(Ok(_)) => {}
        }
        let Some(point) = pick(app, &click.projection, click.position) else {
            fail(app, tr!(app, "forms.prototype.insert_curve_miss").to_owned());
            break;
        };
        app.forms_prototype.tools.curve.chain_source = Some(click.source);
        app.forms_prototype.tools.chain.push(point);
    }
    if app.forms_prototype.tools.curve.commit && app.forms_prototype.tools.curve.clicks.is_empty() {
        app.forms_prototype.tools.curve.commit = false;
        super::commit_chain(app, ctx);
    }
}
pub(super) fn defer_commit(app: &mut SolveApp) -> bool {
    if app.forms_prototype.tools.curve.chain_source.as_ref().is_some_and(|given| curves::source(app).as_ref() != Some(given)) {
        app.forms_prototype.tools.chain.clear();
        fail(app, tr!(app, "forms.prototype.changed_during_fit").to_owned());
        return true;
    }
    if app.forms_prototype.tools.curve.clicks.is_empty() {
        false
    } else {
        app.forms_prototype.tools.curve.commit = true;
        true
    }
}
pub(crate) fn can_undo_insert_point(app: &SolveApp) -> bool {
    app.session.forms_prototype.is_some() && app.forms_prototype.tools.mode == Mode::Points && app.forms_prototype.pending.is_none() && !empty(app)
}

pub(crate) fn undo_insert_point(app: &mut SolveApp) -> bool {
    if !can_undo_insert_point(app) {
        return false;
    }
    let tools = &mut app.forms_prototype.tools;
    // Unresolved picks follow every resolved point. A deferred Enter belongs to
    // the old chain and must not apply the shortened one when the fit finishes.
    tools.curve.commit = false;
    if tools.curve.clicks.pop_back().is_none() {
        tools.chain.pop();
        if tools.chain.is_empty() {
            tools.curve.chain_source = None;
        }
    }
    true
}

pub(super) fn empty(app: &SolveApp) -> bool {
    app.forms_prototype.tools.chain.is_empty() && app.forms_prototype.tools.curve.clicks.is_empty()
}
#[cfg(test)]
pub(super) fn queue_for_test(app: &mut SolveApp, projection: Proj, position: Pos2) {
    let source = curves::source(app).unwrap();
    app.forms_prototype.tools.curve.clicks.push_back(Click { source, projection, position });
}
