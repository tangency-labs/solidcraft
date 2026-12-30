//! Handles in the model for the surface tools (#41263): Extend's and Ruled Surface's distance arrow
//! at the middle of the first edge, with the handle that turns the strip, Offset Curve's arrow
//! across the curve on its face, and Surface Extrude's taper. Where they stand and point is the
//! kernel's answer for the strip or offset the tool builds, so the preview's far edge is under the
//! arrow's tip. [`super::draw`] draws them with the shared arrow, ring and value box.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use cad_geom::least_width::square_to;
use cad_geom::strip_frame::{StripTurn, left_of};
use cad_values::Vec3;
use egui::{Stroke, vec2};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::kernel;
use solidcraft_engine::sketch::LinkSource;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::{Strip, StripBy, Surf};
use crate::pulled_params::{self, Field};
use crate::viewport::Proj;

/// How far past the arrow's tip the handle that turns a strip stands, and how far from the edge
/// where there is no arrow, in pixels.
const PAST_TIP: f64 = 46.0;
const NO_ARROW: f64 = 70.0;

/// Where a tool's handles stand: the point, the way the distance grows from it, and the directions
/// the angle turns it between.
#[derive(Clone, Copy, Debug)]
struct Stand {
    at: Vec3,
    way: Vec3,
    turn: Option<StripTurn>,
}

/// What the kernel is asked for a [`Stand`].
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Strip(Strip),
    Offset(LinkSource),
}

/// The last answer, kept for the one window drawn: it is asked for every frame, and changes only
/// with the model and the picks.
struct Kept {
    model: Weak<ModelState>,
    ask: Ask,
    stand: Option<Stand>,
}

/// The radii a taper stops at for the profiles and curves of a surface extrude, kept likewise.
struct KeptRadii {
    model: Weak<ModelState>,
    of: (u64, Vec<usize>, Vec<String>),
    radii: Option<(f64, f64)>,
}

thread_local! {
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
    static RADII: RefCell<Option<KeptRadii>> = const { RefCell::new(None) };
}

/// Whether the window's distance arrow is one of these: a pull of it can be taken back with Esc
/// and changes the parameter its field names.
pub(super) fn owns_arrow(d: &Dialog) -> bool {
    pulled_params::text(d, Field::Distance).is_some()
}

fn ask(app: &SolveApp, st: &ModelState, d: &Dialog) -> Option<Ask> {
    let Kind::Surface(k) = &d.kind else { return None };
    let Surf::OffsetCurve(o) = k else { return crate::dialogs_surface::strip(app, k, &d.inputs, &d.extra).map(Ask::Strip) };
    let Sel::Face { body, point, .. } = d.inputs.first()?.items.first()? else { return None };
    let from = match d.inputs.get(1)?.items.first()? {
        Sel::Edge { body, point, .. } => LinkSource::Edge { body: body.clone(), at: *point },
        Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { sketch: Some(sketch), id } => {
            LinkSource::SketchCurve { sketch: *sketch, curve: id.clone() }
        }
        _ => return None,
    };
    let mut source =
        LinkSource::FaceOffset { body: body.clone(), at: *point, from: Box::new(from), distance: 1.0, tolerance: None, flip: o.flip, side: None };
    // An edited curve keeps its side, as the command keeps it.
    if let Some(old) = o.link.as_ref().and_then(|link| st.sketch(app.session.active_sketch?)?.sketch.link(link)) {
        solidcraft_engine::doc::project::keep_offset_side(&old.source, &mut source);
    }
    Some(Ask::Offset(source))
}

fn answer(st: &ModelState, ask: &Ask) -> Option<Stand> {
    match ask {
        Ask::Offset(source) => {
            let (at, way) = solidcraft_engine::doc::project::face_offset_way(st, source).ok()?;
            Some(Stand { at, way, turn: None })
        }
        Ask::Strip(strip) => {
            let body = &st.body(&strip.body)?.body;
            let found = match &strip.by {
                StripBy::Extend(angle) => kernel::extension_frame(body, *strip.edges.first()?, *angle),
                StripBy::Ruled(how) => kernel::ruling_frame(body, &strip.edges, how),
            };
            found.ok().map(|f| Stand { at: f.at, way: f.way, turn: f.turn })
        }
    }
}

/// Where the window's handles stand, whatever its distance and angle are.
fn stand(app: &SolveApp, d: &Dialog) -> Option<Stand> {
    let st: Arc<ModelState> = crate::open_meshing::session_world(&app.session);
    let ask = ask(app, &st, d)?;
    let model = Arc::downgrade(&st);
    KEPT.with(|slot| {
        if let Some(kept) = slot.borrow().as_ref()
            && kept.model.ptr_eq(&model)
            && kept.ask == ask
        {
            return kept.stand;
        }
        let stand = answer(&st, &ask);
        *slot.borrow_mut() = Some(Kept { model, ask, stand });
        stand
    })
}

/// Where the window's arrow starts and the way its distance grows: none for a formula, which a pull
/// would replace, and where the extent is no distance.
pub(super) fn anchor(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Option<Vec3>)> {
    let stand = stand(app, d)?;
    let doc = &app.session.doc;
    let object = matches!(d.kind, Kind::Surface(Surf::Extend { to_object: true, .. }));
    let way = match stand.turn.filter(|_| angled(d)) {
        Some(turn) => pulled_params::value(doc, d, Field::Angle).map(|angle| turn.at(angle)),
        None => Some(stand.way),
    };
    Some((stand.at, way.filter(|_| !object && pulled_params::free(doc, d, Field::Distance))))
}

/// Whether the window shows the angle its strip leaves the edge at.
fn angled(d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Surface(k @ (Surf::Extend { .. } | Surf::Ruled { .. })) if k.clone().handle_angle().is_some())
}

/// Runs `drag` on a copy of the text of `field`, a number a handle writes, and puts what it wrote
/// in the window: as the number, or as the new value of the parameter the field names. While the
/// pull Esc took back is still held, nothing moves. Says what `drag` answers.
pub(super) fn set<T>(app: &SolveApp, d: &mut Dialog, field: Field, drag: impl FnOnce(&mut String) -> T) -> Option<T> {
    let before = pulled_params::text(d, field)?.to_owned();
    let name = pulled_params::parameter(&app.session.doc, d, field).map(str::to_owned);
    let mut now = before.clone();
    let out = drag(&mut now);
    if now != before && !d.drag_undo.rests() {
        pulled_params::pull(d, field, name.as_deref(), &now);
    }
    Some(out)
}

/// The handle `id` is held: Esc takes its pull back, and what it did goes back with Undo.
pub(super) fn held(ctx: &egui::Context, d: &mut Dialog, id: egui::Id) {
    if crate::motion::primary_dragging(ctx, id) {
        crate::tool_modifiers::set_manipulator_dragging(true);
        d.drag_undo.pulls();
    }
}

/// The handle that turns the strip of the window about its edge, on an arc past the distance's
/// arrow. Whether it is held.
pub(super) fn turn(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    half_height: f64,
    handles: &mut Vec<egui::Rect>,
) -> bool {
    if !angled(d) || !pulled_params::free(&app.session.doc, d, Field::Angle) {
        return false;
    }
    let Some(Stand { at, turn: Some(turn), .. }) = stand(app, d) else { return false };
    let Some(angle) = pulled_params::value(&app.session.doc, d, Field::Angle) else { return false };
    let px = 2.0 * half_height / f64::from(proj.rect.height().max(1.0));
    let object = matches!(d.kind, Kind::Surface(Surf::Extend { to_object: true, .. }));
    let distance = pulled_params::value(&app.session.doc, d, Field::Distance).filter(|_| !object);
    let radius = distance.map_or(NO_ARROW * px, |l| l.max(40.0 * px) + PAST_TIP * px);
    let limit = if matches!(d.kind, Kind::Surface(Surf::Extend { .. })) { kernel::LAW_ANGLE_LIMIT } else { std::f64::consts::TAU };
    let arc = |from: f64, to: f64| -> Vec<egui::Pos2> {
        (0..=48).filter_map(|i| proj.to_screen(at + turn.at(from + (to - from) * f64::from(i) / 48.0) * radius)).collect()
    };
    let ink = Tokens::get().manipulator;
    let reach = limit.min(std::f64::consts::PI);
    painter.add(egui::Shape::line(arc(-reach, reach), Stroke::new(1.0, ink.linear_multiply(0.35))));
    if let (Some(from), Some(zero)) = (proj.to_screen(at), proj.to_screen(at + turn.zero * radius)) {
        painter.extend(crate::ui_kit::dashed_line(&[from, zero], painter.clip_rect(), Stroke::new(1.0, ink.linear_multiply(0.5)), 5.0, 3.0));
    }
    painter.add(egui::Shape::line(arc(0.0, angle), Stroke::new(2.0, ink)));
    ring(app, ui, painter, proj, d, Field::Angle, (at, turn, radius), angle, (1.0, 0.0), (-limit, limit), "surface_turn", handles)
}

/// A turning handle on the circle of `radius` about `at` from `turn`'s start to its quarter, at
/// `boundary`, that sets `field` to the boundary times the first of `scale` plus the second, within
/// `range`. Whether it is held.
#[allow(clippy::too_many_arguments)]
pub(super) fn ring(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    field: Field,
    (at, turn, radius): (Vec3, StripTurn, f64),
    boundary: f64,
    scale: (f64, f64),
    range: (f64, f64),
    name: &str,
    handles: &mut Vec<egui::Rect>,
) -> bool {
    let Some(axis) = left_of(turn.quarter, turn.zero) else { return false };
    let steps = crate::dialogs_move::Increments::Automatic;
    let end = set(app, d, field, |value| {
        super::rotation_handle(ui, painter, proj, at, turn.zero, turn.quarter, axis, radius, boundary, scale.0, scale.1, range, name, steps, value)
    });
    let Some(end) = end.flatten() else { return false };
    handles.push(egui::Rect::from_center_size(end, vec2(20.0, 20.0)));
    let id = egui::Id::unique(("sc_rotator", name));
    held(ui.ctx(), d, id);
    crate::motion::primary_dragging(ui.ctx(), id)
}

/// Surface Extrude's taper handle, as Extrude's: beside the arrow, leaning the walls about the
/// profiles. `n` is the way the distance goes. Whether it is held.
#[allow(clippy::too_many_arguments)]
pub(super) fn taper(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    (base, n): (Vec3, Vec3),
    half_height: f64,
    handles: &mut Vec<egui::Rect>,
) -> bool {
    let Kind::Surface(k @ Surf::Extrude { distance, .. }) = &d.kind else { return false };
    let doc = &app.session.doc;
    if k.clone().handle_angle().is_none() || !pulled_params::free(doc, d, Field::Angle) {
        return false;
    }
    let length = crate::length_input::eval(doc, distance, solidcraft_engine::doc::expr::Kind::Length);
    let Some(l) = length.ok().filter(|l| l.is_finite() && l.abs() > 1e-9) else { return false };
    let Some(angle) = pulled_params::value(doc, d, Field::Angle) else { return false };
    let Some(radii) = taper_radii(app, d) else { return false };
    let right = app.cam.basis().0;
    let Some(e) = square_to([right.x, right.y, right.z], [n.x, n.y, n.z]).map(|[x, y, z]| Vec3::new(x, y, z)) else { return false };
    let px = 2.0 * half_height / f64::from(proj.rect.height().max(1.0));
    let limits = super::taper_limits(radii, l.abs());
    let grabbed =
        set(app, d, Field::Angle, |value| super::taper_handle(ui, painter, proj, base - e * (40.0 * px), n * l, -e, angle, limits, value, handles));
    held(ui.ctx(), d, egui::Id::unique("sc_taper"));
    grabbed.unwrap_or(false)
}

/// The radii the taper of the window's profiles and closed curves stops at. None where a curve does
/// not close: such walls take no taper.
fn taper_radii(app: &SolveApp, d: &Dialog) -> Option<(f64, f64)> {
    let of = crate::dialogs_surface::sheet_sources(app, &d.inputs.first()?.items)?;
    let st: Arc<ModelState> = crate::open_meshing::session_world(&app.session);
    let model = Arc::downgrade(&st);
    RADII.with(|slot| {
        if let Some(kept) = slot.borrow().as_ref()
            && kept.model.ptr_eq(&model)
            && kept.of == of
        {
            return kept.radii;
        }
        let regions = st.sketch(of.0).and_then(|ss| {
            let profiles = (!of.1.is_empty()).then(|| solidcraft_engine::doc::ProfileSel::Indices { indices: of.1.clone() });
            solidcraft_engine::doc::surface_extrude_taper_regions(ss, profiles.as_ref(), &of.2).ok()
        });
        let radii = regions.map(|regions| super::taper_radii(&regions.iter().collect::<Vec<_>>()));
        *slot.borrow_mut() = Some(KeptRadii { model, of, radii });
        radii
    })
}

/// Surface Revolve's handles, as Revolve's: the angle's at the end of the turn, and at its start
/// the other half of a symmetric one or the angle to the other side. `turn` is where the pick
/// stands and a quarter turn on, `other` the angle to the other side and `range` the whole turn's.
#[allow(clippy::too_many_arguments)]
pub(super) fn revolve(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    circle: (Vec3, StripTurn, f64),
    extent: &solidcraft_engine::doc::RevolveExtent,
    other: f64,
    range: (f64, f64),
    handles: &mut Vec<egui::Rect>,
) {
    let doc = &app.session.doc;
    let (free, other_free) = (pulled_params::free(doc, d, Field::Angle), pulled_params::free(doc, d, Field::Angle2));
    let two = pulled_params::text(d, Field::Angle2).is_some();
    let halves = !two && matches!(d.kind, Kind::Surface(Surf::Revolve { symmetric: true, .. }));
    let half = if halves { 2.0 } else { 1.0 };
    if free {
        let (end, range) = (extent.start + extent.sweep, (range.0 - other, range.1 - other));
        ring(app, ui, painter, proj, d, Field::Angle, circle, end, (half, 0.0), range, "revolve", handles);
    }
    if free && halves {
        ring(app, ui, painter, proj, d, Field::Angle, circle, extent.start, (-half, 0.0), range, "revolve2", handles);
    }
    if other_free {
        let first = extent.sweep - other;
        ring(app, ui, painter, proj, d, Field::Angle2, circle, extent.start, (-1.0, 0.0), (range.0 - first, range.1 - first), "revolve2", handles);
    }
}

/// How Surface Revolve's handles turn: the extent its angles give, about the axis the surface turns
/// about.
pub(super) fn revolve_extent(app: &SolveApp, d: &Dialog, axis: (Vec3, Vec3)) -> Option<solidcraft_engine::doc::RevolveExtent> {
    let Kind::Surface(Surf::Revolve { symmetric, .. }) = &d.kind else { return None };
    let picks = &d.inputs.first()?.items;
    let (sketch, profiles, curves) = crate::dialogs_surface::sheet_sources(app, picks)?;
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(sketch)?;
    // The handles stand on the first pick, so they turn as it does.
    let profile = profiles.first().filter(|_| matches!(picks.first(), Some(Sel::Profile { .. })));
    let profile = profile.map(|index| solidcraft_engine::doc::ProfileSel::Indices { indices: vec![*index] });
    let curves = if profile.is_some() { &[][..] } else { &curves[..] };
    let doc = &app.session.doc;
    let angle = pulled_params::value(doc, d, Field::Angle)?;
    let other = match pulled_params::text(d, Field::Angle2) {
        Some(_) => Some(pulled_params::value(doc, d, Field::Angle2)?),
        None => None,
    };
    solidcraft_engine::doc::surface_revolve_extent_for_handle(ss, profile.as_ref(), curves, axis, (angle, other), *symmetric).ok()
}
