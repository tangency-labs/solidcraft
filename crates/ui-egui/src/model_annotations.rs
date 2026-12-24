//! Model annotations in the view (RFC 0025, S1b): the datum features and feature control frames of
//! each shown annotation plane, drawn on the model with the drawing's own GD&T strokes (#7362's
//! geometry, as a drawing sheet draws them), at a constant size on screen, so they read at any zoom.
//!
//! - A frame's corner and a datum's box stand at their place on their plane; the box faces the
//!   screen. A leader runs to what they control and says what that is (§5.3): a dot on a face, an
//!   arrowhead on an edge or on a face seen edge-on, a datum's filled triangle with its base on the
//!   face or edge. A datum on a size dimension has its triangle on the dimension line, as on a sheet
//!   (#31806); a frame on one points at the feature the dimension sizes (a hole's centre).
//! - A leader on a face ends at the point of it nearest the picked one, so it stays on the face when
//!   a change moves it, makes it smaller or cuts a hole there.
//! - An annotation whose leader ends behind the model is drawn dimmed. That is looked up once for a
//!   view at rest; while the view turns, each stays as it was.
//! - A lost reference is drawn at its last good place in the warning colour, with a ✕ (D26: shape,
//!   never colour alone), and is never moved to other geometry.
//! - A plane that can't be worked out any more (its construction plane was deleted) stays where it
//!   was last found, its annotations lost; nothing vanishes. A frame on a size dimension is lost
//!   with what the dimension measures.
//! - A hidden plane draws nothing, but the Browser still marks what on it is lost. Annotations stay
//!   out of the way while a sketch is edited, as notes do.
//!
//! Where everything stands is worked out when the design or the model changes, not every frame.

use cad_geom::det::DetMath;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use cad_values::{Seg2, Vec2, Vec3};
use egui::{Pos2, Rect, Stroke, pos2, vec2};
use solidcraft_engine::doc::annotations::{AnnotationPlane, ModelControls, PlaneSource};
use solidcraft_engine::doc::drawing::dimension::Status;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::drawing_scene;
use solidcraft_engine::drawing_scene::gdt::{LEADER_MM, TRIANGLE_MM};
use solidcraft_engine::geom::gdt::{self, Style};
use solidcraft_engine::geom::paper::Item;
use solidcraft_engine::geom::paper::annotate::{DOT_PER_LINE_WIDTH, EndStyle};
use solidcraft_engine::geom::prelude::*;
use solidcraft_feature_drawing::gdt_leader::{datum_box_point, datum_triangle, foot_on_dimension};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// The smallest height of an annotation's text on screen, points: a little over the UI's body text,
/// so a frame reads at a glance in a small window. Points follow the UI scale.
const TEXT_MIN_PT: f32 = 16.0;
/// The height of an annotation's text as a share of the view's height (at UI scale 1): in a big
/// window or on a big screen the frames grow with the view, so they read as well as in a small one
/// instead of shrinking to a speck beside the model.
const TEXT_VIEW_SHARE: f32 = 0.025;
/// The text height the paper layout is made at ([`drawing_scene::gdt::TEXT_HEIGHT_MM`]), as f32.
const LAYOUT_TEXT_MM: f32 = drawing_scene::gdt::TEXT_HEIGHT_MM as f32;
/// Screen points per paper mm at the smallest size: leaders, arrowheads and marks are drawn at
/// their sizes in points times `scale / BASE_PIXELS_PER_MM`.
const BASE_PIXELS_PER_MM: f32 = TEXT_MIN_PT / LAYOUT_TEXT_MM;

/// Screen points per millimetre of an annotation's paper drawing in a view tile of `view` (points)
/// at UI scale `ui_scale`: the size is on screen, never in model space, so a frame reads the same
/// on a 10 mm part and a 2 m one, at any zoom. The text is [`TEXT_MIN_PT`] high, or
/// [`TEXT_VIEW_SHARE`] of the view's height times the UI scale when that is more.
pub(crate) fn pixels_per_mm(view: Rect, ui_scale: f32) -> f32 {
    let ui_scale = if ui_scale.is_finite() { ui_scale.clamp(0.25, 8.0) } else { 1.0 };
    let height = if view.height().is_finite() { view.height().max(0.0) } else { 0.0 };
    (height * TEXT_VIEW_SHARE * ui_scale).clamp(TEXT_MIN_PT, TEXT_MIN_PT * 16.0) / LAYOUT_TEXT_MM
}

/// [`pixels_per_mm`] for the view `proj` draws in, at the app's UI scale.
pub(crate) fn view_pixels_per_mm(app: &SolveApp, proj: &Proj) -> f32 {
    pixels_per_mm(proj.rect, app.preferences.ui_scale)
}

/// What an annotation is, for its leader's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Frame,
    Datum,
}

/// What an annotation's leader ends on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum End {
    /// A face, at `at`, with its normal there when it is known, and which face it is (its body's name
    /// and its index there) when the model has it.
    Face { at: Vec3, normal: Option<Vec3>, on: Option<(String, usize)> },
    /// An edge.
    Edge(Vec3),
    /// The feature a frame's size dimension measures.
    Measured(Vec3),
    /// The line of dimension `constraint` of annotation plane `plane`, where the view draws it: a
    /// datum's on a size dimension.
    Dimension { plane: u64, constraint: String },
}

/// The sign a leader ends with (RFC 0025, §5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sign {
    Dot,
    Arrow,
    /// A datum's: its base across the leader, its tip towards the box.
    Triangle,
}

/// One annotation as the view draws it.
#[derive(Clone)]
pub(crate) struct Placed {
    pub(crate) id: u64,
    pub(crate) kind: Kind,
    layout: gdt::Layout,
    /// Its place on its plane, in the design's frame: a frame's lower-left corner, a datum box's
    /// lower middle.
    at: Vec3,
    /// What its leader ends on, when it has one.
    end: Option<End>,
    /// Its reference is lost (or its plane is).
    pub(crate) lost: bool,
    /// The component its plane belongs to: the component's Annotations folder eye hides it.
    component: u64,
    /// Drawn: its plane is shown and has a place (now, or when it was last found).
    shown: bool,
    /// Its plane, for the edge-on fade.
    plane: cad_values::Plane,
}

/// One annotation plane as it was last worked out.
pub(crate) struct PlaneView {
    pub(crate) id: u64,
    /// Its plane: where it is now, or, when that can't be worked out (its construction plane was
    /// deleted), where it was last found. None: never found since the app started.
    plane: Option<cad_values::Plane>,
    /// The plane itself is lost.
    pub(crate) lost: bool,
    /// Its sketch with the links found again on the model as it is now, and its lost dimensions.
    now: Option<Arc<solidcraft_engine::AnnotationPlaneNow>>,
}

/// Every annotation and plane, worked out for one design and model state.
struct Worked {
    /// Every annotation, hidden or not: the Browser marks what is lost whatever is shown.
    all: Arc<Vec<Placed>>,
    /// The ones drawn.
    shown: Arc<Vec<Placed>>,
    planes: Arc<Vec<PlaneView>>,
}

thread_local! {
    /// The annotations as last worked out, for the design and model state they were worked out
    /// from (by identity, held weakly so that no other takes their place in memory).
    static WORKED: RefCell<Option<(Weak<Document>, Weak<ModelState>, Arc<Worked>)>> = const { RefCell::new(None) };
    /// Where each frame and datum box was drawn last, per view tile (tile, id, box), for the
    /// right-click menu, which has a screen point but no projection.
    static DRAWN: RefCell<Vec<(Rect, u64, Rect)>> = const { RefCell::new(Vec::new()) };
    /// The annotation planes' dimensions as each view tile drew them last, for the datums on them.
    static DIMENSION_LINES: RefCell<Vec<DimensionLines>> = const { RefCell::new(Vec::new()) };
    /// Each plane's plane when it was last found: a plane that can't be worked out any more stays
    /// there, lost, instead of vanishing with its annotations.
    /// Keyed by the session (one open design, whatever edits replace its document) and plane id:
    /// plane ids repeat from one design to the next.
    static LAST_PLANE: RefCell<std::collections::HashMap<(u64, u64), cad_values::Plane>> =
        RefCell::new(std::collections::HashMap::new());
}

/// The dimension lines of dimension `constraint` of annotation plane `plane` in view tile `tile`, on
/// screen: without its extension lines.
struct DimensionLines {
    tile: Rect,
    plane: u64,
    constraint: String,
    lines: Vec<Vec<Vec2>>,
}

/// Every annotation and plane, worked out again only when the design or the model changed.
fn worked(app: &SolveApp) -> Arc<Worked> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let key = (Arc::downgrade(doc), Arc::downgrade(&state));
    if let Some(hit) = WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1)).map(|(_, _, w)| w.clone())) {
        return hit;
    }
    let vals = if doc.annotations.planes.is_empty() { Default::default() } else { doc.evaluation_values() };
    let mut all = Vec::new();
    let mut planes = Vec::new();
    for plane in &doc.annotations.planes {
        // A face's plane is kept as found on the model; a plane on a construction plane or a view
        // is in its component's frame.
        let found = doc.annotation_plane_frame(&vals, &state, plane).ok().map(|f| match plane.on {
            PlaneSource::Face { .. } => f,
            PlaneSource::Plane { .. } => placed_frame(app, plane.component, f),
        });
        if let Some(frame) = &found {
            LAST_PLANE.with(|c| c.borrow_mut().insert((app.session.uid, plane.id), *frame));
        }
        let frame = found.or_else(|| LAST_PLANE.with(|c| c.borrow().get(&(app.session.uid, plane.id)).copied()));
        let plane_lost = found.is_none() || !matches!(doc.annotation_plane_status(&app.session.model, plane), Status::Ok);
        // The links are found again only on a plane that has some.
        let now = (!plane.sketch.links.is_empty()).then(|| Arc::new(solidcraft_engine::annotation_plane_now(&app.session, plane)));
        let sketch = now.as_ref().map_or(&plane.sketch, |n| &n.sketch);
        let standard = doc.annotations.standard_in_use(plane.component, &doc.units);
        let plane_component = plane.component;
        let to_world = |p: Vec2| frame.map_or(Vec3::new(p.x, p.y, 0.0), |f| f.to_world(p));
        let mut add = |id: u64, kind: Kind, layout: gdt::Result<gdt::Layout>, at: [f64; 2], controls: &ModelControls| {
            let Ok(layout) = layout else { return };
            let (status, end) = doc.resolve_model_controls(&app.session.model, plane, controls);
            let dimension_lost = matches!(controls, ModelControls::Dimension { constraint } if now.as_ref().is_some_and(|n| n.is_lost(constraint)));
            let lost = plane_lost || dimension_lost || !matches!(status, Status::Ok);
            let end = match (controls, kind) {
                (ModelControls::Dimension { constraint }, Kind::Datum) => Some(End::Dimension { plane: plane.id, constraint: constraint.clone() }),
                // A frame on a size dimension points at the feature it sizes: the centre of the
                // projected circle (a hole's axis), or the dimension's first point, where the model
                // has it now.
                (ModelControls::Dimension { constraint }, Kind::Frame) => sketch
                    .constraints
                    .iter()
                    .find(|c| c.id == *constraint)
                    .and_then(|c| sketch.constraint_points(&c.kind).first().and_then(|i| sketch.point(*i)))
                    .map(|p| End::Measured(to_world(p))),
                (ModelControls::Face { face, .. }, _) => {
                    end.map(|end| End::Face { at: end.at, normal: end.normal, on: end.face.map(|index| (face.body.clone(), index)) })
                }
                (ModelControls::Edge { .. }, _) => end.map(|end| End::Edge(end.at)),
            };
            let shown = !plane.hidden && frame.is_some();
            let at = to_world(Vec2::new(at[0], at[1]));
            let plane = frame.unwrap_or(cad_values::Plane::XY);
            all.push(Placed { id, kind, layout, at, end, lost, component: plane_component, shown, plane });
        };
        for datum in &plane.datums {
            let identifier = gdt::DatumIdentifier { standard, letters: datum.letters.clone() };
            add(datum.id, Kind::Datum, identifier.layout(Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM }), datum.at, &datum.controls);
        }
        for f in &plane.frames {
            add(f.id, Kind::Frame, drawing_scene::gdt::frame_items(&f.frame(standard)), f.at, &f.controls);
        }
        planes.push(PlaneView { id: plane.id, plane: frame, lost: plane_lost, now });
    }
    let shown = Arc::new(all.iter().filter(|p| p.shown).cloned().collect());
    let worked = Arc::new(Worked { all: Arc::new(all), shown, planes: Arc::new(planes) });
    WORKED.with(|c| *c.borrow_mut() = Some((key.0, key.1, worked.clone())));
    worked
}

/// Plane `f` of an annotation plane of `component` on a construction plane or a view, which is in
/// that component's own frame (its dimensions are projected there, as a sketch of the component's
/// is), placed where the component stands in the design (#33815): the frame the projection reads
/// ([`crate::dialogs::feature_frame`]), as [`crate::canvas::profile_plane`] places a sketch.
pub(crate) fn placed_frame(app: &SolveApp, component: u64, f: cad_values::Plane) -> cad_values::Plane {
    if component == 0 {
        return f;
    }
    solidcraft_engine::doc::map_plane(&crate::dialogs::feature_frame(&app.session, component), &f).unwrap_or(f)
}

/// Every shown annotation, worked out again only when the design or the model changed.
pub(crate) fn placed(app: &SolveApp) -> Arc<Vec<Placed>> {
    if app.session.doc.annotations.planes.is_empty() {
        return Arc::new(Vec::new());
    }
    worked(app).shown.clone()
}

/// Keeps the dimension `lines` of dimension `constraint` of annotation plane `plane` (its sketch
/// coordinates, `to` the screen) as view tile `tile` draws them, for the datum features on it.
pub(crate) fn keep_dimension_lines(tile: Rect, plane: u64, constraint: &str, lines: &[Vec<Vec2>], to: impl Fn(Vec2) -> Option<Pos2>) {
    let on_screen = |line: &Vec<Vec2>| line.iter().filter_map(|p| to(*p)).map(|p| Vec2::new(p.x.into(), p.y.into())).collect();
    let lines = lines.iter().map(on_screen).collect();
    DIMENSION_LINES.with(|d| d.borrow_mut().push(DimensionLines { tile, plane, constraint: constraint.to_owned(), lines }));
}

/// Where the leader of an annotation of `kind`, with its box at `rect` in `painter`'s view tile, ends
/// on screen, and with what. None behind the camera, and on a dimension the tile doesn't draw.
pub(crate) fn drawn_end(painter: &egui::Painter, proj: &Proj, kind: Kind, end: &End, rect: Rect) -> Option<(Pos2, Sign)> {
    let at = match end {
        End::Face { at, .. } | End::Edge(at) | End::Measured(at) => proj.to_screen(*at)?,
        End::Dimension { plane, constraint } => {
            let (tile, box_centre) = (painter.clip_rect(), rect.center());
            let foot = DIMENSION_LINES.with(|d| {
                let drawn = d.borrow();
                let drawn = drawn.iter().find(|d| d.tile == tile && d.plane == *plane && d.constraint == *constraint)?;
                foot_on_dimension(&drawn.lines, Vec2::new(box_centre.x.into(), box_centre.y.into()))
            })?;
            pos2(foot.x as f32, foot.y as f32)
        }
    };
    let sign = match (kind, end) {
        (Kind::Datum, _) => Sign::Triangle,
        (Kind::Frame, End::Face { normal, .. }) if !normal.is_some_and(|n| off_edge_on(proj, n).is_some_and(|off| off < EDGE_ON_DEG)) => Sign::Dot,
        (Kind::Frame, _) => Sign::Arrow,
    };
    Some((at, sign))
}

/// Where `p`'s box stands on screen, when its place is in front of the camera.
pub(crate) fn screen_rect(app: &SolveApp, p: &Placed, proj: &Proj) -> Option<Rect> {
    Some(box_rect(p.kind, proj.to_screen(p.at)?, p.layout.size_mm, view_pixels_per_mm(app, proj)))
}

/// The annotations whose leader ends behind the model, as a view tile last looked them up.
pub(crate) struct HiddenEnds {
    /// What it was looked up for: these annotations, the world the view drew, and
    /// [`crate::viewport::body_cover_key`].
    placed: Arc<Vec<Placed>>,
    world: Arc<ModelState>,
    key: u64,
    hidden: Arc<BTreeSet<u64>>,
}

/// The annotations of `placed` whose leader ends behind the model: on a face or an edge a body is in
/// front of. Looked up again only when the view, the model or what is shown changed, and not while
/// the view is `navigating`, so turning it casts no rays; it is looked up when the view rests.
fn hidden_ends(app: &SolveApp, ctx: &egui::Context, proj: &Proj, placed: &Arc<Vec<Placed>>, navigating: bool) -> Arc<BTreeSet<u64>> {
    let world = crate::open_meshing::shown_world(app);
    let key = crate::viewport::body_cover_key(app, proj);
    if let Ok(last) = app.viewport.leader_ends.lock()
        && let Some(last) = last.as_ref().filter(|last| Arc::ptr_eq(&last.placed, placed) && Arc::ptr_eq(&last.world, &world))
        && (navigating || last.key == key)
    {
        return last.hidden.clone();
    }
    if navigating {
        return Arc::default();
    }
    #[cfg(test)]
    app.viewport.leader_end_evals.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // Half a datum triangle's height: about what every sign reaches round the point it ends on.
    let reach = (TRIANGLE_MM / 2.0) as f32 * view_pixels_per_mm(app, proj);
    let mut known = true;
    let mut hidden = BTreeSet::new();
    for p in placed.iter() {
        let (at, on) = match &p.end {
            Some(End::Face { at, on, .. }) => (*at, on.as_ref().map(|(body, face)| (body.as_str(), *face))),
            Some(End::Edge(at)) => (*at, None),
            _ => continue,
        };
        match crate::viewport::sign_covered(app, proj, at, reach, on, Some(ctx)) {
            Some(true) => {
                hidden.insert(p.id);
            }
            Some(false) => {}
            // Not known while a large body is still being indexed: shown until it is.
            None => known = false,
        }
    }
    let hidden = Arc::new(hidden);
    if known && let Ok(mut last) = app.viewport.leader_ends.lock() {
        *last = Some(HiddenEnds { placed: placed.clone(), world, key, hidden: hidden.clone() });
    }
    hidden
}

/// Draws the shown annotations over the model. `navigating`: the view is being turned or moved.
pub(crate) fn draw(app: &SolveApp, painter: &egui::Painter, proj: &Proj, navigating: bool) {
    if app.session.doc.annotations.planes.is_empty() || crate::sketch_view::active_sketch(app).is_some() {
        return;
    }
    let t = Tokens::get();
    // This tile's boxes replace what it drew before; the other tiles keep theirs.
    let tile = painter.clip_rect();
    DRAWN.with(|d| d.borrow_mut().retain(|(other, ..)| !other.intersects(tile)));
    let hidden = hidden_ends(app, painter.ctx(), proj, &placed(app), navigating);
    // The one the GD&T tool edits gives way to the tool's own preview.
    let editing = crate::model_gdt::editing(app);
    let scale = view_pixels_per_mm(app, proj);
    let grow = scale / BASE_PIXELS_PER_MM;
    for p in placed(app).iter().filter(|p| shown_kind(app, p) && Some(p.id) != editing) {
        let fade = edge_on_fade(proj, &p.plane);
        if fade <= 0.0 {
            continue;
        }
        let Some(rect) = screen_rect(app, p, proj) else { continue };
        let fade = if hidden.contains(&p.id) { fade * HIDDEN_FADE } else { fade };
        let ink = if p.lost { t.warning } else { t.text }.gamma_multiply(fade);
        DRAWN.with(|d| d.borrow_mut().push((tile, p.id, rect.expand(pad(scale)).intersect(tile))));
        crate::scenario::publish_target(&format!("annotation:{}", p.id), rect);
        let end = p.end.as_ref().and_then(|end| drawn_end(painter, proj, p.kind, end, rect));
        paint_box(painter, rect, end, &p.layout, ink, fade, scale);
        if p.lost {
            // ✕ by the box's top-right corner: a lost reference, kept where it was last found.
            let c = rect.right_top() + vec2(8.0, -2.0) * grow;
            let r = 4.0 * grow;
            let stroke = Stroke::new(1.8 * grow.sqrt(), ink);
            painter.line_segment([c + vec2(-r, -r), c + vec2(r, r)], stroke);
            painter.line_segment([c + vec2(-r, r), c + vec2(r, -r)], stroke);
        }
    }
}

/// One frame or datum box at `rect` on screen, with its leader to `end`, in `ink` on the panel
/// colour faded by `fade`, at `scale` points per paper mm: as the view draws a placed one, and the
/// GD&T tool its preview.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_box(
    painter: &egui::Painter,
    rect: Rect,
    end: Option<(Pos2, Sign)>,
    layout: &gdt::Layout,
    ink: egui::Color32,
    fade: f32,
    scale: f32,
) {
    if let Some((end, sign)) = end {
        leader(painter, rect, end, sign, ink, scale);
    }
    painter.rect_filled(rect.expand(pad(scale)), 2.0, Tokens::get().panel.gamma_multiply(fade));
    crate::drawing_workspace::gdt::paint_layout(painter, rect, layout, ink);
}

/// The panel margin around a box at `scale` points per paper mm, which also counts as the box
/// for picking: 3 points at the smallest size.
fn pad(scale: f32) -> f32 {
    3.0 * scale / BASE_PIXELS_PER_MM
}

/// Where a box of `size_mm` (paper) stands on screen with its place at `at` (screen), at `scale`
/// points per paper mm ([`pixels_per_mm`]): a frame's lower-left corner, a datum box's lower middle.
pub(crate) fn box_rect(kind: Kind, at: Pos2, size_mm: Vec2, scale: f32) -> Rect {
    let size = vec2(size_mm.x as f32, size_mm.y as f32) * scale;
    let min = match kind {
        Kind::Frame => pos2(at.x, at.y - size.y),
        Kind::Datum => pos2(at.x - size.x / 2.0, at.y - size.y),
    };
    Rect::from_min_size(min, size)
}

/// The annotation plane `id` where the view last worked it out: where it is now, or where it was
/// last found.
pub(crate) fn plane_of(app: &SolveApp, id: u64) -> Option<cad_values::Plane> {
    worked(app).planes.iter().find(|p| p.id == id).and_then(|p| p.plane)
}

/// Placed frame or datum `id`'s plane as it lies now, and its place on it (mm on the plane): where
/// a drag moves it from.
pub(crate) fn place_of(app: &SolveApp, id: u64) -> Option<(cad_values::Plane, [f64; 2])> {
    let (plane, at) = app.session.doc.annotations.planes.iter().find_map(|p| {
        let frame = p.frames.iter().find(|f| f.id == id).map(|f| f.at);
        frame.or_else(|| p.datums.iter().find(|d| d.id == id).map(|d| d.at)).map(|at| (p.id, at))
    })?;
    Some((plane_of(app, plane)?, at))
}

/// What placed frame or datum `id`'s leader ends on now, when it has one.
pub(crate) fn end_of(app: &SolveApp, id: u64) -> Option<End> {
    worked(app).all.iter().find(|p| p.id == id).and_then(|p| p.end.clone())
}

/// The frame or datum whose box was drawn last under `at` (screen), the top one where boxes
/// overlap: what a right-click there is about.
pub(crate) fn drawn_at(at: Pos2) -> Option<u64> {
    DRAWN.with(|d| d.borrow().iter().rev().find(|(tile, _, rect)| tile.contains(at) && rect.contains(at)).map(|(_, id, _)| *id))
}

/// Where frame or datum `id`'s box was drawn last (screen), in any tile.
#[cfg(test)]
pub(crate) fn drawn_rect(id: u64) -> Option<Rect> {
    DRAWN.with(|d| d.borrow().iter().find(|(_, drawn, _)| *drawn == id).map(|(_, _, rect)| *rect))
}

/// The frame or datum whose box is drawn under `at` (screen), the top one where boxes overlap.
pub(crate) fn hit(app: &SolveApp, proj: &Proj, at: Pos2) -> Option<(u64, Kind)> {
    if app.session.doc.annotations.planes.is_empty() || crate::sketch_view::active_sketch(app).is_some() {
        return None;
    }
    let margin = pad(view_pixels_per_mm(app, proj));
    placed(app)
        .iter()
        .rev()
        .filter(|p| shown_kind(app, p) && edge_on_fade(proj, &p.plane) > 0.0)
        .find(|p| screen_rect(app, p, proj).is_some_and(|r| r.expand(margin).contains(at)))
        .map(|p| (p.id, p.kind))
}

/// How much of an annotation plane shows as the view turns it edge-on (RFC 0025, §5.3): all of it
/// from 25° off edge-on, fading to nothing within 10° of edge-on, where what lies in the plane can't
/// be read. A plane seen square on, from either side, shows fully.
pub(crate) fn edge_on_fade(proj: &Proj, plane: &cad_values::Plane) -> f32 {
    let Some(off) = off_edge_on(proj, plane.normal()) else { return 1.0 };
    ((off - FADE_GONE_DEG) / (FADE_FULL_DEG - FADE_GONE_DEG)).clamp(0.0, 1.0) as f32
}

/// The angle the view is off seeing a face with normal `normal` edge-on, in degrees: 0 edge-on, 90
/// square on, from either side.
fn off_edge_on(proj: &Proj, normal: Vec3) -> Option<f64> {
    let cos = solidcraft_kernel::direction_cosine(proj.cam.back().into(), normal.into())?;
    Some(cos.abs().min(1.0).det_asin().to_degrees())
}

/// How much of an annotation shows whose leader ends behind the model: as much as of a highlighted
/// edge the model hides.
const HIDDEN_FADE: f32 = 0.45;
/// Within this angle of edge-on, a plane's annotations are gone.
const FADE_GONE_DEG: f64 = 10.0;
/// From this angle off edge-on, they show fully.
const FADE_FULL_DEG: f64 = 25.0;
/// Within this angle of edge-on, a face is seen as a line, and a frame's leader ends on it with an
/// arrowhead: a view square to the part, whatever a turned camera's angles are rounded to.
const EDGE_ON_DEG: f64 = 1.0;

/// A frame's arrowhead: 10 points long at the smallest size, 6 wide.
const ARROW_MM: f64 = 10.0 / BASE_PIXELS_PER_MM as f64;
/// Its sides' angle, 2·atan(3/10).
const ARROW_ANGLE: f64 = 0.582_913_588_955_734_2;

/// A leader from the box at `rect` to `end`, finished with `sign`, at `scale` points per paper mm.
fn leader(painter: &egui::Painter, rect: Rect, end: Pos2, sign: Sign, ink: egui::Color32, scale: f32) {
    let stroke = Stroke::new(1.2 * (scale / BASE_PIXELS_PER_MM).sqrt(), ink);
    // A curve within a fifth of a point of its place.
    let points = |path: &[Seg2]| -> Vec<Pos2> {
        crate::weld_symbol_paint::points(path, 0.2 / f64::from(scale)).into_iter().map(|p| end + p.to_vec2() * scale).collect()
    };
    for item in leader_items(rect, end, sign, scale) {
        match item {
            Item::Stroke { path, .. } => painter.add(egui::Shape::line(points(&path), stroke)),
            Item::Fill { region } => painter.add(egui::Shape::convex_polygon(points(&region.outer.segs), ink, Stroke::NONE)),
            _ => continue,
        };
    }
}

/// The leader's line and its sign as a drawing sheet draws them ([`datum_triangle`],
/// [`EndStyle::terminator`]), in paper millimetres from `end`, y up. Nothing when the box stands on
/// `end`; a datum's triangle stays while there is any room for it.
fn leader_items(rect: Rect, end: Pos2, sign: Sign, scale: f32) -> Vec<Item> {
    if !(rect.is_finite() && end.is_finite() && scale > 0.0) {
        return Vec::new();
    }
    let paper = |p: Pos2| {
        let from_end = (p - end) / scale;
        Vec2::new(from_end.x.into(), -f64::from(from_end.y))
    };
    if sign == Sign::Triangle {
        // The panel round the box is drawn over the leader: the triangle's tip stays outside it.
        let panel = rect.expand(pad(scale));
        if panel.contains(end) {
            return Vec::new();
        }
        let from = datum_box_point(paper(panel.left_bottom()), paper(panel.right_top()), Vec2::ZERO, paper(leader_start(panel, end)), TRIANGLE_MM);
        return datum_triangle(Vec2::ZERO, from, TRIANGLE_MM, LEADER_MM).unwrap_or_default();
    }
    if rect.expand(4.0 * scale / BASE_PIXELS_PER_MM).contains(end) {
        return Vec::new();
    }
    let from = paper(leader_start(rect, end));
    let style = if sign == Sign::Dot { EndStyle::Dot } else { EndStyle::FilledArrow };
    let Ok((marks, stop)) = style.terminator(ARROW_MM, ARROW_ANGLE, DOT_PER_LINE_WIDTH * LEADER_MM).place(Vec2::ZERO, from, LEADER_MM) else {
        return Vec::new();
    };
    let mut items = vec![Item::Stroke { path: vec![Seg2::Line { a: from, b: stop }], closed: false, width_mm: LEADER_MM, pattern: None }];
    items.extend(marks);
    items
}

/// Where a leader to `end` leaves the box at `rect`: the middle of its left or right side when `end`
/// is beside it, else its upper or lower side.
fn leader_start(rect: Rect, end: Pos2) -> Pos2 {
    let start = pos2(
        end.x.clamp(rect.left(), rect.right()),
        if end.y > rect.bottom() {
            rect.bottom()
        } else if end.y < rect.top() {
            rect.top()
        } else {
            rect.center().y
        },
    );
    let start = if end.x > rect.right() && end.y >= rect.top() && end.y <= rect.bottom() { pos2(rect.right(), rect.center().y) } else { start };
    if end.x < rect.left() && end.y >= rect.top() && end.y <= rect.bottom() { pos2(rect.left(), rect.center().y) } else { start }
}

/// The Browser key of component `component`'s Annotations folder.
pub(crate) fn folder_key(component: u64) -> String {
    format!("c{component}/annotations")
}

/// The type filter's kinds (RFC 0025, §5.2): the folder's menu shows or hides each kind on its own.
pub(crate) const DIMENSIONS: &str = "dimensions";
pub(crate) const FRAMES: &str = "frames";
pub(crate) const DATUMS: &str = "datums";
pub(crate) const NOTES: &str = "notes";

/// Whether the view draws note `note` (not hidden itself): its component's Annotations folder and
/// Notes eye show it, and the annotation plane it lies on, when it has one, is shown.
pub(crate) fn note_shown(app: &SolveApp, note: &solidcraft_engine::doc::Note) -> bool {
    let c = note.component;
    !app.session.folder_hidden(&folder_key(c))
        && !app.session.folder_hidden(&kind_key(c, NOTES))
        && note.plane.and_then(|id| app.session.doc.annotations.plane(id)).is_none_or(|plane| !plane.hidden)
}

/// The notes of component `component` on plane `plane` (None: on no plane of the component's,
/// which a note whose plane is gone is), as the Browser lists them: id, label, hidden.
fn notes_on(app: &SolveApp, component: u64, plane: Option<u64>) -> Vec<(ObjectId, String, bool)> {
    let annotations = &app.session.doc.annotations;
    let on = |n: &solidcraft_engine::doc::Note| n.plane.filter(|id| annotations.plane(*id).is_some_and(|p| p.component == component));
    app.session.doc.notes.iter().filter(|n| n.component == component && on(n) == plane).map(|n| (n.id, note_label(&n.text), n.hidden)).collect()
}

/// The key the type filter hides kind `kind` of component `component`'s annotations by.
pub(crate) fn kind_key(component: u64, kind: &str) -> String {
    format!("c{component}/annotations/{kind}")
}

/// Whether `p` is drawn: neither its component's Annotations folder nor its kind is hidden.
fn shown_kind(app: &SolveApp, p: &Placed) -> bool {
    let kind = match p.kind {
        Kind::Frame => FRAMES,
        Kind::Datum => DATUMS,
    };
    !app.session.folder_hidden(&folder_key(p.component)) && !app.session.folder_hidden(&kind_key(p.component, kind))
}

/// The Annotations folder's menu: show or hide each kind of annotation (dimensions, frames, datums),
/// one `browser.visibility` step each; then Show/Hide for the whole folder.
pub(crate) fn folder_items(app: &SolveApp, component: u64) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    let mut items: Vec<Item> = [
        (DIMENSIONS, tr!("ui.annotations_show_dimensions"), tr!("ui.annotations_hide_dimensions")),
        (FRAMES, tr!("ui.annotations_show_frames"), tr!("ui.annotations_hide_frames")),
        (DATUMS, tr!("ui.annotations_show_datums"), tr!("ui.annotations_hide_datums")),
        (NOTES, tr!("ui.annotations_show_notes"), tr!("ui.annotations_hide_notes")),
        (crate::model_weld_symbols::WELDS, tr!("ui.annotations_show_welds"), tr!("ui.annotations_hide_welds")),
    ]
    .into_iter()
    .map(|(kind, show, hide)| {
        let key = kind_key(component, kind);
        let hidden = app.session.folder_hidden(&key);
        Item::action("browser.visibility", if hidden { show } else { hide }, "eye")
            .with(serde_json::json!({"tree_folders": [key], "visible": hidden}))
    })
    .collect();
    items.push(Item::sep());
    items.push(Item::action("ui.folderVisible", "Show/Hide", "eye").key("V").with(serde_json::json!({"key": folder_key(component)})));
    items
}

/// The Annotations folder of component `component` in the Browser, beside its Joints (RFC 0025,
/// §5.2): shown only when the component has an annotation plane. Each plane is a row with its eye;
/// under it, its datum features and feature control frames, each marked when what it references is
/// lost. The folder's eye hides them all.
/// A right-click on the folder's row asks for its menu (the type filter), and one on a plane,
/// frame, datum or note row for that one's menu (#29110): where, and for what.
pub(crate) fn browser_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    component: u64,
    depth: usize,
    acts: &mut crate::browser::Actions,
) -> Option<(Pos2, crate::context_menu::Target)> {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    let planes: Vec<AnnotationPlane> = app.session.doc.annotations.planes.iter().filter(|p| p.component == component).cloned().collect();
    // Each note sits in its component's folder: under the plane it lies on, else in Notes.
    let notes = notes_on(app, component, None);
    // Weld symbols are the root's: welds belong to the design.
    let welds = if component == 0 { crate::model_weld_symbols::worked(app) } else { std::sync::Arc::default() };
    if (planes.is_empty() && notes.is_empty() && welds.is_empty()) || app.tree.search.on() {
        return None;
    }
    let key = folder_key(component);
    let start_open = crate::browser::rows_start_open(app);
    let open = is_open(app, &key, start_open);
    let folder_shown = !app.session.folder_hidden(&key);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(folder_shown), icon: "folder", label: "Annotations", dim: !folder_shown, ..Default::default() },
    );
    let mut menu =
        r.secondary.map(|p| (p, crate::context_menu::Target::Folder { component, folder: "annotations".into(), scope: format!("c{component}") }));
    if r.eye {
        crate::browser::toggle_folder(app, &key);
    } else if r.fold || r.clicked {
        toggle(app, &key, start_open);
    }
    if !open {
        return menu;
    }
    // Marks come from every annotation, shown or not: a hidden plane's lost frame still reads lost.
    let worked = worked(app);
    let lost = |id: u64| worked.all.iter().any(|p| p.id == id && p.lost);
    let plane_lost = |id: u64| worked.planes.iter().any(|p| p.id == id && p.lost);
    let standard = app.session.doc.annotations.standard_in_use(component, &app.session.doc.units);
    for plane in planes {
        let plane_key = format!("annotation_plane:{}", plane.id);
        let plane_open = is_open(app, &plane_key, true);
        let plane_notes = notes_on(app, component, Some(plane.id));
        let has_children = !plane.datums.is_empty() || !plane.frames.is_empty() || !plane_notes.is_empty();
        let r = node_row(
            rows,
            Spec { key: &plane_key, ..Default::default() },
            Row {
                depth: depth + 1,
                fold: has_children.then_some(plane_open),
                eye: Some(!plane.hidden),
                icon: "plane",
                label: &plane.name,
                name: true,
                // Annotate mode's plane, the one its tools put annotations on.
                selected: app.session.annotation_plane_active() == Some(plane.id),
                dim: plane.hidden || !folder_shown,
                status: plane_lost(plane.id).then_some(crate::ui_kit::Status::Warning),
                ..Default::default()
            },
        );
        // A right-click on a plane, a frame, a datum or a note opens its own menu, which deletes it (#29110).
        if let Some(at) = r.secondary {
            menu = Some((at, crate::context_menu::Target::AnnotationPlane { id: plane.id }));
        }
        if r.eye {
            let _ = app.run("annotation.plane.edit", serde_json::json!({"plane": plane.id, "set": {"hidden": !plane.hidden}}));
        } else if r.double {
            // A double-click annotates on the plane, as a double-click on a sketch edits it. Its
            // first click folded the plane: it opens again as it was.
            crate::model_gdt::annotate_on(app, plane.id);
            if has_children {
                toggle(app, &plane_key, true);
            }
        } else if r.fold || (r.clicked && has_children) {
            toggle(app, &plane_key, true);
        }
        if !plane_open {
            continue;
        }
        let children = plane
            .datums
            .iter()
            .map(|d| (d.id, "drawing_datum", format!("[{}]", d.letters), DATUMS))
            .chain(plane.frames.iter().map(|f| (f.id, "drawing_gdt", frame_label(f, standard), FRAMES)));
        for (id, icon, label, kind) in children {
            // A kind the type filter hides reads faded, as a hidden plane's do.
            let kind_hidden = app.session.folder_hidden(&kind_key(component, kind));
            let child_key = format!("annotation:{id}");
            let warn = lost(id);
            let r = node_row(
                rows,
                Spec { key: &child_key, ..Default::default() },
                Row {
                    depth: depth + 2,
                    icon,
                    label: &label,
                    name: true,
                    dim: plane.hidden || !folder_shown || kind_hidden,
                    status: warn.then_some(crate::ui_kit::Status::Warning),
                    ..Default::default()
                },
            );
            if let Some(at) = r.secondary {
                menu = Some((at, crate::context_menu::Target::Annotation { id }));
            }
            // A double-click opens it in its tool, in Annotate mode.
            if r.double {
                crate::model_gdt::edit(app, id);
            }
        }
        // The notes on the plane, after its frames, read faded when the Notes eye hides them.
        let notes_hidden = app.session.folder_hidden(&kind_key(component, NOTES));
        menu = note_rows(app, rows, &plane_notes, depth + 2, plane.hidden || !folder_shown || notes_hidden).or(menu);
    }
    menu = notes_rows(app, rows, component, &notes, depth + 1, folder_shown).or(menu);
    weld_rows(app, rows, &welds, depth + 1, folder_shown, acts).or(menu)
}

/// The Weld Symbols group after Notes (RFC 0025, §5.2): a row per weld with a symbol; the group's
/// eye shows or hides them all, as the folder menu's Weld Symbols item does. Each row (W87) says
/// the symbol's sizes, has its own eye, is picked with its weld (Ctrl and Shift clicks pick
/// several) and asks for the symbol's menu; a suppressed weld's reads faded. The user's groups of
/// folder `weld_symbols`, or a listing by type and size, sort them (W41, [`crate::browser::weld_tree`]).
fn weld_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    welds: &[crate::model_weld_symbols::Shown],
    depth: usize,
    folder_shown: bool,
    acts: &mut crate::browser::Actions,
) -> Option<(Pos2, crate::context_menu::Target)> {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    if welds.is_empty() {
        return None;
    }
    let key = kind_key(0, crate::model_weld_symbols::WELDS);
    let open = is_open(app, &key, true);
    let shown = !app.session.folder_hidden(&key);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: Some(shown),
            icon: "folder",
            label: tr!("ui.annotations_welds"),
            dim: !shown || !folder_shown,
            ..Default::default()
        },
    );
    if r.eye {
        let _ = app.run("browser.visibility", serde_json::json!({"tree_folders": [key], "visible": !shown}));
    } else if r.fold || r.clicked {
        toggle(app, &key, true);
    }
    let folder = |at| (at, crate::context_menu::Target::Folder { component: 0, folder: "weld_symbols".into(), scope: "c0".into() });
    let mut menu = r.secondary.map(folder);
    if !open {
        return menu;
    }
    let picked = crate::browser::selected_welds(app);
    let font = egui::FontId::proportional(Tokens::get().font_body);
    let ctx = rows.ui().ctx().clone();
    let ids: Vec<u64> = welds.iter().map(|w| w.id).collect();
    let faded = !shown || !folder_shown;
    crate::browser::weld_tree(app, rows, "weld_symbols", &ids, depth + 1, faded, acts, &mut |app, rows, acts, id, place| {
        let Some(w) = welds.iter().find(|w| w.id == id) else { return };
        let row_key = symbol_row_key(id);
        let hide = crate::model_weld_symbols::hide_key(id);
        // hidden from its row's eye (`weld.symbol.visibility`, W18) or from the tree's menu (W87)
        let listed = app.session.visibility.hidden_weld_symbols.contains(&id);
        let tree_hidden = app.session.folder_hidden(&hide);
        let visible = !listed && !tree_hidden;
        let label = crate::model_weld_symbols::caption(w, |s| ctx.fonts_mut(|f| f.has_glyphs(&font, s)));
        let r = crate::browser::weld_item_row(
            app,
            rows,
            acts,
            id,
            place,
            &row_key,
            Row {
                depth: place.depth,
                eye: Some(visible),
                icon: "weld",
                label: &label,
                // automation finds it by its weld's name, whatever its sizes say
                handle: Some(&w.name),
                name: true,
                selected: picked.contains(&id),
                dim: !visible || place.faded || w.suppressed,
                ..Default::default()
            },
        );
        if r.hovered {
            crate::browser::hover_weld(app, id);
        }
        if r.eye {
            if visible {
                let _ = app.run("weld.symbol.visibility", serde_json::json!({"ids": [id], "visible": false}));
            } else {
                if listed {
                    let _ = app.run("weld.symbol.visibility", serde_json::json!({"ids": [id], "visible": true}));
                }
                if tree_hidden {
                    let _ = app.run("browser.visibility", serde_json::json!({"tree_folders": [hide], "visible": true}));
                }
            }
        } else if r.clicked {
            crate::browser::pick_weld_row(app, id, r.how.as_ref(), symbol_row_key);
        }
        if let Some(at) = r.secondary {
            if !picked.contains(&id) {
                crate::browser::select_weld(app, id);
            }
            menu = Some((at, crate::context_menu::Target::WeldSymbol { id }));
        }
    });
    menu
}

/// The Weld Symbols group's row key of weld `id`'s symbol.
fn symbol_row_key(id: u64) -> String {
    format!("weld_symbol:{id}")
}

/// The Notes group after the planes (RFC 0025, §5.2): each note a row with its eye, so a hidden
/// note comes back from its row; the group's eye shows or hides them all, as the folder menu's
/// Notes item does. A click on a note's row selects it, as a click on its callout does.
fn notes_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    component: u64,
    notes: &[(ObjectId, String, bool)],
    depth: usize,
    folder_shown: bool,
) -> Option<(Pos2, crate::context_menu::Target)> {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    if notes.is_empty() {
        return None;
    }
    let key = kind_key(component, NOTES);
    let open = is_open(app, &key, true);
    let shown = !app.session.folder_hidden(&key);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row {
            depth,
            fold: Some(open),
            eye: Some(shown),
            icon: "folder",
            label: tr!("ui.annotations_notes"),
            dim: !shown || !folder_shown,
            ..Default::default()
        },
    );
    if r.eye {
        let _ = app.run("browser.visibility", serde_json::json!({"tree_folders": [key], "visible": !shown}));
    } else if r.fold || r.clicked {
        toggle(app, &key, true);
    }
    if !open {
        return None;
    }
    note_rows(app, rows, notes, depth + 1, !shown || !folder_shown)
}

/// One row per note, with its eye; a click selects it, as a click on its callout does, and a
/// right-click asks for the note's menu, as on its callout. `faded`: what holds them (the folder,
/// a plane, the Notes eye) is hidden.
fn note_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    notes: &[(ObjectId, String, bool)],
    depth: usize,
    faded: bool,
) -> Option<(Pos2, crate::context_menu::Target)> {
    use crate::browser::{Row, Spec, node_row};
    let mut menu = None;
    for (id, label, hidden) in notes {
        let row_key = format!("note:{id}");
        let r = node_row(
            rows,
            Spec { key: &row_key, item: true, class: crate::browser::class::NOTE, ..Default::default() },
            Row {
                depth,
                eye: Some(!hidden),
                icon: "drawing_note",
                label,
                name: true,
                selected: app.viewport.notes.selected == Some(*id),
                dim: *hidden || faded,
                ..Default::default()
            },
        );
        if let Some(at) = r.secondary {
            crate::model_notes::select(app, Some(*id));
            menu = Some((at, crate::context_menu::Target::Note { id: *id }));
        }
        if r.eye {
            let _ = app.run("note.update", serde_json::json!({"note": id, "hidden": !hidden}));
        } else if r.clicked {
            crate::model_notes::select(app, Some(*id));
        }
    }
    menu
}

/// A note's row: its first line, cut short.
fn note_label(text: &str) -> String {
    let first = text.lines().next().unwrap_or_default().trim();
    let mut label: String = first.chars().take(40).collect();
    if first.chars().count() > 40 || text.trim().lines().count() > 1 {
        label.push('…');
    }
    label
}

/// A frame's row: its characteristic's name, then its tolerance and datums as the frame reads
/// them, with the circled modifiers written out, since the Browser's text has no such glyphs.
fn frame_label(f: &solidcraft_engine::doc::annotations::ModelFrame, standard: gdt::Standard) -> String {
    let cells = f.frame(standard).compartments().unwrap_or_default();
    let rest = cells.get(1..).unwrap_or_default().join(" | ").replace('Ⓜ', " (M)").replace('Ⓛ', " (L)").replace('Ⓟ', " (P)");
    format!("{} {rest}", crate::drawing_workspace::gdt::name(f.characteristic))
}

/// The dimensions of every shown annotation plane (RFC 0025: they are sketch dimensions), drawn as
/// a finished sketch's shown dimensions are, on the plane where the model has it now. The
/// component's Annotations folder eye and each plane's own eye hide them.
pub(crate) fn draw_dims(app: &SolveApp, painter: &egui::Painter, proj: &Proj, drawn: &mut Vec<crate::dim_view::ModelDim>) {
    // This tile's dimension lines replace what it drew before; the other tiles keep theirs.
    let tile = painter.clip_rect();
    DIMENSION_LINES.with(|d| d.borrow_mut().retain(|d| !d.tile.intersects(tile)));
    if crate::sketch_view::active_sketch(app).is_some() {
        return;
    }
    if app.session.doc.annotations.planes.is_empty() {
        return;
    }
    for view in worked(app).planes.iter() {
        let Some(p) = app.session.doc.annotations.plane(view.id) else { continue };
        let Some(plane) = &view.plane else { continue };
        let hidden = |key: String| app.session.folder_hidden(&key);
        if p.hidden || hidden(folder_key(p.component)) || hidden(kind_key(p.component, DIMENSIONS)) || p.sketch.constraints.is_empty() {
            continue;
        }
        // Where the model has it now; a dimension whose geometry is gone stays where it was, in
        // the colour a failing dimension has.
        let (sketch, lost) = view.now.as_ref().map_or((&p.sketch, &[][..]), |n| (&n.sketch, &n.lost[..]));
        crate::browser::sketch_dims(app, painter, proj, view.id, sketch, plane, lost, true, drawn);
    }
}
