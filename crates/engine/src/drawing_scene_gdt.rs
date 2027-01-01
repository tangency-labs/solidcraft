//! GD&T on a sheet (#26059): each feature control frame and datum feature of the views drawn, in
//! view-local paper millimetres as the centre marks are ([`super::marks`]), so the sheet moves them
//! with their view. The frame's and the datum box's strokes are #7362's ([`solidcraft_geom::gdt`]); the
//! leader and its arrowhead are the paper leader's ([`Leader`]).
//!
//! - A frame on an edge or a face has a leader from the nearer end of its box to what it controls,
//!   ending in a filled arrowhead. A frame on a size dimension sits by it with no leader.
//! - A datum feature has a leader from the middle of its box's lower side to a filled triangle on
//!   what it is, its base across the leader.
//! - A datum feature on a size dimension has its triangle on the dimension line, at the point of it
//!   nearest its box (#31806).
//! - A lost reference loses only the leader: the frame or box stays where it is, and the drawing
//!   check says why.

use std::collections::BTreeMap;

use solidcraft_doc::display_units::{DecimalMarker, first_digit_decimals, unit_scale};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::{Controls, DatumFeature, FeatureFrame};
use solidcraft_feature_drawing::gdt_leader::{datum_box_point, datum_triangle, foot_on_dimension, foot_on_line};
use solidcraft_feature_drawing::leader::arrow_direction;
use solidcraft_geom::Seg2Geom as _;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::gdt::{self, DatumIdentifier, Style};
use solidcraft_geom::paper::annotate::{ArrowShape, Leader, Terminator};
use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_kernel::api::record::Vec2;

use super::marks::Mark;
use crate::Session;
use crate::drawing_dimension_paper::text_box;
use crate::drawing_view::ViewOnSheet;

/// The lettering height of frames and datum boxes, in millimetres of paper: the drawing's text height
/// (D27), so a frame is 7 mm high.
pub const TEXT_HEIGHT_MM: f64 = 3.5;
/// A leader's line width: thin (ISO 128 line group 0.5).
const LEADER_MM: f64 = 0.25;
/// A frame's arrowhead: 3 mm long, its sides 20° apart.
const ARROW_MM: f64 = 3.0;
const ARROW_ANGLE: f64 = 20.0 * std::f64::consts::PI / 180.0;
/// A datum triangle's height and half its base.
const TRIANGLE_MM: f64 = 2.5;

/// A tolerance as the frame writes it: up to four decimals with no trailing zeros, a point for the
/// decimal sign, and the value it reads as.
pub fn tolerance_text(value: f64) -> gdt::Result<(String, f64)> {
    written(value, DECIMALS)
}

/// The decimals a tolerance is written with.
const DECIMALS: u8 = 4;
/// The last decimal looked at for the first digit of a small length on the model: enough for the
/// smallest tolerance a frame takes (1e-9 mm) in feet.
const MOST_DECIMALS: u8 = 12;

fn written(value: f64, decimals: u8) -> gdt::Result<(String, f64)> {
    let text = format!("{value:.*}", usize::from(decimals));
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text };
    let read = text.parse().map_err(|_| gdt::Invalid("a tolerance is a number"))?;
    Ok((text, read))
}

/// A tolerance or a projected height of `mm` as the model writes it in `units`, the design's length
/// unit, and the value it reads as. In millimetres, and from 0.001 up in any other unit, it reads as on
/// a sheet ([`tolerance_text`]). A smaller one gets the decimals its first two digits need, so 0.14 and
/// 0.15 mm read apart in metres. A sheet rounds it, and leaves out a frame where it rounds to 0: the
/// sheet's check says so, and the model has no such check.
pub fn length_text(mm: f64, units: &str) -> gdt::Result<(String, f64)> {
    let (per_mm, name) = unit_scale(units);
    let value = mm * per_mm;
    let first = if name == "mm" { None } else { first_digit_decimals(value, DECIMALS - 1, MOST_DECIMALS) };
    written(value, first.map_or(DECIMALS, |place| place + 1))
}

/// A frame on the model as #7362 draws it, at its paper size with its lower-left corner at the
/// origin, its numbers in `units`, the design's length unit ([`length_text`]). The view and the tool's
/// preview both draw it so.
pub fn frame_items(frame: &gdt::Frame, units: &str) -> gdt::Result<gdt::Layout> {
    frame.layout(Style { text_height_mm: TEXT_HEIGHT_MM }, |value| length_text(value, units))
}

/// The compartments of a frame on the model as text, in `units`, the design's length unit: for its row
/// in the Browser and for a command that says what the window shows. In millimetres each number has
/// all its digits; in any other unit it reads as the frame does ([`length_text`]).
pub fn frame_cells(frame: &gdt::Frame, units: &str) -> gdt::Result<Vec<String>> {
    if unit_scale(units).1 == "mm" { frame.compartments() } else { frame.formatted_compartments(|value| length_text(value, units)) }
}

/// A frame on a sheet, with its numbers in `units`, a drawing's length unit: a tolerance and a projected
/// height are kept in millimetres, and a sheet writes them in the units its dimensions read in, with
/// its drawing's decimal `marker` ([`Drawing::decimal_marker`]). The sheet and the tool's preview of a
/// frame on it both draw it so.
pub fn frame_items_in(frame: &gdt::Frame, units: &str, marker: DecimalMarker) -> gdt::Result<gdt::Layout> {
    let (per_mm, _) = unit_scale(units);
    frame.layout(Style { text_height_mm: TEXT_HEIGHT_MM }, |value| {
        tolerance_text(value * per_mm).map(|(text, read)| (marker.written(&text).into_owned(), read))
    })
}

fn shifted(items: Vec<Item>, by: Vec2) -> Vec<Item> {
    super::moved(&Group { object: 0, kind: ObjectKind::FeatureFrame, items }, by).items
}

/// The dimension lines of each dimension drawn, by its id, in its view's paper millimetres as the
/// marks are: where a datum feature on a dimension puts its triangle.
pub(super) type DimensionLines = BTreeMap<u64, Vec<Vec<Vec2>>>;

/// Where the leader of `controls` ends on view `view`'s paper, view-local: on a straight edge the
/// point of it nearest `toward` (the box's centre), so the leader drops square to it; on a curved
/// edge its middle; an outline's saved place; on a dimension with `dimension` lines the point of
/// them nearest `toward`; an axis as the rim or outline it was picked by, while it is still a whole
/// round hole's or boss's; none for a dimension without them or a lost reference.
pub(super) fn leader_end(
    s: &Session,
    drawing: &Drawing,
    frame: &ViewFrame,
    controls: &Controls,
    toward: Vec2,
    dimension: Option<&[Vec<Vec2>]>,
) -> Option<Vec2> {
    let point = |c: &Controls| s.doc.resolve_controls(&s.model, drawing, c).1.map(|p| frame.to_paper(p));
    match controls {
        Controls::Face { end, .. } => Some(Vec2::new(end[0], end[1])),
        Controls::Edge { edge, along: None } => {
            let middle = point(controls)?;
            let at = |t: f64| point(&Controls::Edge { edge: edge.clone(), along: Some(t) });
            // Kept off the edge's very ends, where it would read as pointing at the next face.
            Some(at(0.0).zip(at(1.0)).and_then(|(a, b)| foot_on_line(a, b, middle, toward, 0.05)).unwrap_or(middle))
        }
        Controls::Dimension(_) => foot_on_dimension(dimension?, toward),
        // An axis whose hole or boss is no longer whole points at nothing (#35507).
        Controls::Axis(_) => {
            if !matches!(s.doc.resolve_controls(&s.model, drawing, controls).0, Status::Ok) {
                return None;
            }
            leader_end(s, drawing, frame, &controls.surface(), toward, dimension)
        }
        _ => point(controls),
    }
}

/// The point of the box `min`..`max` nearest `to`, on its outline: where a leader leaves it.
fn nearest_side(min: Vec2, max: Vec2, to: Vec2) -> Vec2 {
    let middle_y = (min.y + max.y) / 2.0;
    if to.x < min.x {
        Vec2::new(min.x, middle_y)
    } else if to.x > max.x {
        Vec2::new(max.x, middle_y)
    } else if to.y < min.y {
        Vec2::new(to.x.clamp(min.x, max.x), min.y)
    } else {
        Vec2::new(to.x.clamp(min.x, max.x), max.y)
    }
}

/// Frame `f` of `drawing` laid out as the drawing writes it, and its box's lower-left corner on a view
/// centred at `at`: where [`lay_frame`] draws it and [`text_boxes`] reads its box.
fn placed_frame(s: &Session, drawing: &Drawing, f: &FeatureFrame, at: Vec2) -> std::result::Result<(gdt::Layout, Vec2), String> {
    let standard = drawing.gdt_standard_in_use();
    // The drawing's rules, an axis's included, before the frame's own.
    f.check(standard)?;
    let layout = frame_items_in(&f.frame(standard), s.doc.drawing_units(drawing), drawing.decimal_marker()).map_err(|e| e.0.to_owned())?;
    Ok((layout, Vec2::new(f.at[0], f.at[1]) + at))
}

/// Datum feature `d` laid out in `standard`, and its box's lower-left corner on a view centred at
/// `at` (its own `at` is the middle of the box's lower side), as [`placed_frame`] places a frame.
fn placed_datum(d: &DatumFeature, standard: gdt::Standard, at: Vec2) -> std::result::Result<(gdt::Layout, Vec2), String> {
    let label = DatumIdentifier { standard, letters: d.letters.clone() };
    let layout = label.layout(Style { text_height_mm: TEXT_HEIGHT_MM }).map_err(|e| e.0.to_owned())?;
    let foot = Vec2::new(d.at[0], d.at[1]) + at;
    let corner = foot - Vec2::new(layout.size_mm.x / 2.0, 0.0);
    Ok((layout, corner))
}

/// The box of every frame and datum feature in the views of `frames` that lays out, each with its
/// kind, as [`crate::drawing_dimension_paper::Layout::text_boxes`] has a text's: what a centre style
/// that breaks at text breaks centre marks and lines at. Their leaders are left out.
pub(super) fn text_boxes(s: &Session, drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>) -> Vec<(ObjectKind, [Vec2; 4])> {
    let standard = drawing.gdt_standard_in_use();
    let at = |view: u64| frames.get(&view).map(|(_, at)| *at);
    let feature_frames =
        drawing.feature_frames.iter().filter_map(|f| Some((ObjectKind::FeatureFrame, placed_frame(s, drawing, f, at(f.view)?).ok()?)));
    let datums = drawing.datum_features.iter().filter_map(|d| Some((ObjectKind::DatumFeature, placed_datum(d, standard, at(d.view)?).ok()?)));
    let half = |layout: &gdt::Layout| layout.size_mm * 0.5;
    feature_frames.chain(datums).map(|(kind, (layout, corner))| (kind, text_box(corner + half(&layout), Vec2::X, half(&layout)))).collect()
}

/// A frame or a datum feature laid out: what it draws, and where its parts sit, for a command's
/// `layout`. The sheet draws `items`, so the two can't differ.
pub(crate) struct Laid {
    items: Vec<Item>,
    /// Its box along its lines: lower left and lower right, then upper right and upper left.
    pub corners: [Vec2; 4],
    /// Its leader, from what it marks to its box: none when it has none.
    pub leader: Option<[Vec2; 2]>,
    /// A frame's arrowhead: its tip and the unit direction it points in.
    pub arrow: Option<(Vec2, Vec2)>,
    /// A datum feature's filled triangle: its apex between the two ends of its base.
    pub triangle: Option<[Vec2; 3]>,
}

impl Laid {
    /// A box `min`..`max` drawn by `items`, with no leader.
    fn boxed(items: Vec<Item>, min: Vec2, max: Vec2) -> Laid {
        Laid { items, corners: [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)], leader: None, arrow: None, triangle: None }
    }
}

/// Frame `f` laid out on its view, whose centre is at `at`, or why it can't be drawn.
fn lay_frame(s: &Session, drawing: &Drawing, f: &FeatureFrame, view: &ViewFrame, at: Vec2) -> std::result::Result<Laid, String> {
    let (layout, corner) = placed_frame(s, drawing, f, at)?;
    let mut laid = Laid::boxed(shifted(layout.items, corner), corner, corner + layout.size_mm);
    if let Some(end) = leader_end(s, drawing, view, &f.controls, corner + layout.size_mm * 0.5 - at, None).map(|p| p + at) {
        let start = nearest_side(corner, corner + layout.size_mm, end);
        let terminator = Terminator::Arrow { shape: ArrowShape::Filled, length_mm: ARROW_MM, angle: ARROW_ANGLE };
        // A frame on top of what it controls takes no leader: one shorter than its arrowhead is refused.
        if let Ok(leader) = (Leader { points: vec![end, start], landing_mm: None, terminator, width_mm: LEADER_MM }).items() {
            laid.items.extend(leader);
            laid.leader = Some([end, start]);
            laid.arrow = arrow_direction(end, start).map(|points| (end, points));
        }
    }
    Ok(laid)
}

/// Datum feature `d` laid out on its view, whose centre is at `at`, or why it can't be drawn: `lines`
/// are the dimension lines of the dimension it is on, when it is on one that is drawn.
fn lay_datum(
    s: &Session,
    drawing: &Drawing,
    d: &DatumFeature,
    view: &ViewFrame,
    at: Vec2,
    lines: Option<&[Vec<Vec2>]>,
) -> std::result::Result<Laid, String> {
    let (layout, corner) = placed_datum(d, drawing.gdt_standard_in_use(), at)?;
    let mut laid = Laid::boxed(shifted(layout.items, corner), corner, corner + layout.size_mm);
    if let Some(end) = leader_end(s, drawing, view, &d.controls, corner + layout.size_mm * 0.5 - at, lines).map(|p| p + at) {
        let start = datum_box_point(corner, corner + layout.size_mm, end, nearest_side(corner, corner + layout.size_mm, end), TRIANGLE_MM);
        if let Some(items) = datum_triangle(end, start, TRIANGLE_MM, LEADER_MM) {
            laid.leader = Some([end, start]);
            laid.triangle = items.iter().find_map(|item| match item {
                Item::Fill { region } => match region.outer.segs.as_slice() {
                    [a, b, c] => Some([a.start(), b.start(), c.start()]),
                    _ => None,
                },
                _ => None,
            });
            laid.items.extend(items);
        }
    }
    Ok(laid)
}

/// Frame `f` of `drawing` as its sheet draws it, from the centre of its view, which stands on the
/// sheet as `on` says: for a command's `layout`. Or why the sheet leaves it out.
pub(crate) fn frame_on_sheet(s: &Session, drawing: &Drawing, f: &FeatureFrame, on: &ViewOnSheet) -> std::result::Result<Laid, String> {
    fits(lay_frame(s, drawing, f, &on.frame, Vec2::ZERO)?, ObjectKind::FeatureFrame, on)
}

/// [`frame_on_sheet`] for datum feature `d`, on a dimension drawn with the dimension `lines`.
pub(crate) fn datum_on_sheet(
    s: &Session,
    drawing: &Drawing,
    d: &DatumFeature,
    on: &ViewOnSheet,
    lines: Option<&[Vec<Vec2>]>,
) -> std::result::Result<Laid, String> {
    fits(lay_datum(s, drawing, d, &on.frame, Vec2::ZERO, lines)?, ObjectKind::DatumFeature, on)
}

/// `laid` when it passes the paper scene's checks alone on its sheet, as a sheet takes it.
fn fits(laid: Laid, kind: ObjectKind, on: &ViewOnSheet) -> std::result::Result<Laid, String> {
    let group = super::moved(&Group { object: 0, kind, items: laid.items.clone() }, on.centre);
    Scene::new(on.size, vec![group]).validate().map_err(|e| e.to_string())?;
    Ok(laid)
}

/// Every frame and datum feature in the views of `frames`, by kind then id.
pub(super) fn groups(s: &Session, drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>, dimensions: &DimensionLines) -> Vec<Mark> {
    let mut out = Vec::new();
    for f in &drawing.feature_frames {
        let Some((view, at)) = frames.get(&f.view) else { continue };
        out.push(mark(f.id, f.view, ObjectKind::FeatureFrame, lay_frame(s, drawing, f, view, *at)));
    }
    for d in &drawing.datum_features {
        let Some((view, at)) = frames.get(&d.view) else { continue };
        let lines = d.controls.dimension().and_then(|id| dimensions.get(&id)).map(Vec::as_slice);
        out.push(mark(d.id, d.view, ObjectKind::DatumFeature, lay_datum(s, drawing, d, view, *at, lines)));
    }
    out
}

fn mark(object: u64, view: u64, kind: ObjectKind, result: std::result::Result<Laid, String>) -> Mark {
    match result {
        Ok(laid) => Mark {
            object,
            view,
            kind,
            group: Some(Group { object, kind, items: laid.items }),
            why: None,
            fonts: Vec::new(),
            pending: false,
            rim: None,
        },
        Err(why) => Mark { object, view, kind, group: None, why: Some(why), fonts: Vec::new(), pending: false, rim: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tolerance_is_written_with_no_trailing_zeros() {
        assert_eq!(tolerance_text(0.05).unwrap(), ("0.05".into(), 0.05));
        assert_eq!(tolerance_text(1.0).unwrap(), ("1".into(), 1.0));
        assert_eq!(tolerance_text(0.0).unwrap(), ("0".into(), 0.0));
        assert_eq!(tolerance_text(0.00001).unwrap().1, 0.0, "below the fourth decimal it reads as 0, which the frame refuses");
    }

    /// #46383: on the model a length reads as on a sheet in the same unit, and one under 0.001 shows its
    /// first two digits, where a sheet's four decimals round it. Millimetres stay as they were.
    #[test]
    fn a_length_on_the_model_reads_in_the_designs_unit() {
        let text = |mm: f64, units: &str| length_text(mm, units).unwrap().0;
        assert_eq!([text(0.254, "in"), text(0.1, "in"), text(12.7, "in"), text(0.0, "in")], ["0.01", "0.0039", "0.5", "0"]);
        assert_eq!([text(0.1, "cm"), text(0.1, "m"), text(0.1, "ft")], ["0.01", "0.0001", "0.00033"]);
        assert_eq!([text(0.14, "m"), text(0.15, "m"), text(0.25, "m")], ["0.00014", "0.00015", "0.00025"]);
        assert_eq!([text(0.00635, "in"), text(0.002, "in"), text(0.001, "in")], ["0.00025", "0.000079", "0.000039"]);
        assert_eq!(text(1e-9, "ft"), "0.0000000000033");
        for mm in [0.1, 0.05, 0.12345, 0.00001] {
            assert_eq!(length_text(mm, "mm").unwrap(), tolerance_text(mm).unwrap());
        }
    }

    #[test]
    fn a_leader_leaves_the_side_nearest_its_end() {
        let (min, max) = (Vec2::new(0.0, 0.0), Vec2::new(20.0, 7.0));
        assert_eq!(nearest_side(min, max, Vec2::new(-10.0, 0.0)), Vec2::new(0.0, 3.5));
        assert_eq!(nearest_side(min, max, Vec2::new(30.0, 50.0)), Vec2::new(20.0, 3.5));
        assert_eq!(nearest_side(min, max, Vec2::new(5.0, -9.0)), Vec2::new(5.0, 0.0));
        assert_eq!(nearest_side(min, max, Vec2::new(5.0, 9.0)), Vec2::new(5.0, 7.0));
    }
}
