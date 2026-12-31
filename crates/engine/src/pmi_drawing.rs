//! Model annotations as they are drawn, for a STEP export: each datum, frame and dimension as lines
//! and filled areas on its annotation plane, with its leader and what ends it, as the view shows it
//! ([`solidcraft_geom::gdt`]'s frames and datum boxes, [`solidcraft_sketch::dim_layout_sized`]'s
//! dimensions). `solidcraft-io` ties each to its record and to the faces it is about.
//!
//! In the view an annotation keeps its size on screen. A file has no screen, so all of them are
//! drawn in one lettering height on the part, which follows the part's size unless it is given.
//! Numbers are millimetres and degrees, as the records of the file are.

use std::collections::BTreeMap;

use solidcraft_doc::annotations::{Annotations, ModelControls, PlaneSource, annotated_face_match};
use solidcraft_doc::model_ref::ModelFace;
use solidcraft_doc::sketch_pmi::SketchPmi;
use solidcraft_doc::{Mat, ModelState, map_plane};
use solidcraft_feature_drawing::gdt_leader::{datum_box_point, datum_triangle};
use solidcraft_geom::gdt::{self, Characteristic, DatumIdentifier, Standard, Style};
use solidcraft_geom::paper::Item;
use solidcraft_geom::paper::annotate::{ArrowShape, Leader, Terminator};
use solidcraft_geom::{PlaneGeom as _, Region2Geom as _, Seg2Geom as _};
use solidcraft_io::{PmiDrawings, PmiKey};
use solidcraft_kernel::{PmiCallout, PmiMarks};
use solidcraft_sketch::{Constraint, ConstraintKind, DimFrame, DimSizes, DimText, DimensionRole, Sketch};

use cad_values::{Plane, Vec2, Vec3};

use crate::Session;
use crate::drawing_scene::gdt::{ARROW_ANGLE, ARROW_MM, LEADER_MM, TEXT_HEIGHT_MM, TRIANGLE_MM, nearest_side, tolerance_text};

/// The lettering heights one is chosen from, over a power of ten: ISO 3098's series.
const HEIGHTS: [f64; 7] = [1.0, 1.4, 1.8, 2.5, 3.5, 5.0, 7.0];
/// The lettering height over the part's longest side, at most.
const HEIGHT_PER_SIDE: f64 = 0.025;
/// The lettering heights a file may be asked for, mm.
pub(crate) const TEXT_HEIGHTS: std::ops::RangeInclusive<f64> = 0.05..=1000.0;
/// How far a curve's chords may lie off it, over the lettering height.
const CHORDS: f64 = 0.01;
/// How far off its plane a leader's end counts as on it, mm.
const ON_PLANE: f64 = 1e-6;
/// The dot that ends a leader on a face, at [`TEXT_HEIGHT_MM`].
const DOT_MM: f64 = 1.1;
/// The room between an exact dimension's text and the box round it, at [`TEXT_HEIGHT_MM`].
const BOX_PAD_MM: f64 = 1.0;
/// A dimension's sizes at [`TEXT_HEIGHT_MM`]: a sheet's, with level text in a break of its line as the
/// view has it.
const DIMENSION: DimSizes = DimSizes { arrow: ARROW_MM, gap: 1.0, overshoot: 2.0, offset: 10.0, above: false };

/// The lettering height for annotations on a part whose longest side is `side` mm.
pub(crate) fn text_height(side: f64) -> f64 {
    let most = side * HEIGHT_PER_SIDE;
    if !most.is_finite() {
        return TEXT_HEIGHT_MM;
    }
    let (least, highest) = (*TEXT_HEIGHTS.start(), *TEXT_HEIGHTS.end());
    let series = [0.01, 0.1, 1.0, 10.0, 100.0].into_iter().flat_map(|decade| HEIGHTS.map(|h| h * decade));
    series.take_while(|h| *h <= most).last().unwrap_or(least).clamp(least, highest)
}

/// What ends a leader on what it points at.
#[derive(Clone, Copy)]
enum Tip {
    /// A datum's triangle, standing on it.
    Datum,
    /// A dot, on a face.
    Dot,
    Arrow,
}

fn arrow(scale: f64) -> Terminator {
    Terminator::Arrow { shape: ArrowShape::Filled, length_mm: ARROW_MM * scale, angle: ARROW_ANGLE }
}

/// Marks on `plane`, `items` drawn `scale` times as large from `at`, each curve in chords.
struct Marks {
    marks: PmiMarks,
    chords: f64,
}

impl Marks {
    fn on(plane: Plane, height: f64) -> Marks {
        Marks { marks: PmiMarks { plane, lines: Vec::new(), areas: Vec::new() }, chords: height * CHORDS }
    }

    fn add(&mut self, items: &[Item], at: Vec2, scale: f64) {
        let place = |p: Vec2| at + p * scale;
        let chords = self.chords / scale;
        for item in items {
            match item {
                Item::Stroke { path, .. } => {
                    let mut line: Vec<Vec2> = Vec::new();
                    for segment in path {
                        // Each segment starts where the one before ends.
                        let points = segment.polyline(chords);
                        line.extend(points.into_iter().skip(usize::from(!line.is_empty())).map(place));
                    }
                    self.marks.lines.push(line);
                }
                Item::Fill { region } => self.marks.areas.extend(region.triangulate(chords).into_iter().map(|t| t.map(place))),
                // No frame, datum box or leader has either.
                Item::Text(_) | Item::Picture(_) => {}
            }
        }
    }
}

/// A leader from `from` to `to` ending in `tip`, at `scale` times a sheet's sizes. One too short for
/// what ends it is a plain line.
fn leader(from: Vec2, to: Vec2, tip: Tip, scale: f64) -> Vec<Item> {
    let width_mm = LEADER_MM * scale;
    let line = |terminator| Leader { points: vec![to, from], landing_mm: None, terminator, width_mm }.items();
    let ended = match tip {
        Tip::Datum => return datum_triangle(to, from, TRIANGLE_MM * scale, width_mm).unwrap_or_default(),
        Tip::Dot => line(Terminator::Dot { diameter_mm: DOT_MM * scale }),
        Tip::Arrow => line(arrow(scale)),
    };
    ended.or_else(|_| line(Terminator::None)).unwrap_or_default()
}

/// A frame or a datum box laid out as `layout`, its lower-left corner at `corner` of `plane`, with its
/// leader to `end`, which may lie off the plane: then the leader has a plane of its own.
fn boxed(plane: Plane, layout: &gdt::Layout, corner: Vec2, end: Option<Vec3>, tip: Tip, height: f64) -> Vec<PmiMarks> {
    let scale = height / TEXT_HEIGHT_MM;
    let mut main = Marks::on(plane, height);
    main.add(&layout.items, corner, scale);
    let mut own = None;
    if let Some(end) = end {
        let (min, max) = (corner, corner + layout.size_mm * scale);
        let foot = plane.to_local(end);
        let side = nearest_side(min, max, foot);
        if plane.height(end).abs() > ON_PLANE {
            let start = plane.to_world(side);
            // The leader is the x of its own plane. The plane's other direction is the annotation's x
            // or y, the one the leader runs less along, so an arrowhead is seen from where the text is read.
            let run = foot - side;
            let across = if run.x.abs() > run.y.abs() { [plane.y, plane.x] } else { [plane.x, plane.y] };
            if let Some(place) = across.into_iter().find_map(|y| Plane::new(start, end - start, y)) {
                let mut marks = Marks::on(place, height);
                marks.add(&leader(Vec2::ZERO, place.to_local(end), tip, scale), Vec2::ZERO, 1.0);
                own = Some(marks.marks);
            }
        } else if !(min.x <= foot.x && foot.x <= max.x && min.y <= foot.y && foot.y <= max.y) {
            let from = if matches!(tip, Tip::Datum) { datum_box_point(min, max, foot, side, TRIANGLE_MM * scale) } else { side };
            main.add(&leader(from, foot, tip, scale), Vec2::ZERO, 1.0);
        }
    }
    std::iter::once(main.marks).chain(own).filter(|m| !(m.lines.is_empty() && m.areas.is_empty())).collect()
}

/// The words the recommended practice names a frame's drawing by.
fn frame_kind(c: Characteristic, on_size: bool) -> &'static str {
    match c {
        Characteristic::Straightness => "straightness",
        Characteristic::Flatness => "flatness",
        Characteristic::Roundness => "roundness",
        Characteristic::Cylindricity => "cylindricity",
        Characteristic::LineProfile => "profile of line",
        Characteristic::SurfaceProfile => "profile of surface",
        Characteristic::Parallelism => "parallelism",
        Characteristic::Perpendicularity => "perpendicularity",
        Characteristic::Angularity => "angularity",
        Characteristic::Position => "position",
        Characteristic::Concentricity if on_size => "coaxiality",
        Characteristic::Concentricity => "concentricity",
        Characteristic::Symmetry => "symmetry",
        Characteristic::CircularRunout => "circular runout",
        Characteristic::TotalRunout => "total runout",
    }
}

fn dimension_kind(k: &ConstraintKind) -> &'static str {
    match k {
        ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => "diameter dimension",
        ConstraintKind::Radius { .. } => "radial dimension",
        ConstraintKind::ArcLength { .. } => "curve dimension",
        k if k.is_angle() => "angular dimension",
        _ => "linear dimension",
    }
}

/// `text` with a degree sign after each of its numbers.
fn degrees(text: &str) -> String {
    let mut out = String::new();
    let mut number = false;
    for c in text.chars() {
        let digit = c.is_ascii_digit() || c == '.';
        if number && !digit {
            out.push('°');
        }
        number = digit;
        out.push(c);
    }
    if number {
        out.push('°');
    }
    out
}

/// What dimension `c` says, without the box round an exact one: `4× ⌀10 ±0.1`, `(45°)`.
fn dimension_text(c: &Constraint, standard: Standard) -> Result<String, String> {
    let value = c.kind.value().filter(|v| v.is_finite()).ok_or_else(|| "it has no value".to_owned())?;
    // A sketch gives a value a sign for the way it runs; a dimension reads without it, as its record does.
    let shown = value.abs();
    let angle = c.kind.is_angle();
    let of = |v: f64| if angle { v.to_degrees() } else { v };
    let (number, _) = tolerance_text(of(shown)).map_err(|e| e.0.to_owned())?;
    let tolerance = c.tolerance.as_ref().map(|t| t.beside(value, shown).suffix(of)).unwrap_or_default();
    let mark = match c.kind {
        ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => "⌀",
        ConstraintKind::Radius { .. } => "R",
        _ => "",
    };
    let times = if standard == Standard::AsmeY14_5_2018 { 'X' } else { '×' };
    let count = c.count.filter(|n| *n > 1).map(|n| format!("{n}{times} ")).unwrap_or_default();
    let mut text = format!("{mark}{number}{tolerance}");
    if angle {
        text = degrees(&text);
    }
    Ok(match c.role {
        DimensionRole::Auxiliary => format!("({count}{text})"),
        DimensionRole::Normal | DimensionRole::Exact => format!("{count}{text}"),
    })
}

/// Dimension `c` of `sketch` drawn on `plane`.
fn dimension(sketch: &Sketch, c: &Constraint, plane: Plane, standard: Standard, height: f64) -> Result<PmiCallout, String> {
    let scale = height / TEXT_HEIGHT_MM;
    let frame: DimFrame = solidcraft_sketch::dim_frame_at(sketch, &c.kind, c.text).ok_or_else(|| "it has nothing to be drawn between".to_owned())?;
    let text = dimension_text(c, standard)?;
    let layout = gdt::words(&text, standard, Style { text_height_mm: TEXT_HEIGHT_MM }).map_err(|e| e.0.to_owned())?;
    let words = layout.size_mm * (0.5 * scale);
    let exact = c.role == DimensionRole::Exact;
    let half = if exact { words + Vec2::new(1.0, 1.0) * (BOX_PAD_MM * scale) } else { words };
    let sizes = DimSizes {
        arrow: DIMENSION.arrow * scale,
        gap: DIMENSION.gap * scale,
        overshoot: DIMENSION.overshoot * scale,
        offset: DIMENSION.offset * scale,
        ..DIMENSION
    };
    // One without a place of its own is away from the middle of the geometry it measures, as in the view.
    let centres = solidcraft_sketch::chain_centres(sketch);
    let middle = centres.iter().fold(Vec2::ZERO, |sum, p| sum + *p) * (1.0 / centres.len().max(1) as f64);
    let at = c.text.or_else(|| solidcraft_sketch::default_text(&frame, middle, sizes.offset / 22.0, half));
    let laid = solidcraft_sketch::dim_layout_sized(
        &frame,
        at.map_or(DimText::Default, DimText::At),
        &sizes,
        half,
        solidcraft_sketch::dim_reach(sketch, &c.kind),
    );
    let mut marks = Marks::on(plane, height);
    marks.add(&layout.items, laid.text - words, scale);
    if exact {
        let (min, max) = (laid.text - half, laid.text + half);
        marks.marks.lines.push(vec![min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y), min]);
    }
    for (tip, dir) in &laid.arrows {
        let (items, _) = arrow(scale).place(*tip, *tip - *dir * sizes.arrow, LEADER_MM * scale).map_err(|e| e.0.to_owned())?;
        marks.add(&items, Vec2::ZERO, 1.0);
    }
    marks.marks.lines.extend(laid.lines.into_iter().filter(|line| line.len() > 1));
    Ok(callout(format!("dimension {}", c.id), dimension_kind(&c.kind), format!("DIM\\w{text}"), vec![marks.marks], height))
}

fn callout(name: String, kind: &str, text: String, marks: Vec<PmiMarks>, height: f64) -> PmiCallout {
    PmiCallout { name, kind: kind.to_owned(), text, width_mm: height / 10.0, marks, shows: None, items: Vec::new() }
}

/// The point of the feature that size dimension `constraint` of `sketch` sizes: a circle's centre, or
/// the dimension's first point.
fn sized_point(sketch: &Sketch, constraint: &str) -> Option<Vec2> {
    let c = sketch.constraints.iter().find(|c| c.id == constraint)?;
    sketch.constraint_points(&c.kind).first().and_then(|i| sketch.point(*i))
}

/// The point of `face` of the bodies `written` that a leader to it ends on: `at`, where it was picked,
/// or the nearest one of the face when it has since moved or changed.
fn point_of(written: &ModelState, face: &ModelFace, at: Vec3) -> Vec3 {
    let body = written.bodies.iter().find(|b| b.name == face.body && b.feature == face.origin_feature);
    let found = body.and_then(|b| b.body.closest_to_point(&[annotated_face_match(b, &face.name)?.0], &[], [at.x, at.y, at.z]).ok()?);
    found.filter(|on| on.distance > ON_PLANE).map_or(at, |on| Vec3::new(on.to[0], on.to[1], on.to[2]))
}

/// Where component `component`'s own frame stands, as the view places its sketches and planes.
fn component_frame(s: &Session, component: u64) -> Mat {
    if component == s.active_component { s.active_component_frame() } else { s.placed_document().component_transform(component) }
}

/// Every annotation of `now` (the planes as the model has them) and sketch dimension of `sketches`
/// drawn in lettering `height` mm high, or why it can't be. `written` has the bodies as the file will.
pub(crate) fn drawings(s: &Session, written: &ModelState, now: &Annotations, sketches: &[SketchPmi], height: f64) -> PmiDrawings {
    let mut out = BTreeMap::new();
    let doc = &s.doc;
    let state = s.model.state();
    let vals = if now.planes.is_empty() { Default::default() } else { doc.evaluation_values() };
    let style = Style { text_height_mm: TEXT_HEIGHT_MM };
    let placed = |component: u64, plane: &Plane| {
        if component == 0 { Some(*plane) } else { map_plane(&component_frame(s, component), plane) }
    };
    for plane in &now.planes {
        let standard = now.standard_in_use(plane.component, &doc.units);
        // A face's plane is kept where the face is in the design, another in its component's frame.
        let frame = doc.annotation_plane_frame(&vals, &state, plane).ok().and_then(|f| match plane.on {
            PlaneSource::Face { .. } => Some(f),
            PlaneSource::Plane { .. } => placed(plane.component, &f),
        });
        let lost = || format!("its annotation plane {} is gone", plane.name);
        let boxed = |controls: &ModelControls, layout: gdt::Result<gdt::Layout>, at: [f64; 2], datum: bool| {
            let frame = frame.ok_or_else(lost)?;
            let layout = layout.map_err(|e| e.0.to_owned())?;
            let end = match controls {
                ModelControls::Dimension { constraint } => sized_point(&plane.sketch, constraint).map(|p| frame.to_world(p)),
                ModelControls::Face { face, at } => Some(point_of(written, face, *at)),
                ModelControls::Edge { edge, along } => doc.edge_along(&s.model, edge, *along).1,
            };
            let tip = match controls {
                _ if datum => Tip::Datum,
                ModelControls::Face { .. } => Tip::Dot,
                _ => Tip::Arrow,
            };
            // A datum's place is the middle of its box's lower side, a frame's its lower-left corner.
            let half_width = if datum { layout.size_mm.x * height / TEXT_HEIGHT_MM / 2.0 } else { 0.0 };
            let corner = Vec2::new(at[0], at[1]) - Vec2::new(half_width, 0.0);
            Ok::<_, String>(boxed(frame, &layout, corner, end, tip, height))
        };
        for d in &plane.datums {
            let layout = DatumIdentifier { standard, letters: d.letters.clone() }.layout(style);
            let drawn = boxed(&d.controls, layout, d.at, true)
                .map(|marks| callout(format!("datum {}", d.letters), "datum", format!("DTM\\w{}", d.letters), marks, height));
            out.insert(PmiKey::Datum(d.id), drawn);
        }
        for f in &plane.frames {
            let frame = f.frame(standard);
            let kind = frame_kind(f.characteristic, matches!(f.controls, ModelControls::Dimension { .. }));
            let drawn = boxed(&f.controls, frame.layout(style, tolerance_text), f.at, false).and_then(|marks| {
                let cells = frame.formatted_compartments(tolerance_text).map_err(|e| e.0.to_owned())?;
                let text = cells.iter().fold("FCF".to_owned(), |text, cell| format!("{text}\\w{cell}"));
                Ok(callout(format!("{kind} {}", f.id), kind, text, marks, height))
            });
            out.insert(PmiKey::Frame(f.id), drawn);
        }
        for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
            let drawn = frame.ok_or_else(lost).and_then(|frame| dimension(&plane.sketch, c, frame, standard, height));
            out.insert(PmiKey::Dimension { plane: plane.id, dimension: c.id.clone() }, drawn);
        }
    }
    for of in sketches {
        let standard = now.standard_in_use(of.component, &doc.units);
        let drawn = state
            .sketch(of.sketch)
            .and_then(|solved| Some((solved, placed(of.component, &solved.plane)?)))
            .ok_or_else(|| format!("sketch {} is not in the model now", of.name))
            .and_then(|(solved, plane)| dimension(&solved.sketch, &of.dimension, plane, standard, height));
        out.insert(PmiKey::SketchDimension { sketch: of.sketch, dimension: of.dimension.id.clone() }, drawn);
    }
    // One bad drawing must not cost the file: the writer refuses what has no place.
    out.into_iter().map(|(key, drawn)| (key, drawn.and_then(|c| if sound(&c) { Ok(c) } else { Err("it has no drawing here".to_owned()) }))).collect()
}

/// Whether every point of `callout` is a place, and each set of its marks has something to show: a line,
/// or a filled area alone, as the triangle of a short datum leader is.
fn sound(callout: &PmiCallout) -> bool {
    let finite = |p: &Vec2| p.x.is_finite() && p.y.is_finite();
    !callout.marks.is_empty()
        && callout.marks.iter().all(|m| {
            let run = |p: &[Vec2]| p[1] - p[0];
            let length = |line: &[Vec2]| line.windows(2).map(run).any(|d| d.x.abs().max(d.y.abs()) > 1e-5);
            let shows = m.lines.iter().any(|line| length(line)) || m.areas.iter().any(|area| length(area));
            m.lines.iter().flatten().all(finite) && m.areas.iter().flatten().all(finite) && shows
        })
}

#[cfg(test)]
#[path = "pmi_drawing_tests.rs"]
mod tests;
