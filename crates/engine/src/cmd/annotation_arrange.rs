//! `annotation.arrange` (#44981): gives the annotations of a plane, of the planes a saved view shows, or
//! some of them, places where none covers another, off the part, with short leaders that don't cross.
//! Where they can go and which place is best is [`cad_geom::label_layout`]'s and
//! [`cad_geom::label_value`]'s; what they are, how big they are drawn and what belongs together is told
//! here.
//!
//! An annotation's text has one size on screen (RFC 0025 §5.3), so whether two overlap depends on how the
//! plane is looked at. They are arranged for a saved view as it is saved, and on a plane as the plane is
//! seen square on with the part and its annotations fitted to the window ([`square_scale`]).
//!
//! The places follow from the design alone, never from where the annotations stood, so a second run
//! changes nothing, and the window and a script get the same ones.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use cad_geom::Aabb2;
use cad_geom::label_layout::{self as layout, Covered, Field, Grid, Label, Leader, Placed, Spot};
use cad_geom::label_value::{self, Side, ValuePlace};
use cad_geom::plane_geom::PlaneGeom as _;
use cad_geom::vec_geom::Vec2Geom as _;
use cad_values::{Plane, Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::annotations::{AnnotationPlane, Annotations, ModelControls, PlaneSource};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::{Document, ModelState, PlaneRef};
use solidcraft_geom::gdt::{DatumIdentifier, Standard, Style};
use solidcraft_sketch::{Constraint, ConstraintKind, DimFrame, PaperFonts, Sketch};
use solidcraft_viewport::Camera;

use super::CommandSpec;
use super::annotation::{PlaneNow, dimension_text, json, plane_now, reference_status, standard_of};
use super::annotation_rules::{Element, element};
use crate::drawing_scene::gdt::{TEXT_HEIGHT_MM, frame_items};
use crate::params::bad;
use crate::schema::annotation::{
    AdvisoryKind, AdvisoryResult, ArrangeItem, ArrangeParams, ArrangeResult, ArrangedResult, CheckedRecord, CoversWord, KindParam, OverlapResult,
    PinParams, PinResult, ViewOverlaps,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ARRANGE: &str = "annotation.arrange";
const PIN: &str = "annotation.pin";
const CONTRACT: TypedContract<ArrangeParams> = TypedContract::new();
const PIN_CONTRACT: TypedContract<PinParams> = TypedContract::new();

/// Millimetres of an annotation's paper drawing in one point of the window, at the smallest size its text
/// is drawn in (16 points).
const PER_POINT: f64 = TEXT_HEIGHT_MM / 16.0;
/// The window a plane is arranged for, in those millimetres: 640 by 400 points, less than a small screen
/// has beside the panels. In a larger one a text takes up less of the view, and what stands apart in this one
/// stands apart there.
const WINDOW: Vec2 = Vec2::new(640.0 * PER_POINT, 400.0 * PER_POINT);
/// The window a saved view is arranged for: 1024 by 640 points. From that height on a text grows with the window, so
/// what stands apart in this one does in every larger one. The view's camera fills all of it, also behind the panels.
const VIEW_WINDOW: Vec2 = Vec2::new(1024.0 * PER_POINT, 640.0 * PER_POINT);
/// The part of that no panel is over in a window of 1280 by 720 points, brought to its height: the browser is on the
/// left, the ribbon at the top and the history at the bottom.
const OPEN: Aabb2 = Aabb2 { min: Vec2::new(180.0 * PER_POINT, 90.0 * PER_POINT), max: Vec2::new(844.0 * PER_POINT, 492.0 * PER_POINT) };
/// Between two annotations.
const GAP: f64 = 3.0;
/// Between the boxes of one stack.
const STACK_GAP: f64 = 1.0;
/// A wider one is offered too when more than one view is arranged for: where another one sees the plane smaller, the
/// boxes of a stack move together.
const STACK_GAPS: [f64; 2] = [STACK_GAP, GAP];
/// Round a frame's box, as the window draws it.
const PAD: f64 = 3.0 * PER_POINT;
/// A dimension's value over the model: the height of its capitals and of its box.
const VALUE_CAPS: f64 = 1.9;
const VALUE_BOX: f64 = 3.8;
/// The plane's share of the window that labels fill when they are packed as this packs them.
const PACKED: f64 = 0.35;
/// A plane seen this close to edge-on isn't drawn (10°).
const EDGE_ON_SIN: f64 = 0.173_648_177_666_930_33;
/// The field of view a saved view has in perspective when it was saved in parallel projection: the window's own.
const PERSPECTIVE: f64 = 0.6;
/// What a place costs that another view arranged for doesn't show at all, as one behind the viewer, and one that isn't
/// in the [`OPEN`] part of a saved view in one of its projections (mm): the first is worse than anything, the second
/// is worse than standing on the part and better than covering another annotation.
const NOT_DRAWN: f64 = 1e8 * GAP;
/// What two boxes of one stack cost that cover each other in another view: as those of two stacks do.
const COVERED: f64 = 1e6 * GAP;
const NOT_OPEN: f64 = 1e5 * GAP;
/// How many other saved views are arranged for at once, and the most annotations that is done for: each
/// view more is one more drawing of each annotation to keep apart.
const MAX_OTHER_VIEWS: usize = 3;
const MAX_IN_OTHER_VIEWS: usize = 60;
/// Where along an angle or an arc its value can stand, the best place first.
const SHARES: [f64; 3] = [0.5, 0.25, 0.75];
/// How many times smaller or larger than at the part a millimetre of the plane may be seen where an annotation
/// goes.
const MAX_SCALE: f64 = 3.0;
/// How often the part is drawn smaller to get the annotations around it into the window as well, by how much at a
/// time, and up to how many annotations: more don't go in.
const FITTINGS: usize = 3;
const LEAST: f64 = 0.7;
const MAX_FITTED: usize = 60;
/// The most annotations one advisory names.
const MAX_NAMED: usize = 3;
/// How far apart the drawings of two views are laid, so that none meets the other's.
const VIEW_SHIFT: f64 = 1e5;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ARRANGE, "Arrange Annotations", crate::checked!("annotation.arrange", arrange))
    .icon("drawing_space_annotations")
    .contract(&CONTRACT)
    .output(output_schema_for::<ArrangeResult>)
    .params("plane: id | view: saved view name | items: [{frame: id} | {datum: id} | {plane: id, dimension: constraint id}], dry_run?: bool → {arranged: [{kind, id, plane, from: [x, y], to: [x, y]}], changed: count, overlaps: [{object: {kind, id}, text, plane, covers: box|leader_end|dimension_line, of: {kind, id}, of_text, of_plane}], other_views?: [{view, overlaps: count}], dry_run}: gives annotations places where none covers another. With plane: every annotation of the plane, for the plane seen square on with the part fitted to the window. With view: those of each plane the saved view shows, for that view, and where it can also for the other saved views that show them. With items: only those, around the others of their planes; items and view together: for that view. In this order: no box covers another box, a leader's end or a dimension line; boxes stand outside the part where there is room; leaders are short and don't cross; the size, frames and datum feature of one feature stand in one stack; rows and columns are evenly spaced. from and to are where a frame's lower-left corner, the middle of a datum feature's lower side or the middle of a dimension's value is, in mm on its plane. overlaps lists what still covers something because there is no room: nothing is hidden or made smaller. Only places change. A pinned one (annotation.pin) stays where it is, and so does one whose face, edge or plane is lost: the others go around it. The same design always gets the same places, so a second run changes nothing. dry_run answers without changing."),
    CommandSpec::new(PIN, "Pin Annotation", crate::checked!("annotation.pin", pin))
        .contract(&PIN_CONTRACT)
        .output(output_schema_for::<PinResult>)
        .params("items: [{frame: id} | {datum: id} | {plane: id, dimension: constraint id}], pinned?: bool (default true) → {pinned, changed: count}: a pinned annotation stays where it is when annotation.arrange moves the others; it can still be moved by hand. pinned: false lets it be arranged again. annotation.list says which are pinned."),
];

/// One annotation, with what it takes to draw it anywhere on its plane.
struct Item {
    /// Its plane, among the [`Sheet`]s looked at.
    sheet: usize,
    kind: KindParam,
    /// A frame's or datum's id.
    id: u64,
    /// A dimension's constraint id, and where it is in the plane's sketch.
    dimension: Option<(String, usize)>,
    /// Its box (mm of paper), and its place measured from the box's lower-left corner.
    size: Vec2,
    foot: Vec2,
    /// Its place on the plane now (mm).
    at: Vec2,
    /// Where its leader ends on the model.
    end: Option<Vec3>,
    /// What it is about, to stack those of one feature.
    on: Element,
    /// Whether what it is about is found.
    found: bool,
    pinned: bool,
    /// What it reads.
    text: String,
}

/// A plane looked at, as it is with the model now.
struct Sheet<'a> {
    plane: &'a AnnotationPlane,
    now: PlaneNow,
    /// The plane in the design's frame.
    world: Plane,
}

/// How a plane is looked at: from its own point of view, or from a camera.
#[derive(Clone, Copy)]
enum Eye<'a> {
    /// Square on, with so many millimetres of paper to one on the plane.
    Square(f64),
    /// A camera's, in a window of this size.
    View(&'a Camera, Vec2),
}

impl Eye<'_> {
    /// Where point `p` of the design is seen, in millimetres of paper, y up.
    fn see(&self, world: &Plane, p: Vec3) -> Option<Vec2> {
        match self {
            Eye::Square(scale) => Some(world.to_local(p) * *scale),
            Eye::View(camera, window) => {
                let (x, y, _) = camera.to_screen(p, window.x, window.y, 1.0)?;
                Some(Vec2::new(x, window.y - y))
            }
        }
        .filter(|p| p.is_finite())
    }

    fn see_on(&self, world: &Plane, p: Vec2) -> Option<Vec2> {
        self.see(world, world.to_world(p))
    }

    /// The point of the plane seen at `p`; `None` where the plane is behind the viewer there.
    fn on_plane(&self, world: &Plane, p: Vec2) -> Option<Vec2> {
        match self {
            Eye::Square(scale) => Some(p * (1.0 / scale)),
            Eye::View(camera, window) => {
                let Vec2 { x, y } = p;
                let (from, along) = camera.ray(x, window.y - y, window.x, window.y);
                label_value::line_on_plane(world, from, along)
            }
        }
        .filter(|at| at.is_finite() && self.see_on(world, *at).is_some())
    }

    /// Whether the plane is drawn: not when it is seen from its edge.
    fn draws(&self, world: &Plane) -> bool {
        match self {
            Eye::Square(_) => true,
            Eye::View(camera, window) => {
                let (_, along) = camera.ray(window.x / 2.0, window.y / 2.0, window.x, window.y);
                label_value::sine_to_plane(world, along) >= EDGE_ON_SIN
            }
        }
    }

    /// Millimetres on the plane to one of paper, at point `at` of the plane.
    fn per_paper(&self, world: &Plane, at: Vec2) -> Option<f64> {
        let from = self.see_on(world, at)?;
        let seen = [Vec2::X, Vec2::Y].into_iter().filter_map(|d| Some((self.see_on(world, at + d)? - from).length()));
        let longest = seen.fold(0.0, f64::max);
        (longest > 1e-12).then_some(1.0 / longest)
    }
}

/// The annotation planes looked at together, and their annotations.
struct Look<'a> {
    sheets: Vec<Sheet<'a>>,
    items: Vec<Item>,
    /// The corners of the exact boxes of the bodies around them.
    part: Vec<Vec3>,
}

/// A text's width as a dimension shows it over the model.
fn value_width(fonts: &PaperFonts, text: &str) -> f64 {
    let set = fonts.lines(text, VALUE_CAPS, None, &Default::default());
    let width = set.ok().and_then(|set| set.lines.iter().map(|(_, width)| *width).reduce(f64::max));
    width.unwrap_or(text.chars().count() as f64 * VALUE_CAPS)
}

/// Where a leader to dimension `constraint` ends: at the middle of the circle it sizes, or at its first point.
fn sized_point(sketch: &Sketch, c: &Constraint) -> Option<Vec2> {
    sketch.constraint_points(&c.kind).first().and_then(|i| sketch.point(*i))
}

/// The corners of the exact boxes of `component`'s bodies and of those in it, where the design has them.
fn part_corners(s: &Session, component: u64) -> Vec<Vec3> {
    let corners = |b: &cad_geom::Aabb3| {
        let (lo, hi) = (b.min, b.max);
        [lo.x, hi.x].into_iter().flat_map(move |x| [lo.y, hi.y].into_iter().flat_map(move |y| [lo.z, hi.z].map(|z| Vec3::new(x, y, z))))
    };
    if component == 0 {
        // Each placed copy of a part, not only the first.
        let Ok(world) = s.world_state() else { return Vec::new() };
        return world.bodies.iter().filter_map(|b| b.body.exact_bounds().ok()).flat_map(|b| corners(&b)).collect();
    }
    let state = s.model.state();
    let own = state.bodies.iter().filter(|b| s.doc.component_within(s.doc.model_body_component(b), component));
    own.filter_map(|b| Some((b.body.exact_bounds().ok()?, s.doc.body_frame_at(b, &[]).ok()?)))
        .flat_map(|(b, frame)| corners(&b).map(move |p| solidcraft_doc::apply_point(&frame, p)))
        .collect()
}

/// The plane of `plane` in the design's frame, where the model has it now.
fn world_plane(s: &Session, plane: &AnnotationPlane) -> Option<Plane> {
    let found = s.doc.annotation_plane_frame(&s.doc.evaluation_values(), &s.model.state(), plane).ok()?;
    match plane.on {
        PlaneSource::Plane { .. } if plane.component != 0 => solidcraft_doc::map_plane(&s.doc.component_transform(plane.component), &found),
        _ => Some(found),
    }
}

fn sheet<'a>(s: &Session, plane: &'a AnnotationPlane) -> Option<Sheet<'a>> {
    Some(Sheet { plane, now: plane_now(s, plane), world: world_plane(s, plane)? })
}

/// The box of a datum feature lettered `letters`, in millimetres of paper.
pub(super) fn datum_size(standard: Standard, letters: &str) -> Option<Vec2> {
    let label = DatumIdentifier { standard, letters: letters.to_owned() };
    Some(label.layout(Style { text_height_mm: TEXT_HEIGHT_MM }).ok()?.size_mm)
}

/// A frame or datum feature whose layout is `size` big, on what `controls` names, with no place yet.
fn boxed(s: &Session, sheet: &Sheet, kind: KindParam, size: Vec2, controls: &ModelControls) -> Item {
    let (sketch, foot) = (&sheet.now.sketch, if kind == KindParam::Datum { size.x / 2.0 } else { 0.0 });
    let end = match controls {
        ModelControls::Dimension { constraint } => {
            let sized = sketch.constraints.iter().find(|c| c.id == *constraint);
            sized.and_then(|c| sized_point(sketch, c)).map(|p| sheet.world.to_world(p))
        }
        _ => s.doc.resolve_model_controls(&s.model, sheet.plane, controls).1,
    };
    Item {
        sheet: 0,
        kind,
        id: 0,
        dimension: None,
        size: size + Vec2::new(PAD, PAD) * 2.0,
        foot: Vec2::new(PAD + foot, PAD),
        at: Vec2::ZERO,
        end,
        on: element(s, sheet.plane, &sheet.now, controls),
        found: true,
        pinned: false,
        text: String::new(),
    }
}

/// Everything drawn on `sheets`: each plane's dimensions, then its frames, then its datum features.
fn look<'a>(s: &Session, sheets: Vec<Sheet<'a>>) -> Look<'a> {
    let fonts = PaperFonts::new("", "en", true);
    let scale = solidcraft_doc::display_units::unit_scale(&s.doc.units).0;
    let mut items = Vec::new();
    for (index, sheet) in sheets.iter().enumerate() {
        let Sheet { plane, now, .. } = sheet;
        let plane_found = s.doc.annotation_plane_status(&s.model, plane) == Status::Ok;
        let sketch = &now.sketch;
        for (at, c) in sketch.constraints.iter().enumerate().filter(|(_, c)| c.kind.is_dimension()) {
            let Some(place) = text_place(sketch, c, 1.0) else { continue };
            let value = solidcraft_sketch::measure_dimension(sketch, &c.kind).or_else(|| c.kind.value()).unwrap_or_default();
            let text = dimension_text(c, value, scale);
            let size = Vec2::new(value_width(&fonts, &text) + 2.0 * PAD, VALUE_BOX);
            let controls = ModelControls::Dimension { constraint: c.id.clone() };
            items.push(Item {
                sheet: index,
                kind: KindParam::Dimension,
                id: 0,
                dimension: Some((c.id.clone(), at)),
                size,
                foot: size * 0.5,
                at: place,
                end: None,
                on: element(s, plane, now, &controls),
                found: plane_found && !now.is_lost(&c.id),
                pinned: plane.sketch.pinned_places.dimensions.contains(&c.id),
                text,
            });
        }
        let standard = standard_of(s, plane.component);
        let frames = plane.frames.iter().filter_map(|frame| {
            let size = frame_items(&frame.frame(standard)).ok()?.size_mm;
            let text = frame.frame(standard).text().unwrap_or_default();
            Some((KindParam::Frame, frame.id, size, frame.at, &frame.controls, text))
        });
        let datums = plane.datums.iter().filter_map(|datum| {
            let size = datum_size(standard, &datum.letters)?;
            Some((KindParam::Datum, datum.id, size, datum.at, &datum.controls, datum.letters.clone()))
        });
        for (kind, id, size, at, controls, text) in frames.chain(datums) {
            let mut item = boxed(s, sheet, kind, size, controls);
            (item.sheet, item.id, item.at, item.text) = (index, id, at.into(), text);
            item.found = plane_found && reference_status(s, plane, || now, controls) == Status::Ok;
            item.pinned = plane.sketch.pinned_places.items.contains(&id);
            items.push(item);
        }
    }
    let mut components: Vec<u64> = sheets.iter().map(|sheet| sheet.plane.component).collect();
    components.sort_unstable();
    components.dedup();
    if components.contains(&0) {
        components = vec![0];
    }
    let part = components.into_iter().flat_map(|c| part_corners(s, c)).collect();
    Look { sheets, items, part }
}

/// The middle of dimension `c`'s value on its plane, one screen point being `px` long there: its own place,
/// or the one the window gives it.
fn text_place(sketch: &Sketch, c: &Constraint, px: f64) -> Option<Vec2> {
    let frame = solidcraft_sketch::dim_frame_at(sketch, &c.kind, c.text)?;
    let half = Vec2::new(10.0, 4.0) * px;
    let text = c.text.or_else(|| solidcraft_sketch::default_text(&frame, middle(sketch), px, half));
    let text = text.unwrap_or_else(|| solidcraft_sketch::default_text_offset(&frame, px, half));
    Some(solidcraft_sketch::decode_text(&frame, text)).filter(|p| p.is_finite())
}

/// The middle of what `sketch` projects, which an unplaced value keeps away from.
fn middle(sketch: &Sketch) -> Vec2 {
    let centres = solidcraft_sketch::chain_centres(sketch);
    centres.iter().fold(Vec2::ZERO, |all, p| all + *p) * (1.0 / centres.len().max(1) as f64)
}

impl Look<'_> {
    /// How the first plane is looked at for itself.
    fn square(&self) -> Option<Eye<'static>> {
        let outline = self.outline(&Eye::Square(1.0), &self.sheets.first()?.world);
        Some(Eye::Square(square_scale(&outline, self.items.iter().map(|item| item.size))))
    }

    /// The plane seen square on from further away than `eye`, when the part and the annotations that `movable` lets
    /// move, at their `places`, don't all go into the window.
    fn smaller(&self, eye: &Eye, places: &[Vec2], movable: &dyn Fn(usize) -> bool) -> Option<Eye<'static>> {
        let Eye::Square(scale) = eye else { return None };
        let world = &self.sheets.first()?.world;
        let moved = self.items.iter().zip(places).enumerate().filter(|(i, _)| movable(*i));
        let boxes = moved.filter_map(|(_, (item, at))| self.figure(eye, item, *at, false)).flat_map(|p| p.boxes);
        let whole = boxes.fold(self.outline(eye, world), |all, b| all.union(&b));
        let part = self.outline(&Eye::Square(1.0), world).size();
        label_value::smaller_scale(part, whole.size(), WINDOW, *scale, LEAST).map(Eye::Square)
    }

    /// Gives each dimension with no place of its own the one it is drawn at, as `eye` sees it.
    fn unplaced(&mut self, eye: &Eye) {
        let drawn = |item: &Item| {
            let (sketch, c) = self.constraint(item).filter(|(_, c)| c.text.is_none())?;
            let frame = solidcraft_sketch::dim_frame(sketch, &c.kind)?;
            let per = eye.per_paper(&self.sheet(item)?.world, anchor(&frame))?;
            text_place(sketch, c, per * PER_POINT)
        };
        let places: Vec<Option<Vec2>> = self.items.iter().map(drawn).collect();
        for (item, place) in self.items.iter_mut().zip(places) {
            item.at = place.unwrap_or(item.at);
        }
    }

    fn sheet(&self, item: &Item) -> Option<&Sheet<'_>> {
        self.sheets.get(item.sheet)
    }

    fn constraint(&self, item: &Item) -> Option<(&Sketch, &Constraint)> {
        let sketch = &self.sheet(item)?.now.sketch;
        let (_, at) = item.dimension.as_ref()?;
        Some((sketch, sketch.constraints.get(*at)?))
    }

    /// The box of the part as `eye` sees it on `world`.
    fn outline(&self, eye: &Eye, world: &Plane) -> Aabb2 {
        let seen = |points: &mut dyn Iterator<Item = Vec3>| {
            points.filter_map(|p| eye.see(world, p)).fold(Aabb2::EMPTY, |mut all, p| {
                all.add(p);
                all
            })
        };
        let part = seen(&mut self.part.iter().copied());
        // A plane with no solid part: what its annotations are about.
        if part.is_empty() { seen(&mut self.items.iter().filter_map(|i| i.end)) } else { part }
    }

    /// Item `item` as `eye` sees it when its place on its plane is `at`: its box, a dimension's lines (its
    /// extension lines too with `whole`), and its leader.
    fn figure(&self, eye: &Eye, item: &Item, at: Vec2, whole: bool) -> Option<Placed> {
        let sheet = self.sheet(item)?;
        let place = eye.see_on(&sheet.world, at)?;
        let corner = place - item.foot;
        let own = Aabb2 { min: corner, max: corner + item.size };
        let lines = self.constraint(item).and_then(|(sketch, c)| dimension_lines(eye, &sheet.world, sketch, c, item.size, at, whole));
        let end = item.end.and_then(|end| eye.see(&sheet.world, end));
        let leaders: Vec<Leader> = end.map(|to| Leader { from: 0, to }).into_iter().collect();
        Some(layout::placed(&[own], &lines.unwrap_or_default(), &leaders))
    }

    /// What still covers what, with each annotation at its place in `places`, as `eye` sees it.
    fn overlaps(&self, eye: &Eye, places: &[Vec2]) -> Vec<(usize, usize, Covered)> {
        let seen = |item: &Item| self.sheet(item).is_some_and(|sheet| eye.draws(&sheet.world));
        let figures = self.items.iter().zip(places).map(|(item, at)| seen(item).then(|| self.figure(eye, item, *at, false)).flatten());
        let figures: Vec<Option<Placed>> = figures.collect();
        let mut out = Vec::new();
        for (i, a) in figures.iter().enumerate() {
            for (j, b) in figures.iter().enumerate().skip(i + 1) {
                let (Some(a), Some(b)) = (a, b) else { continue };
                let one = layout::covers(a, b, 0.0).map(|what| (what, i, j));
                let other = layout::covers(b, a, 0.0).map(|what| (what, j, i));
                if let Some((what, over, under)) = one.into_iter().chain(other).min() {
                    out.push((over, under, what));
                }
            }
        }
        out
    }
}

/// The lines of dimension `c` with its value, `size` big, in the middle of `at`.
fn dimension_lines(eye: &Eye, world: &Plane, sketch: &Sketch, c: &Constraint, size: Vec2, at: Vec2, whole: bool) -> Option<Vec<[Vec2; 2]>> {
    let plain = solidcraft_sketch::dim_frame(sketch, &c.kind)?;
    let text = solidcraft_sketch::encode_text(&plain, at);
    let frame = solidcraft_sketch::dim_frame_at(sketch, &c.kind, Some(text))?;
    let per = eye.per_paper(world, anchor(&frame))?;
    let reach = solidcraft_sketch::dim_reach(sketch, &c.kind);
    let set = solidcraft_sketch::dim_layout_reaching(&frame, Some(text), per * PER_POINT, size * (0.5 * per), reach);
    let mut out = Vec::new();
    for line in set.lines.iter().skip(if whole { 0 } else { set.extensions }) {
        // An arc in at most sixteen pieces.
        let step = (line.len() / 16).max(1);
        let last = line.len().saturating_sub(1);
        let kept = line.iter().enumerate().filter(|(i, _)| i % step == 0 || *i == last);
        let points: Vec<Vec2> = kept.filter_map(|(_, p)| eye.see_on(world, *p)).collect();
        out.extend(points.windows(2).filter_map(|pair| <[Vec2; 2]>::try_from(pair).ok()));
    }
    Some(out)
}

/// The point a dimension's sizes on screen are taken at.
fn anchor(frame: &DimFrame) -> Vec2 {
    match *frame {
        DimFrame::Linear { p0, p1, .. } => (p0 + p1) * 0.5,
        DimFrame::Radial { center, .. } | DimFrame::ArcLength { center, .. } | DimFrame::HalfAxis { center, .. } => center,
        DimFrame::Angular { vertex, .. } => vertex,
    }
}

/// How many millimetres of paper one on the plane is when the plane is seen square on with the part and
/// its annotations fitted to the window: `outline` is the part's box on the plane, and `sizes` the boxes'.
/// It follows from what there is and not from where it stands, so arranging again changes nothing.
fn square_scale(outline: &Aabb2, sizes: impl Iterator<Item = Vec2>) -> f64 {
    let part = if outline.is_empty() { Vec2::ZERO } else { outline.size() };
    label_value::fitted_scale(part, WINDOW, 0.8, sizes, GAP, PACKED)
}

/// Annotations placed as one: those of one feature that may move, a dimension first.
struct Group {
    members: Vec<usize>,
    /// Those of the same feature that stay.
    mates: Vec<usize>,
}

/// The items `movable` lets move, in groups of one feature on one plane.
fn groups(look: &Look, movable: &dyn Fn(usize) -> bool) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for (index, item) in look.items.iter().enumerate() {
        let same = |g: &&mut Group| {
            let first = g.members.iter().chain(&g.mates).next().and_then(|i| look.items.get(*i));
            // Two dimensions of one feature each keep their own lines.
            first.is_some_and(|first| first.sheet == item.sheet && item.dimension.is_none() && item.on.stands_with(&first.on))
        };
        let group = match out.iter_mut().find(same) {
            Some(group) => group,
            None => {
                out.push(Group { members: Vec::new(), mates: Vec::new() });
                match out.last_mut() {
                    Some(group) => group,
                    None => continue,
                }
            }
        };
        if movable(index) { group.members.push(index) } else { group.mates.push(index) }
    }
    out.retain(|g| !g.members.is_empty());
    out
}

/// The stack with its left edges in line, and with its right ones where that is another one.
fn aligned(boxes: Vec<Aabb2>) -> Vec<Vec<Aabb2>> {
    let right = label_value::right_aligned(&boxes);
    if right == boxes { vec![boxes] } else { vec![boxes, right] }
}

/// The boxes of a stack with `sizes`, from the top down in `order` and with its upper left corner at the origin.
fn stack(sizes: &[Vec2], order: &[usize], right: bool, gap: f64) -> Vec<Aabb2> {
    let mut down = order.iter().filter_map(|i| sizes.get(*i).copied());
    let Some(first) = down.next() else { return Vec::new() };
    let base = Aabb2 { min: Vec2::new(0.0, -first.y), max: Vec2::new(first.x, 0.0) };
    let mut boxes = vec![base];
    boxes.extend(label_value::stacked(&base, &down.collect::<Vec<_>>(), Side::Below, gap));
    if right {
        boxes = label_value::right_aligned(&boxes);
    }
    let by = Vec2::new(-label_value::enclosing(&boxes).min.x, 0.0);
    // In the order of `sizes` again.
    let mut placed: Vec<(usize, Aabb2)> = order.iter().copied().zip(moved(&boxes, by)).collect();
    placed.sort_by_key(|(i, _)| *i);
    placed.into_iter().map(|(_, b)| b).collect()
}

fn moved(boxes: &[Aabb2], by: Vec2) -> Vec<Aabb2> {
    boxes.iter().map(|b| Aabb2 { min: b.min + by, max: b.max + by }).collect()
}

/// Every way a group can stand in the first view: where each member's box is, and how far that is from the
/// best place.
struct Way {
    boxes: Vec<Aabb2>,
    reach: f64,
}

struct Placing<'a> {
    look: &'a Look<'a>,
    eye: &'a Eye<'a>,
    /// Between the boxes of a stack.
    gaps: &'a [f64],
    /// The part of the view no panel is over, when it is a saved one.
    open: Option<Aabb2>,
    field: Field,
    grid: Grid,
}

impl Placing<'_> {
    /// Where the box `whole` can go: round the part and in all that is seen, and along the edges of its open part.
    fn around(&self, whole: &Aabb2, end: Option<Vec2>) -> Vec<Vec2> {
        let mut places = layout::around(&self.field, whole, &self.grid, end);
        if self.open.is_some() {
            let more = layout::around(&Field { within: self.open, ..self.field }, whole, &self.grid, end);
            let more: Vec<Vec2> = more.into_iter().filter(|at| !places.contains(at)).collect();
            places.extend(more);
        }
        places
    }

    fn ways(&self, group: &Group) -> Vec<Way> {
        let gaps = self.gaps.iter().take(if group.members.len() > 1 { self.gaps.len() } else { 1 });
        gaps.flat_map(|gap| {
            // The closest stack is the best one.
            let wider = 4.0 * (gap - STACK_GAP);
            self.ways_with(group, *gap).into_iter().map(move |way| Way { reach: way.reach + wider, ..way })
        })
        .collect()
    }

    /// The ways with `stack_gap` between the boxes of the stack.
    fn ways_with(&self, group: &Group, stack_gap: f64) -> Vec<Way> {
        let Some(first) = group.members.first().and_then(|i| self.look.items.get(*i)) else { return Vec::new() };
        let sizes: Vec<Vec2> = group.members.iter().filter_map(|i| Some(self.look.items.get(*i)?.size)).collect();
        if first.dimension.is_some() {
            return self.dimension_ways(first, sizes.get(1..).unwrap_or_default(), stack_gap).unwrap_or_default();
        }
        // A column from the first down.
        let order: Vec<usize> = (0..sizes.len()).collect();
        let column = stack(&sizes, &order, false, stack_gap);
        let Some(sheet) = self.look.sheet(first) else { return Vec::new() };
        let ends = group.members.iter().map(|i| self.eye.see(&sheet.world, self.look.items.get(*i)?.end?));
        let ends: Vec<Option<Vec2>> = ends.collect();
        let end = ends.first().copied().flatten();
        let whole = label_value::enclosing(&column);
        // Beside what is of the same feature and stays, before anywhere else.
        let mates = group.mates.iter().filter_map(|i| self.look.items.get(*i));
        let mates: Vec<Aabb2> = mates.filter_map(|m| self.look.figure(self.eye, m, m.at, false)).flat_map(|p| p.boxes).collect();
        let mut ways = Vec::new();
        if !mates.is_empty() {
            let beside = label_value::enclosing(&mates);
            for (turn, side) in [Side::Below, Side::Right, Side::Above, Side::Left].into_iter().enumerate() {
                if let [only] = label_value::stacked(&beside, &[whole.size()], side, STACK_GAP).as_slice() {
                    ways.push(Way { boxes: moved(&column, only.min - whole.min), reach: turn as f64 * self.field.gap });
                }
            }
        }
        let further = if mates.is_empty() { 0.0 } else { 20.0 * self.field.gap };
        // Every order has the same box around it.
        for at in self.around(&whole, end) {
            // The one whose leader goes up most steeply on top: so leaders to different spots don't cross.
            let middle = whole.center() + at;
            let from_up = |i: &usize| ends.get(*i).copied().flatten().map_or(0.0, |end| (end - middle).angle_between(Vec2::Y));
            let mut turned = order.clone();
            turned.sort_by(|a, b| from_up(a).total_cmp(&from_up(b)));
            let other = (turned != order).then_some((&turned, 2.0 * self.field.gap));
            for (order, more) in std::iter::once((&order, 0.0)).chain(other) {
                let [left, right] = [false, true].map(|right| stack(&sizes, order, right, stack_gap));
                let right = (left != right).then_some(right);
                let columns = std::iter::once(left).chain(right);
                ways.extend(columns.map(|column| Way { boxes: moved(&column, at), reach: further + more }));
            }
        }
        ways
    }

    /// The ways a dimension's value can stand with `rest` (the sizes of what goes in its stack): in levels
    /// beyond the part for a length, all round it for a diameter, in its sector for an angle.
    fn dimension_ways(&self, item: &Item, rest: &[Vec2], stack_gap: f64) -> Option<Vec<Way>> {
        let sheet = self.look.sheet(item)?;
        let (sketch, c) = self.look.constraint(item)?;
        let (eye, world) = (self.eye, &sheet.world);
        let frame = solidcraft_sketch::dim_frame(sketch, &c.kind)?;
        let per = eye.per_paper(world, anchor(&frame))?;
        let gap = self.field.gap;
        let value = label_value::Value {
            size: item.size,
            rest,
            stack_gap,
            gap,
            past_end: 14.0 * PER_POINT,
            // The part's box on the plane.
            part: self.look.outline(&Eye::Square(1.0), world),
            per,
            levels: self.grid.rings.clamp(3, 24),
        };
        let places: Vec<ValuePlace> = match frame {
            DimFrame::Linear { p0, p1, dir } => value.beside_length([p0, p1], dir),
            DimFrame::HalfAxis { center, dir, len } => {
                [dir, -dir].into_iter().flat_map(|dir| value.beside_length([center, center + dir * len], dir)).collect()
            }
            DimFrame::Radial { center, radius, .. } => {
                let middle = eye.see_on(world, center);
                let mut places = Vec::new();
                for boxes in [Side::Below, Side::Above].into_iter().flat_map(|side| aligned(value.boxes(side))) {
                    let corners = self.around(&label_value::enclosing(&boxes), middle);
                    places.extend(corners.into_iter().filter_map(|corner| {
                        let at = eye.on_plane(world, corner)?;
                        Some(ValuePlace { at, boxes: boxes.clone(), reach: ((at - center).length() - radius).max(0.0) / per })
                    }));
                }
                places
            }
            DimFrame::Angular { vertex, d0, sweep } => {
                let turns = if matches!(c.kind, ConstraintKind::Angle { .. }) { &[1.0, -1.0][..] } else { &[1.0][..] };
                let angles = turns.iter().flat_map(|turn| SHARES.map(|share| (d0 * *turn).angle() + sweep * share));
                angles.flat_map(|angle| value.along_direction(vertex, angle, 48.0 * PER_POINT * per)).collect()
            }
            DimFrame::ArcLength { center, radius, start, sweep } => {
                let angles = SHARES.map(|share| start + sweep * share);
                angles.into_iter().flat_map(|angle| value.along_direction(center, angle, radius + 20.0 * PER_POINT * per)).collect()
            }
        };
        let seen = |place: ValuePlace| {
            let by = eye.see_on(world, place.at)?;
            Some(Way { boxes: place.boxes.iter().map(|b| Aabb2 { min: b.min + by, max: b.max + by }).collect(), reach: place.reach })
        };
        Some(places.into_iter().filter_map(seen).collect())
    }
}

/// Where annotations can go, as the first view sees it.
#[derive(Default)]
struct Room {
    /// What is seen, when they are to stay in it.
    within: Option<Aabb2>,
    /// What lies over it.
    covered: Vec<Aabb2>,
    /// Whether the first view is a saved one and the second the same in its other projection: no panel should be over
    /// them in either.
    saved: bool,
}

/// Where each item goes: as `eyes` (the first before the others) see them, those that `movable` lets move
/// apart from each other and from the rest, in the `room` there is. The place of one that stays is the one it has.
fn places(look: &Look, eyes: &[Eye], room: &Room, movable: &dyn Fn(usize) -> bool) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = look.items.iter().map(|item| item.at).collect();
    let (Some(eye), Some(first)) = (eyes.first(), look.sheets.first()) else { return out };
    let outline = look.outline(eye, &first.world);
    let outline = if outline.is_empty() { Aabb2 { min: Vec2::ZERO, max: Vec2::ZERO } } else { outline };
    let groups = groups(look, movable);
    let sizes = |axis: fn(Vec2) -> f64| look.items.iter().map(move |item| axis(item.size));
    let column = sizes(|s| s.x).fold(0.0, f64::max).min(WINDOW.x / 3.0) + GAP;
    let row = sizes(|s| s.y).fold(0.0, f64::max).min(WINDOW.y / 5.0) + GAP;
    let rings = layout::rings_for(look.items.len(), &outline, column, row).min(24);
    let gaps = if eyes.len() > 1 { &STACK_GAPS[..] } else { &[STACK_GAP][..] };
    let placing = Placing {
        look,
        eye,
        gaps,
        open: room.saved.then_some(OPEN),
        field: Field { outline, within: room.within, gap: GAP },
        grid: Grid { column, row, rings },
    };
    // In perspective a plane goes on to its horizon, and past the viewer: a place that is seen beside the part can
    // be far off it.
    let beside = |world: &Plane| eye.per_paper(world, look.outline(&Eye::Square(1.0), world).center());
    let scales = matches!(eye, Eye::View(..)).then(|| look.sheets.iter().map(|sheet| beside(&sheet.world)).collect::<Vec<_>>());
    let near = |item: &Item, at: Vec2| {
        let Some(own) = scales.as_ref().and_then(|scales| scales.get(item.sheet).copied().flatten()) else { return true };
        look.sheet(item).and_then(|sheet| eye.per_paper(&sheet.world, at)).is_some_and(|per| per <= own * MAX_SCALE && own <= per * MAX_SCALE)
    };
    // Every view's drawing of one annotation, each view's to the side of the last one's, and what its place costs
    // for not being seen in the others.
    let drawn = |item: &Item, at: Vec2| {
        let (mut all, mut unseen) = (Placed::default(), 0.0);
        for (k, eye) in eyes.iter().enumerate() {
            if !look.sheet(item).is_some_and(|sheet| eye.draws(&sheet.world)) {
                continue;
            }
            let Some(one) = look.figure(eye, item, at, true) else {
                unseen += NOT_DRAWN;
                continue;
            };
            if room.saved && k < 2 {
                let out = one.boxes.iter().filter(|b| !(OPEN.contains(b.min) && OPEN.contains(b.max)));
                unseen += NOT_OPEN * out.count() as f64;
            }
            let by = Vec2::new(k as f64 * VIEW_SHIFT, 0.0);
            all.boxes.extend(one.boxes.iter().map(|b| Aabb2 { min: b.min + by, max: b.max + by }));
            all.lines.extend(one.lines.iter().map(|l| l.map(|p| p + by)));
            all.leaders.extend(one.leaders.iter().map(|l| l.map(|p| p + by)));
        }
        (all, unseen)
    };
    let stays = look.items.iter().enumerate().filter(|(i, _)| !movable(*i));
    let mut fixed: Vec<Placed> = stays.map(|(_, item)| drawn(item, item.at).0).collect();
    fixed.extend(room.covered.iter().map(|over| Placed { boxes: vec![*over], ..Placed::default() }));
    // Each way of each group: where its members are on their plane, beside the label's spots.
    let mut offered: Vec<Vec<Vec<Vec2>>> = Vec::new();
    let mut labels = Vec::new();
    for group in &groups {
        let members: Vec<&Item> = group.members.iter().filter_map(|i| look.items.get(*i)).collect();
        let (mut label, mut ats) = (Label::default(), Vec::new());
        for way in placing.ways(group) {
            let on_plane = members.iter().zip(&way.boxes).map(|(item, own)| {
                let at = eye.on_plane(&look.sheet(item)?.world, own.min + item.foot)?;
                // A tenth of a micrometre is enough for a place, and gives a tidy file.
                Some(Vec2::new((at.x * 1e4).round() / 1e4, (at.y * 1e4).round() / 1e4))
            });
            let Some(on_plane) = on_plane.collect::<Option<Vec<Vec2>>>() else { continue };
            if !members.iter().zip(&on_plane).all(|(item, at)| near(item, *at)) {
                continue;
            }
            let (mut spot, mut leaders) = (Spot { reach: way.reach, ..Spot::default() }, Vec::new());
            for (item, at) in members.iter().zip(&on_plane) {
                let (one, unseen) = drawn(item, *at);
                spot.reach += unseen;
                let from = spot.boxes.len();
                leaders.extend(one.leaders.iter().enumerate().map(|(k, [_, to])| Leader { from: from + k, to: *to }));
                spot.boxes.extend(one.boxes);
                spot.lines.extend(one.lines);
            }
            let covered = spot.boxes.iter().enumerate().flat_map(|(i, a)| spot.boxes.iter().skip(i + 1).filter(|b| a.overlaps(b)));
            spot.reach += COVERED * covered.count() as f64;
            // One that a view doesn't draw has fewer.
            if leaders.len() >= label.leaders.len() {
                label.leaders = leaders;
            }
            label.spots.push(spot);
            ats.push(on_plane);
        }
        labels.push(label);
        offered.push(ats);
    }
    let chosen = layout::arrange(&labels, &fixed, &placing.field);
    for ((group, ats), spot) in groups.iter().zip(&offered).zip(chosen) {
        let Some(ats) = spot.and_then(|spot| ats.get(spot)) else { continue };
        for (index, at) in group.members.iter().zip(ats) {
            if let Some(slot) = out.get_mut(*index) {
                *slot = *at;
            }
        }
    }
    out
}

/// The saved views but `chosen` that show one of `sheets`, with their cameras.
fn other_views(s: &Session, chosen: Option<&str>, sheets: &[Sheet]) -> Vec<(String, Camera)> {
    let views = s.doc.named_views.iter().filter(|v| Some(v.name.as_str()) != chosen);
    let cameras = views.map(|v| (v.name.clone(), super::browser::camera_of(v).in_frame(s.doc.view_frame)));
    cameras.filter(|(_, camera)| sheets.iter().any(|sheet| Eye::View(camera, VIEW_WINDOW).draws(&sheet.world))).collect()
}

/// `camera` in its other projection, parallel or perspective. The window shows a saved view in the one it is set to,
/// not in the one the view was saved in.
fn other_projection(camera: &Camera) -> Camera {
    Camera { fov: if camera.fov > 0.0 { 0.0 } else { PERSPECTIVE }, ..*camera }
}

/// What an arrangement gives: the annotations looked at, where each goes, what still covers what, and how
/// often that is so in each other saved view.
struct Arranged<'a> {
    look: Look<'a>,
    movable: Vec<bool>,
    places: Vec<Vec2>,
    overlaps: Vec<(usize, usize, Covered)>,
    others: Vec<(String, usize)>,
}

fn arranged<'a>(
    s: &Session,
    planes: &[&'a AnnotationPlane],
    view: Option<&str>,
    chosen: &dyn Fn(&Item, &AnnotationPlane) -> bool,
) -> Option<Arranged<'a>> {
    let camera = match view {
        Some(name) => Some(super::browser::camera_of(s.doc.named_views.iter().find(|v| v.name == name)?).in_frame(s.doc.view_frame)),
        None => None,
    };
    let sheets = planes.iter().filter_map(|plane| sheet(s, plane));
    let sheets: Vec<Sheet> = sheets.filter(|sheet| camera.as_ref().is_none_or(|c| Eye::View(c, VIEW_WINDOW).draws(&sheet.world))).collect();
    let mut look = look(s, sheets);
    let own = match &camera {
        Some(camera) => Eye::View(camera, VIEW_WINDOW),
        None => look.square()?,
    };
    look.unplaced(&own);
    let free = |item: &Item| item.found && !item.pinned;
    let movable: Vec<bool> = look.items.iter().map(|item| free(item) && look.sheet(item).is_some_and(|sheet| chosen(item, sheet.plane))).collect();
    let moves = |i: usize| movable.get(i).copied().unwrap_or_default();
    // A plane arranged for itself is seen square on, and says nothing of a view.
    let others = if view.is_some() { other_views(s, view, &look.sheets) } else { Vec::new() };
    let other = camera.as_ref().map(other_projection);
    let room = Room { within: view.is_some().then_some(Aabb2 { min: Vec2::ZERO, max: VIEW_WINDOW }), covered: Vec::new(), saved: other.is_some() };
    let mut eyes = vec![own];
    eyes.extend(other.as_ref().map(|other| Eye::View(other, VIEW_WINDOW)));
    let mut tries = vec![eyes.len()];
    if !others.is_empty() && look.items.len() <= MAX_IN_OTHER_VIEWS {
        eyes.extend(others.iter().take(MAX_OTHER_VIEWS).map(|(_, camera)| Eye::View(camera, VIEW_WINDOW)));
        tries.insert(0, eyes.len());
    }
    // The view asked for comes first: what overlaps in it for another's sake is placed for fewer of them, down to it
    // alone.
    let apart = |all: &Vec<Vec2>| look.overlaps(&own, all).is_empty();
    let mut found = tries.iter().filter(|n| **n > 1).filter_map(|n| eyes.get(..*n)).map(|eyes| places(&look, eyes, &room, &moves));
    let found = found.find(apart);
    eyes.truncate(1);
    let mut placed = found.unwrap_or_else(|| places(&look, &eyes, &room, &moves));
    // Someone who looks at all of a plane sees the annotations around the part too: they go into the window with it.
    if look.items.len() <= MAX_FITTED {
        for _ in 0..FITTINGS {
            let Some(smaller) = eyes.first().and_then(|own| look.smaller(own, &placed, &moves)) else { break };
            eyes = vec![smaller];
            placed = places(&look, &eyes, &room, &moves);
        }
    }
    let places = placed;
    let overlaps = eyes.first().map(|own| look.overlaps(own, &places)).unwrap_or_default();
    let others = others.iter().map(|(name, camera)| (name.clone(), look.overlaps(&Eye::View(camera, VIEW_WINDOW), &places).len()));
    let others: Vec<(String, usize)> = others.filter(|(_, count)| *count > 0).collect();
    Some(Arranged { look, movable, places, overlaps, others })
}

fn record(item: &Item) -> CheckedRecord {
    let kind = match item.kind {
        KindParam::Frame => "frame",
        KindParam::Datum => "datum",
        KindParam::Dimension => "dimension",
    };
    let id = item.dimension.as_ref().map_or_else(|| Value::from(item.id), |(id, _)| id.clone().into());
    CheckedRecord { kind: kind.into(), id }
}

fn overlap_result(look: &Look, (over, under, what): (usize, usize, Covered)) -> Option<OverlapResult> {
    let (a, b) = (look.items.get(over)?, look.items.get(under)?);
    let covers = match what {
        Covered::Box => CoversWord::Box,
        Covered::LeaderEnd => CoversWord::LeaderEnd,
        Covered::Line => CoversWord::DimensionLine,
    };
    Some(OverlapResult {
        object: record(a),
        text: a.text.clone(),
        plane: look.sheet(a)?.plane.id,
        covers,
        of: record(b),
        of_text: b.text.clone(),
        of_plane: look.sheet(b)?.plane.id,
    })
}

/// Writes `places` into `annotations` and says which moved.
fn write(annotations: &mut Annotations, arranged: &Arranged) -> (Vec<ArrangedResult>, usize) {
    let (mut out, mut changed) = (Vec::new(), 0);
    for ((item, to), moves) in arranged.look.items.iter().zip(&arranged.places).zip(&arranged.movable) {
        let Some(sheet) = arranged.look.sheet(item).filter(|_| *moves) else { continue };
        let Some(plane) = annotations.plane_mut(sheet.plane.id) else { continue };
        let CheckedRecord { kind, id } = record(item);
        out.push(ArrangedResult { kind, id, plane: plane.id, from: item.at.into(), to: (*to).into() });
        let place: [f64; 2] = (*to).into();
        changed += usize::from(match item.kind {
            KindParam::Frame => plane.frames.iter_mut().find(|f| f.id == item.id).is_some_and(|f| std::mem::replace(&mut f.at, place) != place),
            KindParam::Datum => plane.datums.iter_mut().find(|d| d.id == item.id).is_some_and(|d| std::mem::replace(&mut d.at, place) != place),
            KindParam::Dimension => {
                let text = arranged.look.constraint(item).and_then(|(sketch, c)| solidcraft_sketch::dim_frame(sketch, &c.kind));
                let text = text.map(|frame| solidcraft_sketch::encode_text(&frame, *to));
                let saved = plane.sketch.constraints.iter_mut().find(|c| item.dimension.as_ref().is_some_and(|(id, _)| c.id == *id));
                saved.is_some_and(|c| text.is_some() && std::mem::replace(&mut c.text, text) != text)
            }
        });
    }
    (out, changed)
}

/// A design, its model and what was asked of them.
type Asked = (Weak<Document>, Weak<ModelState>, Value);

/// The last arrangement: what a preview worked out on a copy of the design is what OK takes, without
/// working it out again.
static LAST: Mutex<Option<(Asked, Annotations, ArrangeResult)>> = Mutex::new(None);

/// The last arrangement, when it was asked of the same design in the same way.
fn kept((doc, state, asked): &Asked) -> Option<(Annotations, ArrangeResult)> {
    let last = LAST.lock().ok()?;
    let ((d, m, a), annotations, reply) = last.as_ref()?;
    (d.ptr_eq(doc) && m.ptr_eq(state) && a == asked).then(|| (annotations.clone(), reply.clone()))
}

/// The plane `item` is on.
fn plane_with<'a>(annotations: &'a Annotations, item: &ArrangeItem, cmd: &str) -> Result<&'a AnnotationPlane> {
    match item {
        ArrangeItem::Frame { frame } => {
            annotations.frame(*frame).map(|(plane, _)| plane).ok_or_else(|| bad(cmd, format!("no feature control frame {frame}")))
        }
        ArrangeItem::Datum { datum } => {
            annotations.datum(*datum).map(|(plane, _)| plane).ok_or_else(|| bad(cmd, format!("no datum feature {datum}")))
        }
        ArrangeItem::Dimension { plane, dimension } => {
            let on = annotations.plane(*plane).ok_or_else(|| bad(cmd, format!("no annotation plane {plane}")))?;
            let has = on.sketch.constraints.iter().any(|c| c.id == *dimension && c.kind.is_dimension());
            has.then_some(on).ok_or_else(|| bad(cmd, format!("no dimension `{dimension}` on annotation plane {plane}")))
        }
    }
}

fn pin(s: &mut Session, p: &Value) -> Result<Value> {
    let request: PinParams = crate::schema::read(PIN, p)?;
    let mut probe = s.doc.annotations.clone();
    let mut changed = 0;
    for item in &request.items {
        let id = plane_with(&probe, item, PIN)?.id;
        let Some(plane) = probe.plane_mut(id) else { continue };
        let pinned = &mut plane.sketch.pinned_places;
        changed += usize::from(match (item, request.pinned) {
            (ArrangeItem::Frame { frame: id } | ArrangeItem::Datum { datum: id }, true) => pinned.items.insert(*id),
            (ArrangeItem::Frame { frame: id } | ArrangeItem::Datum { datum: id }, false) => pinned.items.remove(id),
            (ArrangeItem::Dimension { dimension, .. }, true) => pinned.dimensions.insert(dimension.clone()),
            (ArrangeItem::Dimension { dimension, .. }, false) => pinned.dimensions.remove(dimension),
        });
    }
    if changed > 0 {
        s.doc_mut().annotations = probe;
    }
    json(PinResult { pinned: request.pinned, changed })
}

fn arrange(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ArrangeParams = crate::schema::read(ARRANGE, p)?;
    let annotations = &s.doc.annotations;
    if let Some(name) = &request.view
        && !s.doc.named_views.iter().any(|v| v.name == *name)
    {
        return Err(bad(ARRANGE, format!("no saved view `{name}`")));
    }
    let plane_of = |id: u64| annotations.plane(id).ok_or_else(|| bad(ARRANGE, format!("no annotation plane {id}")));
    // What it is about, the planes that is on, and which of their annotations it lets move.
    let mut runs: Vec<Vec<&AnnotationPlane>> = Vec::new();
    let mut chosen: Vec<ArrangeItem> = Vec::new();
    match (&request.plane, &request.view, &request.items) {
        (Some(plane), None, None) => runs.push(vec![plane_of(*plane)?]),
        (None, Some(_), None) => runs.push(annotations.planes.iter().filter(|p| !p.hidden).collect()),
        (None, view, Some(items)) => {
            for item in items {
                let plane = plane_with(annotations, item, ARRANGE)?;
                if view.is_none() && !runs.iter().flatten().any(|p| p.id == plane.id) {
                    runs.push(vec![plane]);
                }
            }
            chosen.clone_from(items);
            if view.is_some() {
                runs.push(annotations.planes.iter().filter(|p| !p.hidden).collect());
            }
        }
        _ => return Err(bad(ARRANGE, "give `plane`, `view` or `items` (with or without a `view`)")),
    }
    let all = request.items.is_none();
    let key = {
        let mut asked = p.clone();
        if let Some(asked) = asked.as_object_mut() {
            asked.remove("dry_run");
        }
        (Arc::downgrade(&s.doc), Arc::downgrade(&s.model.state()), asked)
    };
    if let Some((annotations, mut reply)) = kept(&key) {
        if !request.dry_run && reply.changed > 0 {
            s.doc_mut().annotations = annotations;
        }
        reply.dry_run = request.dry_run;
        return json(reply);
    }
    let is_chosen = |item: &Item, plane: &AnnotationPlane| {
        all || chosen.iter().any(|c| match c {
            ArrangeItem::Frame { frame } => item.kind == KindParam::Frame && item.id == *frame,
            ArrangeItem::Datum { datum } => item.kind == KindParam::Datum && item.id == *datum,
            ArrangeItem::Dimension { plane: on, dimension } => plane.id == *on && item.dimension.as_ref().is_some_and(|(id, _)| id == dimension),
        })
    };
    let mut probe = annotations.clone();
    let mut reply = ArrangeResult { arranged: Vec::new(), changed: 0, overlaps: Vec::new(), other_views: Vec::new(), dry_run: request.dry_run };
    for planes in &runs {
        let Some(arranged) = arranged(s, planes, request.view.as_deref(), &is_chosen) else { continue };
        let (moved, changed) = write(&mut probe, &arranged);
        reply.arranged.extend(moved);
        reply.changed += changed;
        reply.overlaps.extend(arranged.overlaps.iter().filter_map(|o| overlap_result(&arranged.look, *o)));
        reply.other_views.extend(arranged.others.iter().map(|(view, overlaps)| ViewOverlaps { view: view.clone(), overlaps: *overlaps }));
    }
    probe.validate().map_err(|e| bad(ARRANGE, e.to_string()))?;
    if let Ok(mut last) = LAST.lock() {
        *last = Some((key, probe.clone(), reply.clone()));
    }
    if !request.dry_run && reply.changed > 0 {
        s.doc_mut().annotations = probe;
    }
    json(reply)
}

/// The place a new frame or datum feature on `controls` is offered on `plane`: free of what is there, beside
/// what is of the same feature when something is. Its layout is `size` big. With `shown` it is one that is seen,
/// or none.
pub(super) fn free_place(
    s: &Session,
    plane: &AnnotationPlane,
    kind: KindParam,
    size: Vec2,
    controls: &ModelControls,
    shown: Option<&FreePlaceView>,
) -> Option<[f64; 2]> {
    let mut look = look(s, vec![sheet(s, plane)?]);
    let new = look.items.len();
    let item = boxed(s, look.sheets.first()?, kind, size, controls);
    look.items.push(item);
    let eye = match shown {
        Some(shown) => Eye::View(&shown.camera, shown.size),
        None => look.square()?,
    };
    if !eye.draws(&look.sheets.first()?.world) {
        return None;
    }
    look.unplaced(&eye);
    let room = shown.map(|shown| Room { within: Some(shown.open), covered: shown.covered.clone(), saved: false }).unwrap_or_default();
    let at = *places(&look, &[eye], &room, &|i| i == new).get(new)?;
    let seen = |open: Aabb2| {
        let drawn = look.items.get(new).and_then(|item| look.figure(&eye, item, at, false));
        drawn.is_some_and(|drawn| drawn.boxes.iter().all(|b| open.contains(b.min) && open.contains(b.max)))
    };
    room.within.is_none_or(seen).then_some(at.into())
}

/// Where a new annotation goes: on a plane the design has, or on the one `annotation.plane.add` makes for a
/// component's standard view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreePlaceOn {
    Plane(u64),
    View { view: &'static str, component: u64 },
}

/// What the window shows, so that the place offered is one that is seen: in millimetres of paper at the size
/// annotations are drawn there, from its lower-left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct FreePlaceView {
    pub camera: Camera,
    pub size: Vec2,
    /// The part of it no panel is over.
    pub open: Aabb2,
    /// What else is over that, as the tool's own window.
    pub covered: Vec<Aabb2>,
}

/// [`free_place`] for the window's tool: `controls` as `annotation.frame.add` takes it, `size` the box's
/// layout in millimetres of paper.
pub fn annotation_free_place(
    s: &Session,
    on: FreePlaceOn,
    datum: bool,
    size: Vec2,
    controls: &Value,
    shown: Option<&FreePlaceView>,
) -> Option<[f64; 2]> {
    let made;
    let plane = match on {
        FreePlaceOn::Plane(id) => s.doc.annotations.plane(id)?,
        FreePlaceOn::View { view, component } => {
            made = AnnotationPlane {
                id: 0,
                component,
                name: String::new(),
                on: PlaneSource::Plane { plane: PlaneRef::Custom { plane: super::annotation::view_plane(view)? } },
                sketch: Sketch::new(),
                frames: Vec::new(),
                datums: Vec::new(),
                hidden: false,
            };
            &made
        }
    };
    let controls = serde_json::from_value(controls.clone()).ok()?;
    let controls = super::annotation::read_controls(s, &s.doc, plane, &controls, ARRANGE).ok()?;
    free_place(s, plane, if datum { KindParam::Datum } else { KindParam::Frame }, size, &controls, shown)
}

/// Each annotation of `plane` that covers another one or is covered by it with the plane seen square on, all
/// of them where they are now: listed once, at the later of the two.
pub(super) fn advisories(s: &Session, plane: &AnnotationPlane) -> Vec<AdvisoryResult> {
    if plane.frames.len() + plane.datums.len() + plane.sketch.constraints.len() < 2 {
        return Vec::new();
    }
    let Some(sheet) = sheet(s, plane) else { return Vec::new() };
    let mut look = look(s, vec![sheet]);
    let Some(eye) = look.square() else { return Vec::new() };
    look.unplaced(&eye);
    let places: Vec<Vec2> = look.items.iter().map(|item| item.at).collect();
    let mut told: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (over, under, what) in look.overlaps(&eye, &places) {
        let (first, later) = (over.min(under), over.max(under));
        let Some(CheckedRecord { kind, id }) = look.items.get(first).map(record) else { continue };
        let other = format!("{kind} {}", id.as_str().map_or_else(|| id.to_string(), str::to_owned));
        let says = match (what, later == over) {
            (Covered::Box, _) => other,
            (Covered::LeaderEnd, true) => format!("the leader's end of {other}"),
            (Covered::Line, true) => format!("the dimension line of {other}"),
            (Covered::LeaderEnd, false) => format!("{other}, which covers its leader's end"),
            (Covered::Line, false) => format!("{other}, which covers its dimension line"),
        };
        told.entry(later).or_default().push(says);
    }
    let listed = told.into_iter().filter_map(|(index, others)| {
        let rest = others.len().saturating_sub(MAX_NAMED);
        let mut names = others.into_iter().take(MAX_NAMED).collect::<Vec<_>>().join(", ");
        if rest > 0 {
            names.push_str(&format!(" and {rest} more"));
        }
        Some(AdvisoryResult {
            kind: AdvisoryKind::Overlap,
            object: record(look.items.get(index)?),
            plane: plane.id,
            component: plane.component,
            why: format!("seen square to its plane it overlaps {names}"),
            fix: format!("annotation.arrange {{plane: {}}} gives the plane's annotations places apart from each other", plane.id),
        })
    });
    listed.collect()
}

/// What covers another annotation of `plane` when the part and all of them just go into the window.
#[cfg(test)]
pub(super) fn covered_when_all_is_seen(s: &Session, plane: u64) -> usize {
    let mut look = look(s, vec![sheet(s, s.doc.annotations.plane(plane).unwrap()).unwrap()]);
    let mut eye = look.square().unwrap();
    look.unplaced(&eye);
    let places: Vec<Vec2> = look.items.iter().map(|item| item.at).collect();
    for _ in 0..20 {
        eye = look.smaller(&eye, &places, &|_| true).unwrap_or(eye);
    }
    look.overlaps(&eye, &places).len()
}

/// In saved view `view`, as it is saved and in its other projection: how many annotations cover another, how many
/// pairs of leaders cross, and how many boxes aren't in the part of the window that is open.
#[cfg(test)]
pub(super) fn faults_in_view(s: &Session, view: &str) -> [[usize; 3]; 2] {
    let saved = super::browser::camera_of(s.doc.named_views.iter().find(|v| v.name == view).unwrap()).in_frame(s.doc.view_frame);
    let look = look(s, s.doc.annotations.planes.iter().map(|plane| sheet(s, plane).unwrap()).collect());
    let places: Vec<Vec2> = look.items.iter().map(|item| item.at).collect();
    [saved, other_projection(&saved)].map(|camera| {
        let eye = Eye::View(&camera, VIEW_WINDOW);
        let figures: Vec<Option<Placed>> = look.items.iter().map(|item| look.figure(&eye, item, item.at, false)).collect();
        let inside = |b: &Aabb2| OPEN.contains(b.min) && OPEN.contains(b.max);
        let out = figures.iter().filter(|f| !f.as_ref().is_some_and(|f| f.boxes.iter().all(inside))).count();
        let seen: Vec<&Placed> = figures.iter().flatten().collect();
        let pairs = seen.iter().enumerate().flat_map(|(i, a)| seen.iter().skip(i + 1).map(move |b| (a, b)));
        [look.overlaps(&eye, &places).len(), pairs.filter(|(a, b)| layout::leaders_cross(a, b)).count(), out]
    })
}

/// How many pairs of leaders cross on `plane` seen square on.
#[cfg(test)]
pub(super) fn crossing_leaders(s: &Session, plane: u64) -> usize {
    let look = look(s, vec![sheet(s, s.doc.annotations.plane(plane).unwrap()).unwrap()]);
    let eye = look.square().unwrap();
    let figures: Vec<Placed> = look.items.iter().map(|item| look.figure(&eye, item, item.at, false).unwrap()).collect();
    let pairs = figures.iter().enumerate().flat_map(|(i, a)| figures.iter().skip(i + 1).map(move |b| (a, b)));
    pairs.filter(|(a, b)| layout::leaders_cross(a, b)).count()
}
