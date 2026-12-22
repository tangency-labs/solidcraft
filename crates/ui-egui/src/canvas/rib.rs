//! Rib and Web use the same length arrows and numeric editor as Extrude.
//! Only a drag changes an automatic depth or end into a distance.

use super::*;
use crate::extrude_face_snap::Stop;
use crate::selection::SelectionExt;
use crate::tool_form::Element;
use cad_geom::extrude::WallFrame;
use solidcraft_engine::doc::ModelState;
use std::sync::{Arc, Weak};

#[derive(Clone)]
struct Placement {
    model: Weak<ModelState>,
    frame: WallFrame,
    stops: [Option<Stop>; 4],
}

// Reuse the exact hits until the path, plane or model moves. Changing the
// length or the width does not need another round of intersection tests.
fn placement(app: &SolveApp, ctx: &egui::Context, d: &Dialog) -> Option<Placement> {
    let Kind::Rib { web, normal, .. } = d.kind else { return None };
    let picks = crate::dialogs::sels(d, 0);
    let sketch = crate::dialogs::picks_sketch(app, picks, None)?;
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(sketch)?;
    let mut ids = picks.curve_ids();
    if web {
        ids.truncate(1);
    }
    let path = ss.rib_path(&ids).ok()?;
    let (middle, tangent) = poly_mid(&path)?;
    let frame = WallFrame::from_path(ss.plane, &path, middle, tangent, normal)?;
    let model = Arc::downgrade(&st);
    let id = egui::Id::unique("sc_rib_placement");
    if let Some(cache) = ctx.data(|m| m.get_temp::<Placement>(id))
        && cache.frame == frame
        && cache.model.ptr_eq(&model)
    {
        return Some(cache);
    }
    let bodies = st.bodies.iter().map(|b| &b.body).collect::<Vec<_>>();
    let hits = solidcraft_engine::kernel::fire_rays_at(&bodies, &frame.rays(), true);
    let stops = std::array::from_fn(|i| {
        hits.get(i)?
            .iter()
            .filter_map(|answer| {
                let hit = answer.hit.as_ref().ok()?;
                Some(Stop { body: st.bodies.get(answer.body)?.name.clone(), face: hit.face, distance: hit.depth })
            })
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
    });
    let result = Placement { model, frame, stops };
    ctx.data_mut(|m| m.insert_temp(id, result.clone()));
    Some(result)
}

// Read the same bound fields as the dialog. An optional dimension only gets
// a handle while the form exposes it, including tools with no end options.
fn expression<'a>(d: &'a mut Dialog, key: &str) -> Option<(&'a str, &'a mut String)> {
    crate::dialogs::tool_fields(d)?.into_iter().find_map(|f| {
        if f.enabled
            && f.id == key
            && let Element::Expression { label, value, .. } = f.element
        {
            Some((label, value))
        } else {
            None
        }
    })
}

fn end_mode<'a>(d: &'a mut Dialog, key: &str) -> Option<&'a mut usize> {
    crate::dialogs::tool_fields(d)?.into_iter().find_map(|f| {
        if f.enabled
            && f.id == key
            && let Element::Choice { selected, .. } = f.element
        {
            Some(selected)
        } else {
            None
        }
    })
}

pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) -> Option<()> {
    let Placement { frame, stops, .. } = placement(app, ui.ctx(), d)?;
    let Kind::Rib { normal, flip, symmetric, extend, ref thickness, ref depth, .. } = d.kind else { return None };
    let doc = &app.session.doc;
    let length = |v: &str| crate::length_input::eval(doc, v, ValueKind::Length).ok().filter(|x| x.is_finite());
    let width = length(thickness).unwrap_or_default();
    let [front, back, start, end] = stops;
    // The in-plane command prefers the nearer support for a tie. A Normal
    // wall prefers the positive side when both sides meet material.
    let toward_back = back.as_ref().is_some_and(|b| front.as_ref().is_none_or(|a| !normal && b.distance < a.distance));
    let reverse = toward_back ^ (flip && !symmetric);
    let stop = if reverse { back } else { front };
    let height = length(depth).or_else(|| stop.as_ref().map(|s| s.distance)).unwrap_or_default();
    let stations = frame.stations(width, height, reverse);
    let t = Tokens::get();
    let active_id = egui::Id::unique("sc_rib_field").with(d.opened);
    let mut active = ui.data(|m| m.get_temp::<&'static str>(active_id)).unwrap_or("thickness");
    let mut handles = Vec::new();
    let mut handled = false;
    let mut released = false;
    let mut anchor = proj.to_screen(frame.middle)?;
    let mut arrow = |key: &'static str, base: Vec3, dir: Vec3, distance: f64, signed: bool, stop: Option<Stop>| {
        let bs = proj.to_screen(base)?;
        let line = ArrowLine {
            base,
            bs,
            n: dir,
            l: distance,
            signed,
            clear_px: 0.,
            look: ArrowLook::Plain,
            max: None,
            head_on_value: true,
            give_way: None,
            base_dot: false,
        };
        let id = egui::Id::unique("sc_rib_arrow").with(key);
        let mut text = String::new();
        let ink = if key == "depth" { second_inks() } else { [t.manipulator, t.accent] };
        let (tip, snapped, double) = drag_arrow_to(
            doc,
            ui,
            painter,
            proj,
            line,
            id,
            app.cam.half_height(),
            grid_draw_context(app, proj),
            stop.as_slice(),
            app.preferences.length_decimals,
            &mut text,
            ink,
        )?;
        crate::scenario::publish_handle(key, tip);
        handles.push(arrow_grab(bs, tip));
        let done = ui.ctx().drag_stopped_id() == Some(id);
        if ui.ctx().is_being_dragged(id) || done || double {
            active = key;
            handled = true;
            released = done;
        }
        if active == key {
            anchor = tip
        }
        if let Some(ref hit) = snapped {
            crate::extrude_face_snap::set(Some(hit.clone()));
        }
        Some((text, snapped.is_some(), double))
    };

    if let Some((text, _, _)) = arrow("thickness", frame.middle, frame.across, stations.half_width, false, None)
        && !text.is_empty()
        && let Some(half) = length(&text)
        && let Kind::Rib { thickness, .. } = &mut d.kind
    {
        *thickness = format_len(doc, half * 2.);
    }
    if let Some((text, _, double)) = arrow("depth", frame.middle, stations.direction, height, false, stop)
        && let Kind::Rib { depth, flip, .. } = &mut d.kind
    {
        if double && !symmetric {
            *flip = !*flip;
        } else if !text.is_empty() {
            *depth = text;
        }
    }

    for ((base, outward), mut support, (mode_key, key)) in
        frame.ends.into_iter().zip([start, end]).zip([("start_mode", "start_offset"), ("end_mode", "end_offset")])
    {
        let Some(&mut mode) = end_mode(d, mode_key) else { continue };
        let offset = expression(d, key).and_then(|(_, v)| length(v)).unwrap_or_default();
        let to_support = mode == 3 || (mode == 0 && extend && !normal);
        let distance = if to_support { support.as_ref().map_or(0., |s| s.distance - offset) } else { -offset };
        if let Some((text, snap, _)) = arrow(key, base, outward, distance, true, support.take())
            && !text.is_empty()
            && let Some(along) = length(&text)
        {
            *end_mode(d, mode_key)? = if snap { 3 } else { 2 };
            *expression(d, key)?.1 = if snap { String::new() } else { format_len(doc, -along) };
        }
    }
    if let Some((_, value)) = expression(d, "fillet")
        && let Some(radius) = length(value).filter(|r| *r > 0.)
        && let Some((text, _, _)) = arrow("fillet", stations.root, -frame.across, radius, false, None)
        && !text.is_empty()
    {
        *value = text;
    }
    if let Some((_, value)) = expression(d, "draft")
        && let Ok(angle) = crate::length_input::eval(doc, value, ValueKind::Angle)
        && angle != 0.
        && height > 0.
        && taper_handle(ui, painter, proj, stations.edge, stations.span, frame.across, angle, (-89., 89.), value, &mut handles)
    {
        active = "draft";
        handled = true;
    }
    box_takes_keyboard(ui.ctx(), d, handled, released);
    let focus = take_focus(ui.ctx(), d);
    if expression(d, active).is_none() {
        active = "thickness";
    }
    ui.data_mut(|m| m.insert_temp(active_id, active));
    let (label, value) = expression(d, active)?;
    let place = BoxPlace { handle_obstacles: &handles, ..box_place(app, proj) };
    value_box(ui, label, value, anchor + vec2(16., -12.), focus || handled, place);
    Some(())
}
