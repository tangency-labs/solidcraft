//! Model annotations in the view (RFC 0025, S1b): the datum features and feature control frames of
//! each shown annotation plane, drawn on the model with the drawing's own GD&T strokes (#7362's
//! geometry, as a drawing sheet draws them), at a constant size on screen, so they read at any zoom.
//!
//! - A frame's corner and a datum's box stand at their place on their plane; the box faces the
//!   screen. A leader runs to what they control: a dot on a face, an arrowhead on an edge and on a
//!   face seen edge-on, the filled datum triangle for a datum. A frame on a size dimension points
//!   at the feature the dimension sizes (a hole's centre); a datum on one has its triangle on the
//!   dimension line, as on a drawing sheet (#31806), its whole base along the line.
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
use cad_geom::vec_geom::seat_on_polylines;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use cad_values::{Vec2, Vec3};
use egui::{Pos2, Rect, Stroke, pos2, vec2};
use solidcraft_engine::doc::annotations::{AnnotationPlane, ModelControls, PlaneSource};
use solidcraft_engine::doc::drawing::dimension::Status;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::model_ref::ModelFace;
use solidcraft_engine::doc::{Document, Mat, ModelState};
use solidcraft_engine::drawing_scene;
use solidcraft_engine::geom::gdt::{self, Style};
use solidcraft_engine::geom::prelude::*;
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

/// One annotation as the view draws it.
#[derive(Clone)]
pub(crate) struct Placed {
    pub(crate) id: u64,
    pub(crate) kind: Kind,
    layout: gdt::Layout,
    /// Its place on its plane, in the design's frame: a frame's lower-left corner, a datum box's
    /// lower middle.
    at: Vec3,
    /// Where its leader ends on the model, when it has one.
    end: Option<Vec3>,
    /// It controls a face, so a frame's leader ends there with a dot.
    on_face: bool,
    /// On a face: its normal at the leader's end, when it is known.
    normal: Option<Vec3>,
    /// On a face that is found: its body in the scene, in the placement it was picked in
    /// ([`scene_body`]), and its index there.
    face: Option<(String, usize)>,
    /// On a size dimension: its annotation plane and the dimension.
    dimension: Option<(u64, String)>,
    /// Its reference is lost (or its plane is).
    pub(crate) lost: bool,
    /// The component its plane belongs to: the component's Annotations folder eye hides it.
    component: u64,
    /// Its plane, for the edge-on fade.
    plane: cad_values::Plane,
}

/// Where a leader ends on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScreenEnd {
    pub(crate) at: Pos2,
    /// On a dimension line: the unit direction square to the line, to the box's side of it. A datum's
    /// triangle points that way there, wherever its leader comes from, so its whole base is on the line.
    pub(crate) square: Option<egui::Vec2>,
}

impl From<Pos2> for ScreenEnd {
    fn from(at: Pos2) -> Self {
        ScreenEnd { at, square: None }
    }
}

impl Placed {
    /// Where its leader ends on screen, with its box at `rect` in view tile `tile`: a datum's on a
    /// size dimension on the dimension line, when the tile draws the dimension.
    fn screen_end(&self, proj: &Proj, tile: Rect, rect: Rect) -> Option<ScreenEnd> {
        let dimension = self.dimension.as_ref().map(|(plane, constraint)| (*plane, constraint.as_str()));
        end_on_screen(self.kind, dimension, self.end, proj, tile, rect)
    }

    /// Whether its leader ends on a face the view doesn't see as a line.
    fn on_seen_face(&self, proj: &Proj) -> bool {
        self.on_face && !seen_edge_on(proj, self.end, self.normal)
    }
}

/// Where the leader of a `kind` box at `rect` in view tile `tile` ends on screen, with `end` on the
/// model: a datum's on size dimension `dimension` (its annotation plane and its id) on the dimension
/// line, when the tile draws it. The GD&T tool's preview asks the same as a placed one.
pub(crate) fn end_on_screen(kind: Kind, dimension: Option<(u64, &str)>, end: Option<Vec3>, proj: &Proj, tile: Rect, rect: Rect) -> Option<ScreenEnd> {
    match (dimension, kind) {
        (Some((plane, constraint)), Kind::Datum) => on_dimension_line(tile, plane, constraint, rect.center()),
        _ => end.and_then(|e| proj.to_screen(e)).map(ScreenEnd::from),
    }
}

/// One annotation plane as it was last worked out.
#[derive(Clone)]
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

/// One annotation plane with all on it, as found on the model: kept while an edit elsewhere on the
/// model's annotations leaves it as it is.
struct PlaneWork {
    /// The plane this was worked out from, the standard its annotations are drawn by, and where its
    /// component stood ([`placement`]).
    source: AnnotationPlane,
    standard: gdt::Standard,
    placement: Option<Mat>,
    /// Its annotations, hidden or not.
    all: Vec<Arc<Placed>>,
    view: PlaneView,
}

impl PlaneWork {
    /// Whether `plane`, drawn by `standard` and standing at `placement`, looks as this does but for
    /// being shown or hidden, or for its name.
    fn holds(&self, plane: &AnnotationPlane, standard: gdt::Standard, placement: Option<Mat>) -> bool {
        let AnnotationPlane { id, component, name: _, on, sketch, frames, datums, hidden: _ } = &self.source;
        self.standard == standard
            && self.placement == placement
            && *id == plane.id
            && *component == plane.component
            && *on == plane.on
            && *frames == plane.frames
            && *datums == plane.datums
            && *sketch == plane.sketch
    }

    /// Its frames, datums and dimensions.
    fn count(&self) -> usize {
        self.all.len() + self.source.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).count()
    }
}

/// Every annotation and plane, worked out for one design and model state.
struct Worked {
    /// Every annotation, hidden or not.
    all: Vec<Arc<Placed>>,
    /// The ones drawn.
    shown: Arc<Vec<Arc<Placed>>>,
    /// The ones whose reference is lost: the Browser marks them whatever is shown.
    lost: std::collections::HashSet<u64>,
    planes: Vec<PlaneView>,
    /// The same by plane, for the next time.
    work: Vec<Arc<PlaneWork>>,
}

/// The annotations as last worked out, for the design and model state they were worked out from
/// (by identity, held weakly so that no other takes their place in memory) and the occurrence
/// being worked in, where the planes of its component stand.
#[derive(Clone)]
struct Last {
    doc: Weak<Document>,
    state: Weak<ModelState>,
    active: (u64, Option<Vec<u64>>),
    worked: Arc<Worked>,
}

thread_local! {
    static WORKED: RefCell<Option<Last>> = const { RefCell::new(None) };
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

/// Keeps the dimension `lines` of dimension `constraint` of annotation plane `plane` (its sketch
/// coordinates, `to` the screen) as view tile `tile` draws them, for the datum features on it.
pub(crate) fn keep_dimension_lines(tile: Rect, plane: u64, constraint: &str, lines: &[Vec<Vec2>], to: impl Fn(Vec2) -> Option<Pos2>) {
    let on_screen = |line: &Vec<Vec2>| line.iter().filter_map(|p| to(*p)).map(|p| Vec2::new(p.x.into(), p.y.into())).collect();
    let lines = lines.iter().map(on_screen).collect();
    DIMENSION_LINES.with(|d| d.borrow_mut().push(DimensionLines { tile, plane, constraint: constraint.to_owned(), lines }));
}

/// The point nearest `from` (screen), the middle of a datum's box, of the line of dimension
/// `constraint` of annotation plane `plane`, as view tile `tile` draws it. None when it doesn't.
fn on_dimension_line(tile: Rect, plane: u64, constraint: &str, from: Pos2) -> Option<ScreenEnd> {
    let (foot, square) = DIMENSION_LINES.with(|d| {
        let drawn = d.borrow();
        let drawn = drawn.iter().find(|d| d.tile == tile && d.plane == plane && d.constraint == constraint)?;
        seat_on_polylines(&drawn.lines, Vec2::new(from.x.into(), from.y.into()), LEVEL_PT, UP_LEFT)
    })?;
    Some(ScreenEnd { at: pos2(foot.x as f32, foot.y as f32), square: Some(vec2(square.x as f32, square.y as f32)) })
}

/// A datum's box no farther than this, in points, off the extension of its dimension line is on
/// neither side of the line.
const LEVEL_PT: f64 = 0.5;
/// Its triangle then points up, or left on an upright line: this way (screen, y down) is square to
/// neither, so rounding never turns it over there.
const UP_LEFT: Vec2 = Vec2 { x: -1.0, y: -2.0 };

/// Every annotation and plane, worked out again only when the design, the model or the occurrence
/// being worked in changed: only the planes that changed or stand elsewhere, when the change was
/// one of what is written on the model.
fn worked(app: &SolveApp) -> Arc<Worked> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let key = (Arc::downgrade(doc), Arc::downgrade(&state));
    let active = (app.session.active_component, app.session.active_occurrence_path.clone());
    let last = WORKED.with(|c| c.borrow().clone()).filter(|last| last.state.ptr_eq(&key.1));
    if let Some(last) = last.as_ref().filter(|last| last.doc.ptr_eq(&key.0) && last.active == active) {
        return last.worked.clone();
    }
    let kept: std::collections::HashMap<u64, &Arc<PlaneWork>> = match &last {
        Some(last) if app.session.only_callouts_changed_since(&last.doc) => last.worked.work.iter().map(|w| (w.source.id, w)).collect(),
        _ => Default::default(),
    };
    let vals = if doc.annotations.planes.is_empty() { Default::default() } else { doc.evaluation_values() };
    let standard_of = |plane: &AnnotationPlane| doc.annotations.standard_in_use(plane.component, &doc.units);
    // What a plane measures is read where its component stands, on a face too.
    let mut placements: std::collections::HashMap<u64, Option<Mat>> = Default::default();
    for plane in &doc.annotations.planes {
        placements.entry(plane.component).or_insert_with(|| placement(app, plane.component));
    }
    let placement_of = |plane: &AnnotationPlane| placements.get(&plane.component).copied().flatten();
    let same_as = |plane: &AnnotationPlane| kept.get(&plane.id).filter(|w| w.holds(plane, standard_of(plane), placement_of(plane)));
    // Only what is worked out again is looked up on the model, together: the kernel is asked once a body.
    let resolved = doc.resolve_annotations_of(&app.session.model, doc.annotations.planes.iter().filter(|plane| same_as(plane).is_none()));
    let mut work: Vec<Arc<PlaneWork>> = Vec::with_capacity(doc.annotations.planes.len());
    for plane in &doc.annotations.planes {
        let (standard, placement) = (standard_of(plane), placement_of(plane));
        if let Some(same) = same_as(plane) {
            crate::view_work::add(&app.viewport.work.annotations_kept, same.count());
            work.push(Arc::clone(same));
            continue;
        }
        let mut all = Vec::new();
        // A face's plane is kept as found on the model; a plane on a construction plane or a view
        // is in its component's frame.
        let found = doc.annotation_plane_frame(&vals, &state, plane).ok().map(|f| match plane.on {
            PlaneSource::Face { .. } => f,
            PlaneSource::Plane { .. } => at_placement(placement, f),
        });
        if let Some(frame) = &found {
            LAST_PLANE.with(|c| c.borrow_mut().insert((app.session.uid, plane.id), *frame));
        }
        let frame = found.or_else(|| LAST_PLANE.with(|c| c.borrow().get(&(app.session.uid, plane.id)).copied()));
        let plane_lost = found.is_none() || !matches!(doc.annotation_plane_status(&app.session.model, plane), Status::Ok);
        // The links are found again only on a plane that has some.
        let now = (!plane.sketch.links.is_empty()).then(|| Arc::new(solidcraft_engine::annotation_plane_now(&app.session, plane)));
        let sketch = now.as_ref().map_or(&plane.sketch, |n| &n.sketch);
        let plane_component = plane.component;
        let to_world = |p: Vec2| frame.map_or(Vec3::new(p.x, p.y, 0.0), |f| f.to_world(p));
        let mut add = |id: u64, kind: Kind, layout: gdt::Result<gdt::Layout>, at: [f64; 2], controls: &ModelControls| {
            let Ok(layout) = layout else { return };
            let Some(&(ref status, found)) = resolved.get(&id) else { return };
            let dimension_lost = matches!(controls, ModelControls::Dimension { constraint } if now.as_ref().is_some_and(|n| n.is_lost(constraint)));
            let lost = plane_lost || dimension_lost || !matches!(status, Status::Ok);
            // A frame on a size dimension points at the feature it sizes: the centre of the
            // projected circle (a hole's axis), or the dimension's first point, where the model
            // has it now.
            let end = match controls {
                ModelControls::Dimension { constraint } => sized_point(sketch, constraint).map(to_world),
                _ => leader_end(plane, controls, found.map(|f| f.at)),
            };
            let dimension = match controls {
                ModelControls::Dimension { constraint } => Some((plane.id, constraint.clone())),
                _ => None,
            };
            let face = match controls {
                ModelControls::Face { face, .. } => {
                    found.and_then(|f| f.face).and_then(|index| scene_body(doc, &state, face).map(|body| (body, index)))
                }
                _ => None,
            };
            let at = to_world(Vec2::new(at[0], at[1]));
            let plane = frame.unwrap_or(cad_values::Plane::XY);
            let on_face = matches!(controls, ModelControls::Face { .. });
            let normal = found.and_then(|f| f.normal);
            all.push(Arc::new(Placed { id, kind, layout, at, end, on_face, normal, face, dimension, lost, component: plane_component, plane }));
        };
        for datum in &plane.datums {
            let identifier = gdt::DatumIdentifier { standard, letters: datum.letters.clone() };
            add(datum.id, Kind::Datum, identifier.layout(Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM }), datum.at, &datum.controls);
        }
        for f in &plane.frames {
            add(f.id, Kind::Frame, drawing_scene::gdt::frame_items(&f.frame(standard), &doc.units), f.at, &f.controls);
        }
        let view = PlaneView { id: plane.id, plane: frame, lost: plane_lost, now };
        let made = PlaneWork { source: plane.clone(), standard, placement, all, view };
        crate::view_work::add(&app.viewport.work.annotations_found, made.count());
        work.push(Arc::new(made));
    }
    // Drawn: what is on a shown plane that has a place (now, or when it was last found).
    let drawn = work.iter().zip(&doc.annotations.planes).filter(|(w, plane)| !plane.hidden && w.view.plane.is_some());
    let shown = Arc::new(drawn.flat_map(|(w, _)| w.all.iter().cloned()).collect());
    let all: Vec<Arc<Placed>> = work.iter().flat_map(|w| w.all.iter().cloned()).collect();
    let lost = all.iter().filter(|p| p.lost).map(|p| p.id).collect();
    let planes = work.iter().map(|w| w.view.clone()).collect();
    let worked = Arc::new(Worked { all, shown, lost, planes, work });
    WORKED.with(|c| *c.borrow_mut() = Some(Last { doc: key.0, state: key.1, active, worked: worked.clone() }));
    worked
}

/// The scene's name of the body `face` is on, in the placement it was picked in: each placement of a
/// component has bodies of its own there. Without a path it is the component's first placement, whose
/// bodies keep their names.
fn scene_body(doc: &Document, state: &ModelState, face: &ModelFace) -> Option<String> {
    let body = state.body(&face.body)?;
    if face.path.is_empty() {
        return Some(face.body.clone());
    }
    Some(doc.world_body_name(state, &face.body, doc.model_body_component(body), &face.path))
}

/// The point of the feature size dimension `constraint` of `sketch` sizes: a circle's centre, or the
/// dimension's first point.
fn sized_point(sketch: &solidcraft_engine::sketch::Sketch, constraint: &str) -> Option<Vec2> {
    let c = sketch.constraints.iter().find(|c| c.id == constraint)?;
    sketch.constraint_points(&c.kind).first().and_then(|i| sketch.point(*i))
}

/// Where a leader to size dimension `constraint` on annotation plane `plane` ends: at the feature it
/// sizes ([`sized_point`]), where the model has it now.
pub(crate) fn dimension_end(app: &SolveApp, plane: u64, constraint: &str) -> Option<Vec3> {
    let saved = app.session.doc.annotations.plane(plane)?;
    let worked = worked(app);
    let view = worked.planes.iter().find(|p| p.id == plane)?;
    let frame = view.plane?;
    let sketch = view.now.as_ref().map_or(&saved.sketch, |n| &n.sketch);
    sized_point(sketch, constraint).map(|p| frame.to_world(p))
}

/// Plane `f` of an annotation plane of `component` on a construction plane or a view, which is in
/// that component's own frame (its dimensions are projected there, as a sketch of the component's
/// is), placed where the component stands in the design (#33815): the frame the projection reads
/// ([`crate::dialogs::feature_frame`]), as [`crate::canvas::profile_plane`] places a sketch.
pub(crate) fn placed_frame(app: &SolveApp, component: u64, f: cad_values::Plane) -> cad_values::Plane {
    at_placement(placement(app, component), f)
}

/// Where `component` stands in the design for [`placed_frame`]; `None` for the design's own.
fn placement(app: &SolveApp, component: u64) -> Option<Mat> {
    (component != 0).then(|| crate::dialogs::feature_frame(&app.session, component))
}

fn at_placement(placement: Option<Mat>, f: cad_values::Plane) -> cad_values::Plane {
    placement.and_then(|m| solidcraft_engine::doc::map_plane(&m, &f)).unwrap_or(f)
}

/// Every shown annotation, worked out again only when the design or the model changed.
pub(crate) fn placed(app: &SolveApp) -> Arc<Vec<Arc<Placed>>> {
    if app.session.doc.annotations.planes.is_empty() {
        return Arc::new(Vec::new());
    }
    worked(app).shown.clone()
}

/// Where a leader ends: the face's picked point or the point along the edge.
fn leader_end(_plane: &AnnotationPlane, controls: &ModelControls, found: Option<Vec3>) -> Option<Vec3> {
    match controls {
        ModelControls::Face { at, .. } => Some(found.unwrap_or(*at)),
        ModelControls::Edge { .. } => found,
        ModelControls::Dimension { .. } => None,
    }
}

/// How many annotations the view draws, by the planes' eyes and the type filter.
#[cfg(test)]
pub(crate) fn drawn_count(app: &SolveApp) -> usize {
    placed(app).iter().filter(|p| shown_kind(app, p)).count()
}

/// Where `p`'s box stands on screen, when its place is in front of the camera.
pub(crate) fn screen_rect(app: &SolveApp, p: &Placed, proj: &Proj) -> Option<Rect> {
    Some(box_rect(p.kind, proj.to_screen(p.at)?, p.layout.size_mm, view_pixels_per_mm(app, proj)))
}

/// The annotations whose leader ends behind the model, as a view tile last looked them up.
pub(crate) struct HiddenEnds {
    /// What it was looked up for: these annotations, each with its box's place and paper size, the
    /// world the view drew, and [`crate::viewport::body_cover_key`] (the projection is in it) with the
    /// scale the boxes and signs are drawn at.
    placed: Arc<Vec<Arc<Placed>>>,
    world: Arc<ModelState>,
    key: (u64, u32),
    hidden: Arc<BTreeSet<u64>>,
}

/// The annotations of `placed` whose leader ends behind the model: on a face or an edge, with a body
/// in front of all of the sign the leader ends with there. Looked up again only when the view, the
/// model or what is shown changed, and not while the view is `navigating`, so turning it casts no
/// rays; it is looked up when the view rests.
fn hidden_ends(app: &SolveApp, ctx: &egui::Context, proj: &Proj, placed: &Arc<Vec<Arc<Placed>>>, navigating: bool) -> Arc<BTreeSet<u64>> {
    let world = crate::open_meshing::shown_world(app);
    let scale = view_pixels_per_mm(app, proj);
    let key = (crate::viewport::body_cover_key(app, proj), scale.to_bits());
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
    let mut known = true;
    let mut hidden = BTreeSet::new();
    for p in placed.iter() {
        // One on a size dimension ends on its annotation plane, not on the model.
        let Some(at) = p.end.filter(|_| p.dimension.is_none()) else { continue };
        // With its box or its end behind the camera, no leader is drawn.
        let (Some(rect), Some(end)) = (screen_rect(app, p, proj), proj.to_screen(at)) else { continue };
        let drawn = leader(rect, end.into(), p.kind, p.on_seen_face(proj), Tokens::get().text, scale / BASE_PIXELS_PER_MM);
        let sign = sign_points(end, drawn.as_ref().map(|(_, sign)| sign));
        let on = p.face.as_ref().map(|(body, face)| (body.as_str(), *face));
        match crate::viewport::sign_covered(app, proj, at, &sign, on, p.normal, Some(ctx)) {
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
        paint_box(painter, rect, p.screen_end(proj, tile, rect), p.on_seen_face(proj), p.kind, &p.layout, ink, fade, scale);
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
    end: Option<ScreenEnd>,
    on_face: bool,
    kind: Kind,
    layout: &gdt::Layout,
    ink: egui::Color32,
    fade: f32,
    scale: f32,
) {
    let grow = scale / BASE_PIXELS_PER_MM;
    if let Some((line, sign)) = end.and_then(|end| leader(rect, end, kind, on_face, ink, grow)) {
        painter.line_segment(line, Stroke::new(1.2 * grow.sqrt(), ink));
        painter.add(sign);
    }
    painter.rect_filled(rect.expand(pad(scale)), 2.0, Tokens::get().panel.gamma_multiply(fade));
    crate::drawing_workspace::gdt::paint_layout(painter, rect, layout, ink);
}

/// The panel margin around a box at `scale` points per paper mm, which also counts as the box
/// for picking: 3 points at the smallest size.
pub(crate) fn pad(scale: f32) -> f32 {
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

/// Where placed frame or datum `id`'s leader ends on screen now, when it has one, with its box at
/// `rect` in view tile `tile`.
pub(crate) fn end_of(app: &SolveApp, id: u64, proj: &Proj, tile: Rect, rect: Rect) -> Option<ScreenEnd> {
    worked(app).all.iter().find(|p| p.id == id).and_then(|p| p.screen_end(proj, tile, rect))
}

/// Whether placed frame or datum `id` controls a face, one the view doesn't see as a line.
pub(crate) fn on_face_of(app: &SolveApp, id: u64, proj: &Proj) -> bool {
    worked(app).all.iter().any(|p| p.id == id && p.on_seen_face(proj))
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

/// Where frame or datum `id`'s box was drawn last (screen), in each tile that shows it.
#[cfg(test)]
pub(crate) fn drawn_rects(id: u64) -> Vec<Rect> {
    DRAWN.with(|d| d.borrow().iter().filter(|(_, drawn, _)| *drawn == id).map(|(_, _, rect)| *rect).collect())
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
    let Some(off) = off_edge_on(proj.cam.back(), plane.normal()) else { return 1.0 };
    ((off - FADE_GONE_DEG) / (FADE_FULL_DEG - FADE_GONE_DEG)).clamp(0.0, 1.0) as f32
}

/// The angle a look along `sight` is off seeing a face with normal `normal` edge-on, in degrees: 0
/// edge-on, 90 square on, from either side.
fn off_edge_on(sight: Vec3, normal: Vec3) -> Option<f64> {
    let cos = solidcraft_kernel::direction_cosine(sight.into(), normal.into())?;
    Some(cos.abs().min(1.0).det_asin().to_degrees())
}

/// Whether the view sees a face as a line at `at`, where a leader ends on it and its normal is
/// `normal`: a frame's leader ends there with an arrowhead, as on an edge (RFC 0025, §5.3). In
/// perspective that point is seen along its own line from the eye, not along the view's direction.
pub(crate) fn seen_edge_on(proj: &Proj, at: Option<Vec3>, normal: Option<Vec3>) -> bool {
    let off = at.zip(normal).and_then(|(at, normal)| off_edge_on(crate::smart_extrude::view_ray(&proj.cam, at), normal));
    off.is_some_and(|off| off < EDGE_ON_DEG)
}

/// How much of an annotation shows whose leader ends behind the model: as much as of a highlighted
/// edge the model hides.
const HIDDEN_FADE: f32 = 0.45;
/// Within this angle of edge-on, a plane's annotations are gone.
const FADE_GONE_DEG: f64 = 10.0;
/// From this angle off edge-on, they show fully.
const FADE_FULL_DEG: f64 = 25.0;
/// Within this angle of edge-on, a face is seen as a line: a view square to the part, whatever a
/// turned camera's angles are rounded to.
const EDGE_ON_DEG: f64 = 1.0;

/// A leader from the box's nearest side to `end`, finished as the standards finish one
/// ([`leader_tip`]): its line, and the sign it ends with. None when the box covers its end. `grow`:
/// how many times its smallest size the box is drawn.
pub(crate) fn leader(
    rect: Rect,
    ScreenEnd { at: end, square }: ScreenEnd,
    kind: Kind,
    on_face: bool,
    ink: egui::Color32,
    grow: f32,
) -> Option<([Pos2; 2], egui::Shape)> {
    if rect.expand(4.0 * grow).contains(end) {
        return None;
    }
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
    let start = if end.x < rect.left() && end.y >= rect.top() && end.y <= rect.bottom() { pos2(rect.left(), rect.center().y) } else { start };
    let along = end - start;
    let len = along.length();
    if len < 1.0 {
        return None;
    }
    let sign = leader_tip(end, square.map_or(along / len, |way| -way), kind, on_face, ink, grow);
    // A triangle square on a dimension line need not point at the leader's start: the leader comes to
    // its apex, the first of its corners, not in through its side.
    let to = match &sign {
        egui::Shape::Path(triangle) if square.is_some() => triangle.points.first().copied().unwrap_or(end),
        _ => end,
    };
    Some(([start, to], sign))
}

/// The points a body must be in front of to hide a leader's `sign` at `end`, as it is drawn: its end,
/// and a dot's rim, or a triangle's or an arrowhead's corners. Only the end when the box covers it and
/// there is no leader.
fn sign_points(end: Pos2, sign: Option<&egui::Shape>) -> Vec<Pos2> {
    let mut points = vec![end];
    match sign {
        Some(egui::Shape::Circle(dot)) => {
            points.extend([vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)].map(|way| dot.center + way * dot.radius));
        }
        Some(egui::Shape::Path(path)) => points.extend(&path.points),
        _ => {}
    }
    points
}

/// What finishes a leader arriving at `end` along `dir`: a datum's filled triangle standing on
/// its base there, as on a drawing sheet; a frame's dot on a face, or its arrowhead on anything
/// else (RFC 0025, §5.3).
fn leader_tip(end: Pos2, dir: egui::Vec2, kind: Kind, on_face: bool, ink: egui::Color32, grow: f32) -> egui::Shape {
    let side = vec2(-dir.y, dir.x);
    let points = match kind {
        Kind::Datum => vec![end - dir * (7.0 * grow), end + side * (6.0 * grow), end - side * (6.0 * grow)],
        Kind::Frame if on_face => return egui::Shape::circle_filled(end, 2.5 * grow, ink),
        Kind::Frame => {
            let base = end - dir * (10.0 * grow);
            vec![end, base + side * (3.0 * grow), base - side * (3.0 * grow)]
        }
    };
    egui::Shape::convex_polygon(points, ink, Stroke::NONE)
}

/// The Browser key of component `component`'s Annotations folder.
pub(crate) fn folder_key(component: u64) -> String {
    format!("c{component}/annotations")
}

/// Whether `key` is an Annotations folder's or one of its kinds' ([`kind_key`]): it hides what is
/// written on the model, never a body.
pub(crate) fn is_annotations_key(key: &str) -> bool {
    key.split('/').nth(1) == Some("annotations")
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
/// lost. The folder's eye hides them all. A search lists only the weld symbols it found.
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
    let searching = app.tree.search.on();
    let doc = app.session.doc.clone();
    let planes: Vec<&AnnotationPlane> = doc.annotations.planes.iter().filter(|p| !searching && p.component == component).collect();
    // Each note sits in its component's folder: under the plane it lies on, else in Notes.
    let notes = if searching { Vec::new() } else { notes_on(app, component, None) };
    // Weld symbols are the root's: welds belong to the design.
    let welds = if component == 0 { crate::model_weld_symbols::worked(app) } else { std::sync::Arc::default() };
    let hits = app.tree.search.hits();
    if planes.is_empty() && notes.is_empty() && !welds.iter().any(|w| hits.is_none_or(|h| h.weld_symbol(w.id))) {
        return None;
    }
    let dim = app.session.folder_hidden(&folder_key(component)) || searching;
    let key = folder_key(component);
    let start_open = crate::browser::rows_start_open(app);
    let open = is_open(app, &key, start_open);
    let folder_shown = !app.session.folder_hidden(&key);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(folder_shown), icon: "folder", label: "Annotations", dim, ..Default::default() },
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
    let plane_lost = |id: u64| worked.planes.iter().any(|p| p.id == id && p.lost);
    let units = app.session.doc.units.clone();
    let standard = app.session.doc.annotations.standard_in_use(component, &units);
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
            .chain(plane.frames.iter().map(|f| (f.id, "drawing_gdt", frame_label(f, standard, &units), FRAMES)));
        for (id, icon, label, kind) in children {
            // A kind the type filter hides reads faded, as a hidden plane's do.
            let kind_hidden = app.session.folder_hidden(&kind_key(component, kind));
            let child_key = format!("annotation:{id}");
            let warn = worked.lost.contains(&id);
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
            dim: !shown || !folder_shown || app.tree.search.on(),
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
    let hits = app.tree.search.hits();
    let ids: Vec<u64> = welds.iter().map(|w| w.id).filter(|id| hits.is_none_or(|h| h.weld_symbol(*id))).collect();
    let faded = !shown || !folder_shown;
    crate::browser::weld_tree(app, rows, "weld_symbols", &ids, depth + 1, faded, acts, &mut |app, rows, acts, id, place| {
        let Some(w) = welds.iter().find(|w| w.id == id) else { return };
        let row_key = symbol_row_key(id);
        let visible = !app.session.visibility.hidden_weld_symbols.contains(&id);
        let aside = app.session.weld_put_aside(id).is_some();
        let label = crate::model_weld_symbols::caption(w, |s| ctx.fonts_mut(|f| f.has_glyphs(&font, s)));
        let emphasis = app.tree.search.hits().and_then(|h| h.span(&label));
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
                emphasis,
                selected: picked.contains(&id),
                dim: !visible || place.faded || w.suppressed || aside,
                ..Default::default()
            },
        );
        if r.hovered {
            crate::browser::hover_weld(app, id);
        }
        if r.eye {
            crate::browser::set_welds_shown(app, "weld_symbols", &[id], !visible);
        } else if r.clicked {
            crate::browser::pick_weld_row(app, id, r.how.as_ref(), symbol_row_key);
            app.tree.weld_symbol_picked = true;
        }
        if let Some(at) = r.secondary {
            crate::browser::right_click_weld(app, id, true);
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

/// A frame's row in a design in `units`: its characteristic's name, then its tolerance and datums as
/// the frame reads them, with the circled modifiers written out, since the Browser's text has no such
/// glyphs.
fn frame_label(f: &solidcraft_engine::doc::annotations::ModelFrame, standard: gdt::Standard, units: &str) -> String {
    let cells = drawing_scene::gdt::frame_cells(&f.frame(standard), units).unwrap_or_default();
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    /// A box with a flatness frame of `mm` on its front. The frame's id.
    fn frame_of(h: &mut Harness, mm: f64) -> u64 {
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 900}));
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
        let add = json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [90, 20], "characteristic": "flatness", "tolerance_mm": mm});
        h.app.run("annotation.frame.add", add).unwrap()["id"].as_u64().unwrap()
    }

    /// #46383: a frame on the model is drawn in the design's unit, as on a sheet. One too small for a
    /// sheet's four decimals of an inch is still drawn.
    #[test]
    fn a_frame_on_the_model_is_drawn_in_the_designs_unit() {
        use solidcraft_engine::doc::display_units::DecimalMarker;
        for mm in [0.254, 0.001] {
            let mut h = Harness::new();
            let id = frame_of(&mut h, mm);
            for units in ["mm", "in"] {
                h.app.run("document.units", json!({"units": units})).unwrap();
                let annotations = &h.app.session.doc.annotations;
                let frame = annotations.frame(id).unwrap().1.frame(annotations.standard_in_use(0, units));
                let worked = super::worked(&h.app);
                let drawn = worked.all.iter().find(|p| p.id == id).map(|p| &p.layout);
                assert!(drawn.is_some(), "{mm} mm in a design in {units}");
                if let Ok(on_a_sheet) = super::drawing_scene::gdt::frame_items_in(&frame, units, DecimalMarker::Point) {
                    assert!(drawn == Some(&on_a_sheet), "{mm} mm in a design in {units}");
                }
            }
        }
    }

    /// #46383: a frame's row in the Browser reads in the design's unit.
    #[test]
    fn a_frames_row_in_the_browser_reads_in_the_designs_unit() {
        let mut h = Harness::new();
        frame_of(&mut h, 0.254);
        let folder = super::folder_key(0);
        if !crate::browser::is_open(&h.app, &folder, crate::browser::rows_start_open(&h.app)) {
            crate::browser::toggle(&mut h.app, &folder, false);
        }
        for (units, wanted) in [("mm", "Flatness 0.254"), ("in", "Flatness 0.01")] {
            h.app.run("document.units", json!({"units": units})).unwrap();
            h.frames(4);
            let mut rows = Vec::new();
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Text(t) = shape
                        && t.galley.text().starts_with("Flatness ")
                    {
                        rows.push(t.galley.text().to_owned());
                    }
                });
            }
            assert!(rows.iter().any(|row| row == wanted), "{units}: {rows:?}");
        }
    }

    #[test]
    fn a_datum_stands_on_its_base_and_a_frame_dots_a_face() {
        let (end, down) = (egui::pos2(50.0, 50.0), egui::vec2(0.0, 1.0));
        let points = |kind, on_face| match super::leader_tip(end, down, kind, on_face, egui::Color32::WHITE, 1.0) {
            egui::Shape::Path(path) => path.points,
            egui::Shape::Circle(dot) => vec![dot.center],
            other => panic!("{other:?}"),
        };
        let datum = points(super::Kind::Datum, true);
        assert_eq!(datum, [egui::pos2(50.0, 43.0), egui::pos2(44.0, 50.0), egui::pos2(56.0, 50.0)]);
        assert_eq!(points(super::Kind::Frame, true), [end]);
        assert_eq!(points(super::Kind::Frame, false)[0], end);
    }
}
