//! The sizes of the open Boss, Lip, Rest and Snap Fit windows as arrows in the model (#41267),
//! beside the arrow of the Height or the Length: the side of a boss and its hole, the sides of a
//! rest, a lip's width across its rim, and a snap fit's arm and catch. They are the base shapes'
//! size arrows (the parent module), and their values the Hole's ([`super::hole`]); which wall moves,
//! and how far it may go, is `place_gizmo::plastic_sizes`' to say.
//!
//! Seen from so far that two grips would lie on each other, the one that is pulled stays, then the
//! one whose value has the keyboard, then the Height, then the others in their order. A snap fit
//! then leaves out Width and Catch Length altogether: they come back with the zoom.

use std::sync::Arc;

use cad_geom::plastic_walls::{Rim, RimPlace};
use cad_values::Vec3;
use egui::{Id, Pos2};
use solidcraft_engine::Sel;

use super::hole::{APART, Pulls, focused_of, hangs, keep_parameter, stand};
use super::{SHORTEST, arrow_id, first_inks, pull, side};
use crate::SolveApp;
use crate::canvas::{ARROW_STUB, arrow_ends, arrow_grab, px_length, second_inks};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_plastic::Pl;
use crate::place_gizmo::plastic_sizes::{Seen, handles};
use crate::viewport::Proj;

/// How far along a lip's edge from the place picked the arrow of its width stands (logical
/// points), clear of the Height arrow there.
const BESIDE: f32 = 64.0;

/// A snap fit's sizes that give way where two grips meet.
const GIVE_WAY: [&str; 2] = ["width", "catch_length"];

/// What [`show`] drew.
#[derive(Default)]
pub(in crate::canvas) struct Drawn {
    /// What the arrows and the value box cover on the screen, for the other box to keep clear of.
    pub covered: Vec<egui::Rect>,
    /// The Height arrow gives way to another.
    pub no_height: bool,
}

/// Draw the arrows of a plastic feature at `foot` on a face that `out` (unit) points out of, take
/// their drags, and show the value of the one pulled last.
pub(in crate::canvas) fn show(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    (foot, out): (Vec3, Vec3),
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Drawn {
    let mut drawn = Drawn::default();
    let Kind::Plastic(pl) = &d.kind else { return drawn };
    let keys = pl.sizes();
    let ctx = ui.ctx().clone();
    let rim = rim_place(app, &ctx, proj, d, foot);
    let handles = handles(app, d, foot, out, Seen { side: &|at| side(app, proj, at, Some(out)), rim });
    let stands: Vec<_> = handles.iter().map(|h| stand(app, &ctx, proj, d, &h.size, h.runs)).collect();
    let height = height_line(app, proj, d, foot, out);
    let mut grips: Vec<(Option<&str>, Pos2)> = handles.iter().zip(&stands).filter_map(|(h, s)| Some((Some(h.size.key), s.as_ref()?.1))).collect();
    grips.extend(height.map(|(_, tip)| (None, tip)));
    let pressed = |id: Id| crate::motion::primary_dragging(&ctx, id);
    let wanted = if pressed(Id::unique("sc_manipulator")) {
        Some(None)
    } else {
        keys.iter().copied().find(|key| pressed(arrow_id(key))).or_else(|| focused_of(&ctx, keys)).map(Some)
    };
    let give_way: &[&str] = if matches!(d.kind, Kind::Plastic(Pl::SnapFit { .. })) { &GIVE_WAY } else { &[] };
    let shown = apart(&grips, wanted, give_way);
    drawn.no_height = height.is_some() && !shown.contains(&None);
    if !drawn.no_height {
        drawn.covered.extend(height.map(|(tail, tip)| arrow_grab(tail, tip)));
    }
    let mut pulls = Pulls::new(&ctx, d);
    for (handle, stand) in handles.iter().zip(stands) {
        let size = &handle.size;
        let line = stand.filter(|_| shown.contains(&Some(size.key))).and_then(|(stand, _)| {
            let ink = if handle.second { second_inks() } else { first_inks() };
            keep_parameter(app, d, size.key, solidcraft_engine::doc::expr::Kind::Length, |d| {
                pull(app, ui, painter, proj, d, size, stand, ink, grid_ctx)
            })
        });
        drawn.covered.extend(line.map(|(tail, tip)| arrow_grab(tail, tip)));
        pulls.drew(&ctx, d, size.key, arrow_id(size.key), || hangs(proj, size, line));
    }
    if let Some(pulled) = pulls.keep(&ctx) {
        pulls.show_value(app, ui, proj, d, pulled, foot, &mut drawn.covered);
    }
    drawn
}

/// The Height or the Length arrow the window has beside these (`canvas::draw`): its tail and its
/// tip, unless it points at the viewer.
fn height_line(app: &SolveApp, proj: &Proj, d: &Dialog, foot: Vec3, out: Vec3) -> Option<(Pos2, Pos2)> {
    let l = crate::hole_params::plastic_height(&app.session.doc, &d.kind)?;
    let least = px_length(proj, app.cam.half_height(), ARROW_STUB + crate::place_gizmo::arrow_clearance(app, d));
    let (tail, tip) = arrow_ends(foot, out, l, least, false);
    let (tail, tip) = (proj.to_screen(tail)?, proj.to_screen(tip)?);
    ((tip - tail).length() >= SHORTEST).then_some((tail, tip))
}

/// Which of the grips at `grips` are drawn, each by its size's key and the Height's as `None`: all
/// of them, or where two are nearer than [`APART`], the `wanted` one first, then the Height's and
/// the others in their order, each that is clear of those before it. Those in `give_way` are then
/// left out unless they are wanted.
fn apart<'a>(grips: &[(Option<&'a str>, Pos2)], wanted: Option<Option<&str>>, give_way: &[&str]) -> Vec<Option<&'a str>> {
    let near = |a: Pos2, b: Pos2| (a - b).length() < APART;
    let meet = grips.iter().enumerate().any(|(i, (_, a))| grips.iter().skip(i + 1).any(|(_, b)| near(*a, *b)));
    if !meet {
        return grips.iter().map(|(key, _)| *key).collect();
    }
    let mut order: Vec<_> = grips.iter().filter(|(key, _)| wanted == Some(*key) || key.is_none_or(|key| !give_way.contains(&key))).collect();
    order.sort_by_key(|(key, _)| if wanted == Some(*key) { 0 } else { 1 + u8::from(key.is_some()) });
    let mut kept: Vec<(Option<&str>, Pos2)> = Vec::new();
    for (key, tip) in order {
        if kept.iter().all(|(_, other)| !near(*tip, *other)) {
            kept.push((*key, *tip));
        }
    }
    kept.into_iter().map(|(key, _)| key).collect()
}

/// What a lip's rim is read from: the design, the window, the body and the place picked on it, and
/// the edge chosen.
type RimKey = (u64, u64, String, [u64; 3], bool);

/// Where the arrow of a lip's width stands: on the edge of the rim picked at `at` that Rim Edge
/// says. The rim is read from the body once, and again only when what it is read from changes.
fn rim_place(app: &SolveApp, ctx: &egui::Context, proj: &Proj, d: &Dialog, at: Vec3) -> Option<RimPlace> {
    let Kind::Plastic(Pl::Lip { outside, .. }) = &d.kind else { return None };
    let Sel::Face { body, .. } = d.inputs.first()?.items.first()? else { return None };
    let key: RimKey = (app.session.revision, d.opened, body.clone(), [at.x, at.y, at.z].map(f64::to_bits), *outside);
    let id = Id::unique("sc_lip_rim");
    let rim = match ctx.data(|m| m.get_temp::<(RimKey, Option<Arc<Rim>>)>(id)).filter(|(read, _)| *read == key) {
        Some((_, rim)) => rim,
        None => {
            let world = crate::open_meshing::session_world(&app.session);
            let rim = world.body(body).and_then(|b| solidcraft_engine::doc::plastic::lip_rim(&b.body, at, *outside)).map(Arc::new);
            ctx.data_mut(|m| m.insert_temp(id, (key, rim.clone())));
            rim
        }
    };
    rim?.place(at, px_length(proj, app.cam.half_height(), BESIDE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_grips_meet_the_pulled_one_the_edited_one_and_the_height_stay_in_that_order() {
        let at = |x: f32, y: f32| Pos2::new(x, y);
        let arm = |width: Pos2| {
            [
                (Some("thickness"), at(-50.0, 0.0)),
                (Some("catch_depth"), at(50.0, -20.0)),
                (Some("width"), width),
                (Some("catch_length"), at(40.0, 60.0)),
                (None, at(0.0, -100.0)),
            ]
        };
        let all = apart(&arm(at(74.0, -20.0)), None, &GIVE_WAY);
        assert_eq!(all.len(), 5, "24 apart is enough: {all:?}");
        // Width near Catch Depth: both sizes that give way go.
        let near = arm(at(73.0, -20.0));
        assert_eq!(apart(&near, None, &GIVE_WAY), [None, Some("thickness"), Some("catch_depth")]);
        // With the keyboard in Width, or while it is pulled, Catch Depth gives way to it.
        assert_eq!(apart(&near, Some(Some("width")), &GIVE_WAY), [Some("width"), None, Some("thickness")]);
        // A size without an arrow here is none to keep.
        assert_eq!(apart(&near, Some(Some("length")), &GIVE_WAY), [None, Some("thickness"), Some("catch_depth")]);
        // A boss keeps what is clear of the Height and of each other.
        let boss = [
            (Some("diameter"), at(60.0, 0.0)),
            (Some("hole_diameter"), at(-60.0, -40.0)),
            (Some("hole_depth"), at(50.0, 0.0)),
            (None, at(0.0, -100.0)),
        ];
        assert_eq!(apart(&boss, None, &[]), [None, Some("diameter"), Some("hole_diameter")]);
        // The Height gives way to a size with the keyboard, and stays while it is pulled itself.
        let over = [(Some("diameter"), at(5.0, 0.0)), (None, at(0.0, 0.0))];
        assert_eq!(apart(&over, Some(Some("diameter")), &[]), [Some("diameter")]);
        assert_eq!(apart(&over, Some(None), &[]), [None]);
    }
}
