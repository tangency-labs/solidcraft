use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use serde_json::json;

use super::*;
use cad_values::{Loop2, MAX_BEZIER_CTRL};

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn line(a: Vec2, b: Vec2) -> Seg2 {
    Seg2::Line { a, b }
}

fn stroke(path: Vec<Seg2>, closed: bool, width_mm: f64) -> Item {
    Item::Stroke { path, closed, width_mm, pattern: None }
}

fn fill(outer: Loop2, holes: Vec<Loop2>) -> Item {
    Item::Fill { region: Region2 { outer, holes } }
}

/// Anticlockwise from `min`.
fn rectangle(min: Vec2, max: Vec2) -> Loop2 {
    Loop2::polygon(&[min, p(max.x, min.y), max, p(min.x, max.y)])
}

/// An A3 landscape sheet with one object's items.
fn sheet(items: Vec<Item>) -> Scene {
    Scene::new(p(420.0, 297.0), vec![Group { object: 1, kind: ObjectKind::DrawingBorder, items }])
}

fn open(path: Vec<Seg2>) -> Scene {
    sheet(vec![stroke(path, false, 0.35)])
}

fn closed(path: Vec<Seg2>) -> Scene {
    sheet(vec![stroke(path, true, 0.35)])
}

/// ISO 5457's drawing border on an A3 landscape sheet, and the two trimming rectangles at its
/// lower-left corner, by hand.
fn a3() -> Scene {
    sheet(vec![
        stroke(rectangle(p(20.0, 10.0), p(410.0, 287.0)).segs, true, 0.7),
        fill(rectangle(p(0.0, 0.0), p(10.0, 5.0)), vec![]),
        fill(rectangle(p(0.0, 0.0), p(5.0, 10.0)), vec![]),
    ])
}

#[test]
fn an_a3_drawing_border_and_its_trimming_marks_validate_and_round_trip() {
    let scene = a3();
    scene.validate().unwrap();
    let value = serde_json::to_value(&scene).unwrap();
    assert_eq!(value["size_mm"], json!([420.0, 297.0]));
    let group = &value["groups"][0];
    assert_eq!(group["object"], json!(1));
    assert_eq!(group["kind"], "drawing_border");
    let border = &group["items"][0];
    assert_eq!(border["kind"], "stroke");
    assert_eq!(border["closed"], true);
    assert_eq!(border["width_mm"], 0.7);
    assert_eq!(border["path"][0], json!({"type": "line", "a": [20.0, 10.0], "b": [410.0, 10.0]}));
    assert_eq!(border["path"][2], json!({"type": "line", "a": [410.0, 287.0], "b": [20.0, 287.0]}));
    assert_eq!(border["path"][3]["b"], json!([20.0, 10.0]));
    let trim = &group["items"][2];
    assert_eq!(trim["kind"], "fill");
    assert_eq!(trim["region"]["outer"]["segs"][1], json!({"type": "line", "a": [5.0, 0.0], "b": [5.0, 10.0]}));
    assert_eq!(trim["region"]["holes"], json!([]));
    let restored: Scene = serde_json::from_value(value).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored, scene);
}

#[test]
fn each_kind_names_its_layer_in_the_capitals_of_its_id() {
    use ObjectKind::*;
    for (kind, layer) in [
        (SheetBorder, "SHEET_BORDER"),
        (DrawingBorder, "DRAWING_BORDER"),
        (CentreMark, "CENTRE_MARK"),
        (CentreLine, "CENTRE_LINE"),
        (TitleBlock, "TITLE_BLOCK"),
        (PartsList, "PARTS_LIST"),
        (RevisionTable, "REVISION_TABLE"),
        (SheetImage, "SHEET_IMAGE"),
        (View, "VIEW"),
        (Dimension, "DIMENSION"),
        (Note, "NOTE"),
        (ViewLabel, "VIEW_LABEL"),
        (Balloon, "BALLOON"),
        (Sketch, "SKETCH"),
        (WeldAnnotation, "WELD_ANNOTATION"),
    ] {
        assert_eq!(kind.layer(), layer);
        let id = layer.to_ascii_lowercase();
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(id));
        assert_eq!(serde_json::from_value::<ObjectKind>(json!(id)).unwrap(), kind);
    }
}

/// Each kind's paint band, drawn for a view and drawn for the sheet itself: borders, images, views,
/// the views' annotations, tables, the sheet's own annotations, then the title block over them all.
/// A note is the one kind drawn for either, so tables paint between a view's notes and the sheet's.
#[test]
fn each_kind_paints_in_its_band() {
    use ObjectKind::*;
    for (kind, for_view, for_sheet) in [
        (SheetBorder, 0, 0),
        (DrawingBorder, 0, 0),
        (SheetImage, 1, 1),
        (View, 2, 2),
        (Dimension, 3, 3),
        (CentreMark, 3, 3),
        (CentreLine, 3, 3),
        (Note, 3, 5),
        (ViewLabel, 3, 3),
        (Balloon, 3, 3),
        (PartsList, 4, 4),
        (RevisionTable, 4, 4),
        (Sketch, 5, 5),
        (WeldAnnotation, 3, 3),
        (TitleBlock, 6, 6),
    ] {
        assert_eq!((kind.band(DrawnFor::View), kind.band(DrawnFor::Sheet)), (for_view, for_sheet), "{kind:?}");
    }
}

#[test]
fn each_side_of_the_sheet_is_above_zero_and_at_most_5000_mm() {
    const REFUSED: Invalid = Invalid("each side of the sheet is above 0 and at most 5000 mm");
    // Marks may lie off a small sheet: the scene doesn't clip them.
    for side in [5000.0, 1e-9, f64::MIN_POSITIVE] {
        for size_mm in [p(side, 297.0), p(420.0, side)] {
            Scene { size_mm, ..a3() }.validate().unwrap();
        }
    }
    for side in [0.0, -0.0, -1.0, 5000.001, 5000f64.next_up(), f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for size_mm in [p(side, 297.0), p(420.0, side)] {
            assert_eq!(Scene { size_mm, ..a3() }.validate(), Err(REFUSED), "{size_mm:?}");
        }
    }
}

#[test]
fn a_line_is_above_zero_and_at_most_10_mm_wide() {
    let border = |width| sheet(vec![stroke(rectangle(p(20.0, 10.0), p(410.0, 287.0)).segs, true, width)]);
    for width in [1e-9, 0.7, 10.0] {
        border(width).validate().unwrap();
    }
    for width in [0.0, -0.0, -0.7, 10.000001, 10f64.next_up(), f64::NAN, f64::INFINITY] {
        assert_eq!(border(width).validate(), Err(Invalid("a line is above 0 and at most 10 mm wide")), "{width}");
    }
}

#[test]
fn coordinates_and_radii_are_finite_and_at_most_1e5_mm() {
    const REFUSED: Invalid = Invalid("non-finite or excessive coordinate");
    for v in [1e5, -1e5] {
        open(vec![line(p(0.0, 0.0), p(v, 0.0))]).validate().unwrap();
        open(vec![line(p(0.0, v), p(1.0, 0.0))]).validate().unwrap();
    }
    for v in [1e5 + 1e-6, -1e5 - 1e-6, 1e5f64.next_up(), f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(open(vec![line(p(0.0, 0.0), p(v, 0.0))]).validate(), Err(REFUSED), "{v}");
        assert_eq!(open(vec![line(p(0.0, v), p(1.0, 0.0))]).validate(), Err(REFUSED), "{v}");
        assert_eq!(sheet(vec![fill(rectangle(p(0.0, 0.0), p(v, 1.0)), vec![])]).validate(), Err(REFUSED), "{v}");
    }
    // A radius has the same bound, so a circle's points stay within ±2e5 mm each way.
    let circle = |center, radius| vec![Seg2::Arc { center, radius, start: 0.0, sweep: TAU }];
    closed(circle(p(1e5, -1e5), 1e5)).validate().unwrap();
    for radius in [1e5 + 1e-6, 0.0, -1.0, 1e-13, f64::NAN, f64::INFINITY] {
        assert_eq!(closed(circle(p(0.0, 0.0), radius)).validate(), Err(Invalid("arc radius")), "{radius}");
    }
    assert_eq!(closed(circle(p(1e5 + 1e-6, 0.0), 1.0)).validate(), Err(REFUSED));
}

#[test]
fn every_piece_goes_through_the_section_checks_at_the_papers_bound() {
    let arc = |radius, start, sweep| Seg2::Arc { center: p(50.0, 50.0), radius, start, sweep };
    let conic = |w| Seg2::Conic { a: p(1.0, 0.0), apex: p(1.0, 1.0), b: p(0.0, 1.0), w };
    let one = p(1.0, 1.0);
    for (piece, message) in [
        (arc(0.0, 0.0, PI), "arc radius"),
        (arc(10.0, 1e6 + 1.0, PI), "arc start angle"),
        (arc(10.0, 0.0, 0.0), "arc sweep"),
        (arc(10.0, 0.0, -TAU - 1e-8), "arc sweep"),
        (conic(0.0), "conic weight"),
        (conic(1e12 + 1.0), "conic weight"),
        (line(one, one), "collapsed curve"),
        (Seg2::Cubic { p0: one, p1: one, p2: one, p3: one }, "collapsed curve"),
    ] {
        assert_eq!(open(vec![piece]).validate(), Err(Invalid(message)), "{piece:?}");
    }
    // A conic's weight is a ratio, not a length: the paper's bound doesn't apply to it.
    open(vec![conic(1e12)]).validate().unwrap();
    // A fill's loops go through the same checks: a zero-radius arc in a hole.
    let hole = Loop2 { segs: vec![arc(0.0, 0.0, TAU)] };
    assert_eq!(sheet(vec![fill(rectangle(p(0.0, 0.0), p(100.0, 100.0)), vec![hole])]).validate(), Err(Invalid("arc radius")));
    // A Bézier's unused slots are checked at the paper's bound too, as they are serialized.
    let mut controls = [Vec2::ZERO; MAX_BEZIER_CTRL];
    for (i, q) in controls.iter_mut().enumerate().take(5) {
        *q = p(i as f64, (i % 2) as f64);
    }
    open(vec![Seg2::Bezier { n: 4, p: controls }]).validate().unwrap();
    for value in [f64::NAN, f64::INFINITY, 1e5 + 1e-6] {
        let mut hidden = controls;
        hidden[MAX_BEZIER_CTRL - 1] = p(value, 0.0);
        assert_eq!(open(vec![Seg2::Bezier { n: 4, p: hidden }]).validate(), Err(Invalid("non-finite or excessive coordinate")), "{value}");
    }
    for n in [3, 10] {
        assert_eq!(open(vec![Seg2::Bezier { n, p: controls }]).validate(), Err(Invalid("Bezier degree")));
    }
}

#[test]
fn a_strokes_pieces_meet_within_1e_9_mm_and_a_closed_one_ends_where_it_starts() {
    const APART: Invalid = Invalid("a stroke's pieces meet end to start");
    const OPEN_ENDS: Invalid = Invalid("a closed stroke ends where it starts");
    // The joins lie at the origin, where a gap of 1e-9 mm is exact.
    let corner = |gap| vec![line(p(-10.0, 0.0), p(0.0, 0.0)), line(p(gap, 0.0), p(0.0, 10.0))];
    open(corner(1e-9)).validate().unwrap();
    for gap in [2e-9, 1e-9f64.next_up(), -2e-9] {
        assert_eq!(open(corner(gap)).validate(), Err(APART), "{gap}");
    }
    let square = |gap| vec![line(p(0.0, 0.0), p(10.0, 0.0)), line(p(10.0, 0.0), p(10.0, 10.0)), line(p(10.0, 10.0), p(0.0, gap))];
    closed(square(1e-9)).validate().unwrap();
    for gap in [2e-9, 1e-9f64.next_up(), 10.0] {
        assert_eq!(closed(square(gap)).validate(), Err(OPEN_ENDS), "{gap}");
        open(square(gap)).validate().unwrap();
    }
}

#[test]
fn stroke_shapes_one_piece_reversed_duplicated_and_doubled_back() {
    let a = line(p(0.0, 0.0), p(10.0, 0.0));
    let border = rectangle(p(20.0, 10.0), p(410.0, 287.0));
    open(vec![a]).validate().unwrap();
    assert_eq!(closed(vec![a]).validate(), Err(Invalid("a closed stroke ends where it starts")));
    assert_eq!(open(vec![]).validate(), Err(Invalid("a stroke has at least one piece")));
    assert_eq!(closed(vec![]).validate(), Err(Invalid("a stroke has at least one piece")));
    // A whole circle as one piece, or as two halves.
    closed(vec![Seg2::Arc { center: p(100.0, 100.0), radius: 5.0, start: 0.3, sweep: -TAU }]).validate().unwrap();
    closed(Loop2::circle(p(100.0, 100.0), 5.0).segs).validate().unwrap();
    closed(border.reversed().segs).validate().unwrap();
    // A piece twice over doesn't join; out of order neither.
    assert_eq!(open(vec![a, a]).validate(), Err(Invalid("a stroke's pieces meet end to start")));
    let mut swapped = border.segs.clone();
    swapped.swap(1, 2);
    assert_eq!(closed(swapped).validate(), Err(Invalid("a stroke's pieces meet end to start")));
    // Doubling back joins, so it is accepted: the scene doesn't certify a path.
    open(vec![a, a.reversed()]).validate().unwrap();
    closed(vec![a, a.reversed()]).validate().unwrap();
    // Nothing to draw is a valid scene, and so is an object that drew nothing.
    Scene { groups: vec![], ..a3() }.validate().unwrap();
    sheet(vec![]).validate().unwrap();
}

#[test]
fn every_loop_of_a_fill_is_closed_within_1e_9_mm() {
    const OPEN: Invalid = Invalid("each loop of a fill is closed");
    let outer = rectangle(p(0.0, 0.0), p(100.0, 100.0));
    // A triangle whose last piece ends `gap` from its start, at the origin.
    let triangle = |gap| Loop2 { segs: vec![line(p(0.0, 0.0), p(10.0, 0.0)), line(p(10.0, 0.0), p(0.0, 10.0)), line(p(0.0, 10.0), p(0.0, gap))] };
    sheet(vec![fill(triangle(1e-9), vec![])]).validate().unwrap();
    let hole = |gap: f64| triangle(gap).reversed();
    sheet(vec![fill(outer.clone(), vec![hole(1e-9)])]).validate().unwrap();
    for gap in [2e-9, 1e-9f64.next_up(), 5.0] {
        assert_eq!(sheet(vec![fill(triangle(gap), vec![])]).validate(), Err(OPEN), "{gap}");
        assert_eq!(sheet(vec![fill(outer.clone(), vec![hole(gap)])]).validate(), Err(OPEN), "{gap}");
    }
    assert_eq!(sheet(vec![fill(Loop2::default(), vec![])]).validate(), Err(OPEN));
    assert_eq!(sheet(vec![fill(outer.clone(), vec![Loop2::default()])]).validate(), Err(OPEN));
    // Even-odd: a hole that runs the same way as its outer loop, and a round hole, are accepted.
    sheet(vec![fill(outer.clone(), vec![rectangle(p(10.0, 10.0), p(20.0, 20.0))])]).validate().unwrap();
    sheet(vec![fill(outer, vec![Loop2::circle(p(50.0, 50.0), 5.0).reversed()])]).validate().unwrap();
}

#[test]
fn at_most_100_000_records_are_counted_before_any_geometry() {
    const REFUSED: Invalid = Invalid("more than 100,000 groups, items, loops and pieces");
    let group = |items| Group { object: 7, kind: ObjectKind::PartsList, items };
    let scene = |groups| Scene::new(p(420.0, 297.0), groups);
    // Groups alone.
    scene(vec![group(vec![]); MAX_RECORDS]).validate().unwrap();
    assert_eq!(scene(vec![group(vec![]); MAX_RECORDS + 1]).validate(), Err(REFUSED));
    // One group and one stroke, then its pieces.
    let steps = |n: usize| -> Vec<Seg2> { (0..n).map(|i| line(p(i as f64 * 1e-3, 0.0), p((i + 1) as f64 * 1e-3, 0.0))).collect() };
    scene(vec![group(vec![stroke(steps(MAX_RECORDS - 2), false, 0.35)])]).validate().unwrap();
    assert_eq!(group(vec![stroke(steps(MAX_RECORDS - 2), false, 0.35)]).records(), MAX_RECORDS);
    assert_eq!(scene(vec![group(vec![stroke(steps(MAX_RECORDS - 1), false, 0.35)])]).validate(), Err(REFUSED));
    // A fill counts each loop as well as its pieces: 2 + (1 + 5) + 49,996 × (1 + 1) = 100,000.
    let holes = vec![Loop2 { segs: vec![Seg2::Arc { center: p(200.0, 150.0), radius: 1.0, start: 0.0, sweep: TAU }] }; 49_996];
    let polygon = |n: usize| {
        let corners: Vec<Vec2> = (0..n).map(|i| p(200.0, 150.0) + Vec2::from_angle(TAU * i as f64 / n as f64) * 100.0).collect();
        Loop2::polygon(&corners)
    };
    scene(vec![group(vec![fill(polygon(5), holes.clone())])]).validate().unwrap();
    assert_eq!(group(vec![fill(polygon(5), holes.clone())]).records(), MAX_RECORDS);
    assert_eq!(scene(vec![group(vec![fill(polygon(6), holes)])]).validate(), Err(REFUSED));
    // A picture is one record, as an item: with its group, 2.
    assert_eq!(group(vec![picture(0.0, 0.0, 10.0, 10.0, 1.0)]).records(), 2);
    // Counted first: an over-budget scene with a non-finite piece reports the count.
    let mut bad = steps(MAX_RECORDS - 1);
    bad[0] = line(p(f64::NAN, 0.0), p(1.0, 0.0));
    assert_eq!(Scene { size_mm: p(f64::NAN, 0.0), ..scene(vec![group(vec![stroke(bad, false, f64::NAN)])]) }.validate(), Err(REFUSED));
    let mut count = Budget(MAX_RECORDS);
    assert_eq!(count.add(usize::MAX), Err(REFUSED));
}

#[test]
fn unknown_fields_kinds_and_ids_are_refused_when_read() {
    let value = serde_json::to_value(a3()).unwrap();
    let read = |v: serde_json::Value| serde_json::from_value::<Scene>(v);
    read(value.clone()).unwrap();
    for at in ["", "/groups/0", "/groups/0/items/0", "/groups/0/items/1"] {
        let mut v = value.clone();
        v.pointer_mut(at).unwrap()["layer"] = json!("A");
        assert!(read(v).is_err(), "an unknown field at {at:?}");
    }
    let mut v = value.clone();
    v["groups"][0]["items"][0]["kind"] = json!("text");
    assert!(read(v).is_err());
    for kind in ["frame", "Title Block", "TITLE_BLOCK", "titleblock", ""] {
        let mut v = value.clone();
        v["groups"][0]["kind"] = json!(kind);
        assert!(read(v).is_err(), "{kind:?}");
    }
    // The id is any u64 and nothing else.
    for object in [json!(-1), json!(1.5), json!("1"), json!(null)] {
        let mut v = value.clone();
        v["groups"][0]["object"] = object;
        assert!(read(v).is_err());
    }
    let mut v = value.clone();
    v["groups"][0]["object"] = json!("ID");
    let with = |id: &str| serde_json::from_str::<Scene>(&serde_json::to_string(&v).unwrap().replace("\"ID\"", id));
    with("1").unwrap();
    assert!(with("18446744073709551616").is_err());
    v["groups"][0].as_object_mut().unwrap().remove("object");
    assert!(read(v).is_err());
    let mut v = value;
    v["groups"][0]["object"] = json!(u64::MAX);
    read(v).unwrap().validate().unwrap();
}

/// A grid counts whole steps: half a step and less rounds to the nearer, -0 is 0, and a number
/// too large or not a number is refused. A grid has 1 to 1e9 steps a millimetre.
#[test]
fn a_grid_counts_whole_steps_and_refuses_what_it_cannot_hold() {
    let nm = Grid::NANOMETRE;
    assert_eq!((nm.steps(-0.0).unwrap(), nm.steps(4e-7).unwrap(), nm.steps(6e-7).unwrap()), (0, 0, 1));
    assert_eq!(nm.steps(9e9).unwrap(), 9_000_000_000_000_000);
    for v in [f64::NAN, f64::INFINITY, 1e10, -1e10] {
        assert!(nm.steps(v).is_err(), "{v}");
    }
    for per_mm in [1.0, 2048.0, 1e9] {
        assert_eq!(Grid::new(per_mm).map(Grid::per_mm), Some(per_mm));
    }
    for per_mm in [0.0, 0.999, 1e9 + 1.0, -2048.0, f64::NAN, f64::INFINITY] {
        assert!(Grid::new(per_mm).is_none(), "{per_mm}");
    }
}

/// The A3 border on the nanometre grid: y up as in the scene, the closing line left to the
/// writer's close, each fill loop closed, nothing snapped or merged.
#[test]
fn a_scene_on_the_grid_keeps_y_up_and_leaves_the_closing_line_to_the_writer() {
    let on = a3().prepare().unwrap().on_grid(Grid::NANOMETRE).unwrap();
    let g = |x: i64, y: i64| GridPoint { x: x * 1_000_000, y: y * 1_000_000 };
    assert_eq!(on.size, g(420, 297));
    let group = &on.groups[0];
    assert_eq!((group.object, group.kind, group.items.len()), (1, ObjectKind::DrawingBorder, 3));
    let GridItem::Stroke { width, path, dashes: None } = &group.items[0] else { panic!("{:?}", group.items[0]) };
    assert_eq!(*width, 700_000);
    let lines = |points: &[GridPoint]| points.iter().map(|&to| Piece::Line { to }).collect::<Vec<_>>();
    assert_eq!(*path, GridPath { start: g(20, 10), pieces: lines(&[g(410, 10), g(410, 287), g(20, 287)]), closed: true });
    let GridItem::Fill { loops } = &group.items[1] else { panic!("{:?}", group.items[1]) };
    assert_eq!(*loops, [GridPath { start: g(0, 0), pieces: lines(&[g(10, 0), g(10, 5), g(0, 5)]), closed: true }]);
    assert_eq!(on.report, GridReport::default());
}

/// "AA" in a made-up font whose glyph is a 500 x 700 unit box: 3.5 mm capitals from (20, 30),
/// turned a quarter and leaning 0.2.
fn boxed_text() -> (text::TextRun, text::Font) {
    let metrics = text::FontMetrics {
        ascent: 900,
        descent: -200,
        cap_height: 700,
        bbox: [0, 0, 500, 700],
        italic_angle: 0.0,
        flags: text::FontFlags::default(),
        stem_v: 80,
    };
    let glyph = text::FontGlyph { advance: 600, outline: vec![rectangle(p(0.0, 0.0), p(500.0, 700.0))] };
    let font = text::Font {
        id: [1; 32],
        bytes: std::sync::Arc::from(vec![1u8]),
        face: 0,
        postscript_name: "MadeUp".into(),
        family: "Made Up".into(),
        embed: text::Embed::Subset,
        num_glyphs: 2,
        units_per_em: 1000,
        metrics,
        glyphs: [(1, glyph)].into(),
    };
    let placed = |x: f64| text::PlacedGlyph { id: 1, x, rise: 0.0, advance: 3.0 };
    let run = text::TextRun {
        font: [1; 32],
        scale: 0.005,
        origin: p(20.0, 30.0),
        angle: FRAC_PI_2,
        slant: 0.2,
        glyphs: vec![placed(0.0), placed(3.0)],
        text: "AA".into(),
        clusters: vec![text::Cluster { glyphs: 0..1, text: 0..1 }, text::Cluster { glyphs: 1..2, text: 1..2 }],
        rtl: false,
    };
    (run, font)
}

/// A text run on the grid is its glyphs' outlines as the run places them, each loop walked as a
/// fill's, and keeps its place among its group's items.
#[test]
fn text_on_the_grid_is_its_placed_outlines() {
    let (run, font) = boxed_text();
    let outlines: Vec<Loop2> = run.outlines(&font).collect();
    let scene = Scene { fonts: vec![font], ..sheet(vec![stroke(vec![line(p(0.0, 0.0), p(5.0, 0.0))], false, 0.35), Item::Text(run)]) };
    let on = scene.prepare().unwrap().on_grid(Grid::NANOMETRE).unwrap();
    let GridItem::Text { item, loops } = &on.groups[0].items[1] else { panic!("{:?}", on.groups[0].items[1]) };
    assert_eq!(*item, 1);
    // By hand, the first glyph's box: (0, 0) at the origin; along the baseline (x + 0.2 y) * 0.005 mm
    // and up y * 0.005 mm, turned a quarter, so along is up the page and up is to the left.
    let g = |x: f64, y: f64| Grid::NANOMETRE.point(p(x, y)).unwrap();
    let lines = |points: &[GridPoint]| points.iter().map(|&to| Piece::Line { to }).collect::<Vec<_>>();
    let first = GridPath { start: g(20.0, 30.0), pieces: lines(&[g(20.0, 32.5), g(16.5, 33.2), g(16.5, 30.7)]), closed: true };
    assert_eq!((loops.len(), &loops[0]), (2, &first));
    // The same loops a fill of the placed outlines gives.
    let filled = sheet(outlines.into_iter().map(|l| fill(l, vec![])).collect()).prepare().unwrap().on_grid(Grid::NANOMETRE).unwrap();
    let walked: Vec<GridPath> = filled.groups[0]
        .items
        .iter()
        .flat_map(|i| match i {
            GridItem::Fill { loops } => loops.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(*loops, walked);
}

/// Each placed glyph is its whole outline on the grid, though the scene's records count it once:
/// glyphs of 4,096 pieces (4,095 walked, the closing line left to the writer) fill the grid's pieces
/// to within one glyph, and a glyph more is refused. A stroke's lines or a fill's sides make up the
/// rest to the cap exactly, and one piece past it, of either, is refused too.
#[test]
fn text_past_the_grids_pieces_is_refused() {
    let (mut run, mut font) = boxed_text();
    let ring: Vec<Vec2> = (0..text::MAX_GLYPH_PIECES)
        .map(|i| {
            let a = i as f64 * TAU / text::MAX_GLYPH_PIECES as f64;
            p(250.0 + 250.0 * a.det_cos(), 350.0 + 250.0 * a.det_sin())
        })
        .collect();
    font.glyphs.insert(1, text::FontGlyph { advance: 600, outline: vec![Loop2::polygon(&ring)] });
    let walked = text::MAX_GLYPH_PIECES - 1;
    let on_grid = |run: &text::TextRun, glyphs: usize, mut with: Vec<Item>| {
        let mut run = run.clone();
        run.glyphs = (0..glyphs).map(|i| text::PlacedGlyph { id: 1, x: i as f64 * 3.0, rise: 0.0, advance: 3.0 }).collect();
        run.text = "A".repeat(glyphs);
        run.clusters = (0..glyphs as u32).map(|i| text::Cluster { glyphs: i..i + 1, text: i..i + 1 }).collect();
        with.insert(0, Item::Text(run));
        let scene = Scene { fonts: vec![font.clone()], ..sheet(with) };
        scene.prepare().unwrap().on_grid(Grid::NANOMETRE).map(|on| on.groups[0].items.len())
    };
    run.angle = 0.0;
    let fit = grid::MAX_GRID_PIECES / walked;
    assert_eq!(on_grid(&run, fit, vec![]), Ok(1), "{fit} glyphs make {} pieces", fit * walked);
    // An open stroke of `n` lines is `n` pieces; a square fill, three (its closing side left).
    let lines = |n: usize| stroke((0..n).map(|i| line(p(i as f64 * 0.1, 5.0), p((i + 1) as f64 * 0.1, 5.0))).collect(), false, 0.35);
    let square = || fill(rectangle(p(1.0, 1.0), p(2.0, 2.0)), vec![]);
    let rest = grid::MAX_GRID_PIECES - fit * walked;
    assert_eq!(on_grid(&run, fit, vec![lines(rest)]), Ok(2));
    assert_eq!(on_grid(&run, fit, vec![lines(rest - 3), square()]), Ok(3));
    for past in [vec![], vec![lines(rest + 1)], vec![lines(rest - 2), square()]] {
        let glyphs = if past.is_empty() { fit + 1 } else { fit };
        let e = on_grid(&run, glyphs, past).unwrap_err();
        assert!(e.to_string().contains("on another sheet"), "{e}");
    }
}

/// Slivers are measured in the grid's own steps: a 5 mm piece goes straight on to the next on a
/// 1 mm grid, and stays on the nanometre grid. An arc's quarters keep its radius and turn, in
/// steps; a width under half a step is one step. An ellipse comes as counted cubics.
#[test]
fn slivers_and_radii_are_in_the_grids_own_steps() {
    let millimetre = Grid::new(1.0).unwrap();
    let walk = |scene: &Scene, grid: Grid| scene.prepare().unwrap().on_grid(grid).unwrap();
    let path = |on: &OnGrid| match &on.groups[0].items[0] {
        GridItem::Stroke { width, path, .. } => (*width, path.clone()),
        other => panic!("{other:?}"),
    };
    let three = open(vec![line(p(0.0, 0.0), p(100.0, 0.0)), line(p(100.0, 0.0), p(105.0, 0.0)), line(p(105.0, 0.0), p(200.0, 0.0))]);
    let coarse = walk(&three, millimetre);
    let to = |x: i64| Piece::Line { to: GridPoint { x, y: 0 } };
    assert_eq!(path(&coarse).1.pieces, [to(100), to(200)]);
    assert_eq!(
        coarse.report,
        GridReport { widths_snapped: 1, pieces_merged: 1, dashes_snapped: 0, curve_cubics: 0 },
        "0.35 mm is under half a 1 mm step"
    );
    assert_eq!(path(&coarse).0, 1);
    // The boundary both ways: 10 steps along x merge, 11 don't; a (6, 8) step merges, (7, 8) doesn't.
    for (dx, dy, merged) in [(10.0, 0.0, 1), (11.0, 0.0, 0), (6.0, 8.0, 1), (7.0, 8.0, 0)] {
        let (a, b) = (p(100.0, 0.0), p(100.0 + dx, dy));
        let scene = open(vec![line(p(0.0, 0.0), a), line(a, b), line(b, p(200.0, 50.0))]);
        assert_eq!(walk(&scene, millimetre).report.pieces_merged, merged, "({dx}, {dy})");
    }
    let fine = walk(&three, Grid::NANOMETRE);
    assert_eq!((path(&fine).1.pieces.len(), fine.report), (3, GridReport::default()));
    // A clockwise half turn of radius 10 round (50, 50) from the top: two quarters.
    let half = open(vec![Seg2::Arc { center: p(50.0, 50.0), radius: 10.0, start: FRAC_PI_2, sweep: -PI }]);
    let arc = |x, y| Piece::Arc { radius: 10, clockwise: true, to: GridPoint { x, y } };
    assert_eq!(
        path(&walk(&half, millimetre)).1,
        GridPath { start: GridPoint { x: 50, y: 60 }, pieces: vec![arc(60, 50), arc(50, 40)], closed: false }
    );
    // An ellipse comes as cubics, counted, ending where it ends.
    let arch = Seg2::Conic { a: p(0.0, 0.0), apex: p(10.0, 10.0), b: p(20.0, 0.0), w: 0.5 };
    let ellipse = open(vec![arch]);
    let on = walk(&ellipse, Grid::NANOMETRE);
    let walked = path(&on).1;
    assert!(on.report.curve_cubics > 1 && walked.pieces.len() == on.report.curve_cubics, "{:?}", on.report);
    assert!(walked.pieces.iter().all(|piece| matches!(piece, Piece::Cubic { .. })));
    assert_eq!(walked.pieces.last().map(Piece::to), Some(GridPoint { x: 20_000_000, y: 0 }));
    // And within the curves' error of it: points along each cubic are that close to the ellipse
    // (a fine polyline of it), give or take the polyline.
    let error = grid::CURVE_ERROR_MM;
    let truth: Vec<Vec2> = (0..=20_000).map(|i| arch.point_at(f64::from(i) / 20_000.0)).collect();
    let to_line = |q: Vec2, a: Vec2, b: Vec2| q.dist(a + (b - a) * ((q - a).dot(b - a) / (b - a).dot(b - a)).clamp(0.0, 1.0));
    let mm = |q: GridPoint| Vec2::new(q.x as f64, q.y as f64) * 1e-6;
    let mut at = walked.start;
    for piece in &walked.pieces {
        let Piece::Cubic { c1, c2, to } = *piece else { panic!("a cubic") };
        let cubic = Seg2::Cubic { p0: mm(at), p1: mm(c1), p2: mm(c2), p3: mm(to) };
        for k in 0..=100 {
            let q = cubic.point_at(f64::from(k) / 100.0);
            let off = truth.windows(2).map(|ab| to_line(q, ab[0], ab[1])).fold(f64::INFINITY, f64::min);
            assert!(off <= error * 1.2, "{off} mm from the ellipse");
        }
        at = to;
    }
}

fn picture(x0: f64, y0: f64, x1: f64, y1: f64, opacity: f64) -> Item {
    Item::Picture(Picture { source: 9, rect: Aabb2 { min: p(x0, y0), max: p(x1, y1) }, opacity, clip: None })
}

/// A picture is its rectangle, the name of its pixels and its opacity, read and written as such.
#[test]
fn a_picture_round_trips_and_its_grid_is_its_rectangles() {
    let scene = sheet(vec![picture(20.0, 30.0, 120.0, 80.0, 1.0)]);
    scene.validate().unwrap();
    let value = serde_json::to_value(&scene).unwrap();
    assert_eq!(
        value["groups"][0]["items"][0],
        json!({"kind": "picture", "source": 9, "rect": {"min": [20.0, 30.0], "max": [120.0, 80.0]}, "opacity": 1.0})
    );
    let restored: Scene = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(restored, scene);
    let Item::Picture(picture) = &scene.groups[0].items[0] else { panic!("a picture") };
    let grid = picture.grid(300.0).unwrap();
    assert_eq!((grid.x0, grid.y0, grid.width, grid.height), (20.0, 30.0, 1182, 591));
    for (at, key) in [("/groups/0/items/0", "pixels"), ("/groups/0/items/0/rect", "z")] {
        let mut v = value.clone();
        v.pointer_mut(at).unwrap()[key] = json!(1);
        assert!(serde_json::from_value::<Scene>(v).is_err(), "an unknown field at {at:?}");
    }
    let mut v = value;
    v["groups"][0]["items"][0].as_object_mut().unwrap().remove("source");
    assert!(serde_json::from_value::<Scene>(v).is_err());
}

#[test]
fn a_pictures_rectangle_has_area_within_the_bound_and_its_opacity_is_above_0_and_at_most_1() {
    const RECTANGLE: Invalid = Invalid("a picture's rectangle is within 1e5 mm and above 0 on each side");
    const OPACITY: Invalid = Invalid("a picture's opacity is above 0 and at most 1");
    for item in [picture(-1e5, -1e5, 1e5, 1e5, 1.0), picture(0.0, 0.0, 1e-9, 1e-9, 1e-9), picture(10.0, 10.0, 11.0, 11.0, 0.5)] {
        sheet(vec![item]).validate().unwrap();
    }
    for (x0, y0, x1, y1) in [
        (10.0, 10.0, 10.0, 20.0),
        (10.0, 10.0, 20.0, 10.0),
        (20.0, 10.0, 10.0, 20.0),
        (10.0, 20.0, 20.0, 10.0),
        (0.0, 0.0, 1e5f64.next_up(), 1.0),
        (-1e5 - 1e-6, 0.0, 1.0, 1.0),
        (f64::NAN, 0.0, 1.0, 1.0),
        (0.0, 0.0, 1.0, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::INFINITY),
    ] {
        assert_eq!(sheet(vec![picture(x0, y0, x1, y1, 1.0)]).validate(), Err(RECTANGLE), "{x0} {y0} {x1} {y1}");
    }
    assert_eq!(sheet(vec![Item::Picture(Picture { source: 1, rect: Aabb2::EMPTY, opacity: 1.0, clip: None })]).validate(), Err(RECTANGLE));
    for opacity in [0.0, -0.0, -0.5, 1f64.next_up(), 2.0, f64::NAN, f64::INFINITY] {
        assert_eq!(sheet(vec![picture(10.0, 10.0, 20.0, 20.0, opacity)]).validate(), Err(OPACITY), "{opacity}");
    }
    // A picture is one record.
    let group = Group { object: 1, kind: ObjectKind::DrawingBorder, items: vec![picture(10.0, 10.0, 20.0, 20.0, 1.0); MAX_RECORDS - 1] };
    Scene::new(p(420.0, 297.0), vec![group.clone()]).validate().unwrap();
    let mut over = group;
    over.items.push(picture(10.0, 10.0, 20.0, 20.0, 1.0));
    assert_eq!(Scene::new(p(420.0, 297.0), vec![over]).validate(), Err(Invalid("more than 100,000 groups, items, loops and pieces")));
}

/// A picture's own clip, a detail view's window (#25425), is read and written with it, and checked
/// as the scene's clips are.
#[test]
fn a_pictures_own_clip_is_read_written_and_checked() {
    let rect = Aabb2 { min: p(20.0, 20.0), max: p(30.0, 30.0) };
    let cut = |clip: Clip| sheet(vec![Item::Picture(Picture { source: 9, rect, opacity: 1.0, clip: Some(clip) })]);
    let scene = cut(Clip::Circle { center: p(25.0, 25.0), radius: 2.0 });
    let value = serde_json::to_value(&scene).unwrap();
    assert_eq!(value["groups"][0]["items"][0]["clip"], json!({"circle": {"center": [25.0, 25.0], "radius": 2.0}}));
    assert_eq!(serde_json::from_value::<Scene>(value).unwrap(), scene);
    assert!(cut(Clip::Rect { min: p(30.0, 30.0), max: p(20.0, 20.0) }).validate().is_err());
}

fn dashed(path: Vec<Seg2>, closed: bool, lengths_mm: &[f64], phase_mm: f64) -> Scene {
    sheet(vec![Item::Stroke { path, closed, width_mm: 0.35, pattern: Some(Dashes { lengths_mm: lengths_mm.to_vec(), phase_mm }) }])
}

/// A pattern has 2 to 12 lengths, an even count, each above 0 and at most 1000 mm; its phase is
/// from 0 up to, not including, the pattern's length.
#[test]
fn a_dash_pattern_is_an_even_2_to_12_lengths_with_its_phase_inside_it() {
    let pattern = |lengths: &[f64], phase| dashed(vec![line(p(0.0, 0.0), p(100.0, 0.0))], false, lengths, phase).validate();
    for n in [2, 4, 12] {
        pattern(&vec![1.0; n], 0.0).unwrap();
    }
    for n in [0, 1, 3, 11, 13, 14] {
        assert_eq!(pattern(&vec![1.0; n], 0.0), Err(Invalid("a dash pattern has an even count of 2 to 12 lengths")), "{n}");
    }
    for length in [1e-9, 1000.0] {
        pattern(&[length, 1.0], 0.0).unwrap();
        pattern(&[1.0, length], 0.0).unwrap();
    }
    for length in [0.0, -0.0, -1.0, 1000f64.next_up(), f64::NAN, f64::INFINITY] {
        assert_eq!(pattern(&[1.0, length], 0.0), Err(Invalid("each dash and gap is above 0 and at most 1000 mm")), "{length}");
    }
    for phase in [0.0, -0.0, 1.5, 3f64.next_down()] {
        pattern(&[1.0, 2.0], phase).unwrap();
    }
    for phase in [3.0, (-0.0f64).next_down(), -1.0, 4.0, f64::NAN, f64::INFINITY] {
        assert_eq!(pattern(&[1.0, 2.0], phase), Err(Invalid("a dash pattern's phase is from 0 up to its length")), "{phase}");
    }
}

/// A dashed line needs at most a million dashes, counted as pairs along its length. A line of
/// exactly a million patterns of 2⁻¹³ mm is the bound; an arc counts its own length, not its
/// chord's.
#[test]
fn a_dashed_line_needs_at_most_a_million_dashes() {
    const TOO_MANY: Invalid = Invalid("a dashed line needs at most 1,000,000 dashes");
    let half = 2f64.det_powi(-14);
    let along = |x: f64, lengths: &[f64]| dashed(vec![line(p(0.0, 0.0), p(x, 0.0))], false, lengths, 0.0).validate();
    along(122.0703125, &[half, half]).unwrap();
    assert_eq!(along(122.0703125f64.next_up(), &[half, half]), Err(TOO_MANY));
    // Two dashes a pattern: the same length is twice the count.
    assert_eq!(along(122.0703125, &[half / 2.0; 4]), Err(TOO_MANY));
    along(61.03515625, &[half / 2.0; 4]).unwrap();
    // A quarter turn of radius 100 is 157 mm long; its chord is 141 mm.
    let quarter = vec![Seg2::Arc { center: p(0.0, 0.0), radius: 100.0, start: 0.0, sweep: FRAC_PI_2 }];
    assert_eq!(dashed(quarter, false, &[7.5e-5, 7.5e-5], 0.0).validate(), Err(TOO_MANY));
    along(141.5, &[7.5e-5, 7.5e-5]).unwrap();
}

/// A pattern is written only when a stroke has one, so a solid stroke reads and writes as before;
/// unknown fields in it are refused.
#[test]
fn a_pattern_round_trips_and_a_solid_stroke_has_none() {
    let scene = dashed(rectangle(p(20.0, 10.0), p(410.0, 287.0)).segs, true, &[4.2, 1.05], 0.5);
    scene.validate().unwrap();
    let value = serde_json::to_value(&scene).unwrap();
    assert_eq!(value["groups"][0]["items"][0]["pattern"], json!({"lengths_mm": [4.2, 1.05], "phase_mm": 0.5}));
    assert_eq!(serde_json::from_value::<Scene>(value.clone()).unwrap(), scene);
    let mut v = value.clone();
    v["groups"][0]["items"][0]["pattern"]["unit"] = json!("mm");
    assert!(serde_json::from_value::<Scene>(v).is_err());
    let solid = serde_json::to_value(a3()).unwrap();
    assert!(solid["groups"][0]["items"][0].get("pattern").is_none());
}

/// On the grid a pattern is the one its round caps need, in whole steps: a gap under half a step is
/// one step, counted, a dash may round to 0 (a dot), and the phase, rounded on its own, is taken
/// within the rounded pattern. The strokes are 0.35 mm wide: each dash loses 0.35, each gap gains
/// 0.35 (half from the dash on each side), and the phase moves back 0.175.
#[test]
fn a_pattern_on_the_grid_is_in_whole_steps() {
    let stroke = |lengths: &[f64], phase, grid| {
        let on = dashed(vec![line(p(0.0, 0.0), p(100.0, 0.0))], false, lengths, phase).prepare().unwrap().on_grid(grid).unwrap();
        let GridItem::Stroke { dashes: Some(dashes), .. } = &on.groups[0].items[0] else { panic!("{:?}", on.groups[0].items[0]) };
        (dashes.clone(), on.report.dashes_snapped)
    };
    let millimetre = Grid::new(1.0).unwrap();
    let grid_dashes = |lengths: &[i64], phase| GridDashes { lengths: lengths.to_vec(), phase };
    // [3.85, 1.4] from 0.325.
    assert_eq!(stroke(&[4.2, 1.05], 0.5, Grid::NANOMETRE), (grid_dashes(&[3_850_000, 1_400_000], 325_000), 0));
    assert_eq!(stroke(&[4.2, 1.05], 0.5, millimetre), (grid_dashes(&[4, 1], 0), 0));
    // [0.05, 0.45, 1.65, 0.85] from 3.0 - 0.175 = 2.825: the 0.45 gap is snapped, the 0.05 dash is 0.
    assert_eq!(stroke(&[0.4, 0.1, 2.0, 0.5], 0.0, millimetre), (grid_dashes(&[0, 1, 2, 1], 3), 1));
    // [1.25, 1.35] from 2.325, which rounds to 2, the rounded pattern's whole length: its start.
    assert_eq!(stroke(&[1.6, 1.0], 2.5, millimetre), (grid_dashes(&[1, 1], 0), 0));
}

/// Under round caps `w` wide each dash is `w` shorter about its middle, or 0 (a dot) when it is no
/// longer than `w`; each gap grows by half of each dash beside it, so the period stays; the
/// first dash starts `cut / 2` later. ISO 128's chain line with a dot one width long: the dot
/// becomes a dot of width `w` exactly where it was.
#[test]
fn a_pattern_under_round_caps_keeps_each_dash_where_it_was() {
    let under = |lengths: &[f64], phase_mm, w| Dashes { lengths_mm: lengths.to_vec(), phase_mm }.under_round_caps(w);
    let close = |a: &Dashes, b: &[f64], phase: f64| {
        assert_eq!(a.lengths_mm.len(), b.len(), "{a:?}");
        assert!(a.lengths_mm.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12) && (a.phase_mm - phase).abs() < 1e-12, "{a:?} vs {b:?} from {phase}");
    };
    close(&under(&[4.2, 1.05], 0.5, 0.35), &[3.85, 1.4], 0.325);
    // A chain line 0.5 wide: 12, 1.5, 0.5, 1.5 becomes 11.5, 2, 0, 2.
    close(&under(&[12.0, 1.5, 0.5, 1.5], 0.0, 0.5), &[11.5, 2.0, 0.0, 2.0], 15.5 - 0.25);
    // Six lengths: the last gap takes half of the last dash and half of the first.
    close(&under(&[2.0, 1.0, 3.0, 1.0, 4.0, 1.0], 1.0, 1.0), &[1.0, 2.0, 2.0, 2.0, 3.0, 2.0], 0.5);
    // Width 0 or not a number changes nothing; a pattern that isn't one is returned as it is.
    close(&under(&[2.0, 1.0], 0.5, 0.0), &[2.0, 1.0], 0.5);
    close(&under(&[2.0, 1.0], 0.5, f64::NAN), &[2.0, 1.0], 0.5);
    close(&under(&[2.0, 1.0, 3.0], 0.5, 1.0), &[2.0, 1.0, 3.0], 0.5);
    // A width past every dash leaves only dots, and the period whole.
    close(&under(&[1.0, 1.0], 0.0, 5.0), &[0.0, 2.0], 1.5);
}

/// What [`compare`](super::compare) finds between two sheets drawn by hand.
mod comparing {
    use std::f64::consts::PI;

    use super::super::compare::*;
    use super::super::text::{PlacedGlyph, TextRun};
    use super::super::{Dashes, Group, Item, ObjectKind, Picture, Scene};
    use crate::Aabb2;
    use crate::prelude::*;
    use cad_values::{Seg2, Vec2};

    const TOL: f64 = 0.02;
    const VIEW: u64 = 1;

    fn p(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn stroke(path: Vec<Seg2>) -> Item {
        Item::Stroke { path, closed: false, width_mm: 0.35, pattern: None }
    }

    fn line(a: Vec2, b: Vec2) -> Item {
        stroke(vec![Seg2::Line { a, b }])
    }

    fn circle(center: Vec2, radius: f64) -> Item {
        stroke((0..2).map(|k| Seg2::Arc { center, radius, start: PI * f64::from(k), sweep: PI }).collect())
    }

    /// A run about 2.5 mm high whose characters are 2 mm wide, its middle at `middle`.
    fn text(said: &str, middle: Vec2) -> Item {
        let glyphs = (0..said.chars().count()).map(|k| PlacedGlyph { id: 1, x: 2.0 * k as f64, rise: 0.0, advance: 2.0 }).collect::<Vec<_>>();
        let origin = middle - p(glyphs.len() as f64, 0.0);
        let run =
            TextRun { font: [0; 32], scale: 0.0025, origin, angle: 0.0, slant: 0.0, glyphs, text: said.into(), clusters: Vec::new(), rtl: false };
        Item::Text(run)
    }

    fn group(object: u64, kind: ObjectKind, items: Vec<Item>) -> Group {
        Group { object, kind, items }
    }

    /// The outline of a plate `width` by 40 with its lower-left corner at `at`, a hole of `radius` 10 mm
    /// into it, and the cross a view draws in one, 2 mm larger.
    fn plate(view: u64, at: Vec2, width: f64, radius: f64) -> Vec<Group> {
        let corners = [at, at + p(width, 0.0), at + p(width, 40.0), at + p(0.0, 40.0), at];
        let mut items: Vec<Item> = corners.windows(2).map(|w| line(w[0], w[1])).collect();
        let (hole, arm) = (at + p(10.0, 10.0), radius + 2.0);
        items.push(circle(hole, radius));
        let cross = vec![line(hole - p(arm, 0.0), hole + p(arm, 0.0)), line(hole - p(0.0, arm), hole + p(0.0, arm))];
        vec![group(view, ObjectKind::View, items), group(view, ObjectKind::CentreMark, cross)]
    }

    /// A dimension that reads `said` on a line 30 mm long, its text on its middle.
    fn dimension(id: u64, said: &str, middle: Vec2) -> Group {
        group(id, ObjectKind::Dimension, vec![line(middle - p(15.0, 0.0), middle + p(15.0, 0.0)), text(said, middle)])
    }

    fn note(id: u64, said: &str, middle: Vec2) -> Group {
        group(id, ObjectKind::Note, vec![text(said, middle)])
    }

    fn of_view(id: u64, kind: ObjectKind) -> Known {
        Known::new(id, kind, Some(VIEW))
    }

    fn known() -> Vec<Known> {
        vec![of_view(10, ObjectKind::Dimension), of_view(11, ObjectKind::Dimension)]
    }

    fn differences_with(old: (&[Group], Vec<Known>), new: (&[Group], Vec<Known>), same: Option<bool>) -> Differences {
        let sheet = |(groups, known)| Sheet { size_mm: p(297.0, 210.0), groups, known };
        compare(&sheet(old), &sheet(new), TOL, &|_, _| same, &mut Work::new(50_000_000)).unwrap()
    }

    fn differences(old: &[Group], new: &[Group]) -> Differences {
        differences_with((old, known()), (new, known()), None)
    }

    /// Each change as `state kind was > is`, and how far it moved.
    fn told(found: &Differences) -> Vec<String> {
        let one = |change: &Change| {
            let mut out = format!("{:?} {}", change.state, change.kind.layer().to_lowercase());
            if change.was.is_some() || change.is.is_some() {
                out += &format!(" {} > {}", change.was.as_deref().unwrap_or("-"), change.is.as_deref().unwrap_or("-"));
            }
            if let Some(by) = change.moved {
                out += &format!(" by {:.1},{:.1}", by.x, by.y);
            }
            if let Some(Lines { removed, added, restyled }) = change.lines {
                out += &format!(" lines -{removed} +{added} ~{restyled}");
            }
            if let Some((removed, added)) = change.marks {
                out += &format!(" marks -{removed} +{added}");
            }
            for text in &change.texts {
                out += &format!(" [{} > {}]", text.was.as_deref().unwrap_or("-"), text.is.as_deref().unwrap_or("-"));
            }
            out + if change.picture { " picture" } else { "" }
        };
        found.changes.iter().map(one).collect()
    }

    /// The issue's example (#39285): the hole ⌀6 and ⌀8, its dimension, the width moved 5 mm up, a note.
    fn example() -> (Vec<Group>, Vec<Group>) {
        let at = p(100.0, 100.0);
        let mut old = plate(VIEW, at, 60.0, 3.0);
        old.extend([dimension(10, "⌀6", p(90.0, 90.0)), dimension(11, "60", p(130.0, 150.0))]);
        let mut new = plate(VIEW, at, 60.0, 4.0);
        new.extend([dimension(10, "⌀8", p(90.0, 90.0)), dimension(11, "60", p(130.0, 155.0)), note(12, "Deburr all edges", p(20.0, 40.0))]);
        (old, new)
    }

    #[test]
    fn the_example_gives_its_four_changes_and_nothing_else() {
        let (old, new) = example();
        let found = differences(&old, &new);
        let expected =
            ["Changed view lines -1 +1 ~0", "Changed dimension ⌀6 > ⌀8", "Added note - > Deburr all edges", "Moved dimension - > 60 by 0.0,5.0"];
        assert_eq!(told(&found), expected);
        assert_eq!(found.uncompared, []);
        // Each says where to look: the hole, the text, the note and the text again.
        let at: Vec<Vec2> = found.changes.iter().map(|change| change.at.unwrap()).collect();
        for (at, expected) in at.iter().zip([p(110.0, 110.0), p(90.0, 90.0), p(20.0, 40.0), p(130.0, 155.0)]) {
            assert!(at.dist(expected) < 1e-9, "{at:?} {expected:?}");
        }
        // The other way round what came went.
        let back = differences(&new, &old);
        let expected =
            ["Changed view lines -1 +1 ~0", "Changed dimension ⌀8 > ⌀6", "Removed note Deburr all edges > -", "Moved dimension - > 60 by 0.0,-5.0"];
        assert_eq!(told(&back), expected);
    }

    #[test]
    fn a_sheet_is_the_same_as_itself_however_its_lines_are_cut() {
        let (old, _) = example();
        assert_eq!(differences(&old, &old), Differences::default());
        let mut cut = old.clone();
        cut[0].items[0] = line(p(100.0, 100.0), p(123.0, 100.0));
        cut[0].items.push(stroke(vec![Seg2::Line { a: p(160.0, 100.0), b: p(140.0, 100.0) }, Seg2::Line { a: p(140.0, 100.0), b: p(123.0, 100.0) }]));
        cut[0].items[4] = stroke(vec![Seg2::Arc { center: p(110.0, 110.0), radius: 3.0, start: 1.0, sweep: -2.0 * PI }]);
        // The cross makes room for a text on it.
        cut[1].items[0] = line(p(105.0, 110.0), p(108.0, 110.0));
        cut[1].items.push(line(p(112.0, 110.0), p(115.0, 110.0)));
        assert_eq!(differences(&old, &cut), Differences::default());
    }

    #[test]
    fn a_value_that_changed_and_a_dimension_that_moved_are_told_apart() {
        let one = |said, at| vec![dimension(10, said, at)];
        let old = one("60", p(50.0, 50.0));
        assert_eq!(told(&differences(&old, &one("61", p(50.0, 50.0)))), ["Changed dimension 60 > 61"]);
        assert_eq!(told(&differences(&old, &one("60", p(50.0, 53.0)))), ["Moved dimension - > 60 by 0.0,3.0"]);
        // Both: one row that says both. Longer, the text keeps its middle.
        assert_eq!(told(&differences(&old, &one("160.5", p(50.0, 53.0)))), ["Changed dimension 60 > 160.5 by 0.0,3.0"]);
        // The same text in the same place on another line.
        let mut longer = old.clone();
        longer[0].items[0] = line(p(30.0, 50.0), p(65.0, 50.0));
        assert_eq!(told(&differences(&old, &longer)), ["Changed dimension - > 60 lines -0 +1 ~0"]);
    }

    #[test]
    fn a_view_that_moved_is_one_move_and_takes_what_is_drawn_for_it_along() {
        let by = p(30.0, -20.0);
        let sheet = |by: Vec2, radius: f64, dimension_by: Vec2| {
            let mut groups = plate(VIEW, p(100.0, 100.0) + by, 60.0, radius);
            groups.push(group(VIEW, ObjectKind::ViewLabel, vec![text("A", p(130.0, 160.0) + by)]));
            groups.push(dimension(10, "60", p(130.0, 150.0) + dimension_by));
            groups
        };
        let old = sheet(Vec2::ZERO, 3.0, Vec2::ZERO);
        let moved = "view by 30.0,-20.0";
        assert_eq!(told(&differences(&old, &sheet(by, 3.0, by))), [format!("Moved {moved}")]);
        assert_eq!(told(&differences(&old, &sheet(by, 4.0, by))), [format!("Changed {moved} lines -1 +1 ~0")]);
        // One that stayed on paper hasn't moved; one that went elsewhere has, apart from its view.
        assert_eq!(told(&differences(&old, &sheet(by, 3.0, Vec2::ZERO))), [format!("Moved {moved}")]);
        let further = differences(&old, &sheet(by, 3.0, by + p(0.0, 7.0)));
        assert_eq!(told(&further), [format!("Moved {moved}"), "Moved dimension - > 60 by 0.0,7.0".into()]);
    }

    #[test]
    fn what_a_sheet_could_not_draw_is_never_removed_or_added() {
        let (old, new) = example();
        let missing = |mut known: Vec<Known>| {
            known.push(Known { missing: Some("Hole1 fails".into()), ..Known::new(VIEW, ObjectKind::View, None) });
            known
        };
        let rest = [old[2].clone(), old[3].clone()];
        let found = differences_with((&rest, missing(known())), (&new, known()), None);
        // Nothing of the view is compared: its dimensions neither. The note on the sheet is.
        assert_eq!(told(&found), ["Added note - > Deburr all edges"]);
        let left_out = |older: Option<&str>, newer: Option<&str>| Uncompared {
            kind: ObjectKind::View,
            old: Some(VIEW),
            new: Some(VIEW),
            view: None,
            why: Why::Missing { older: older.map(Into::into), newer: newer.map(Into::into) },
        };
        assert_eq!(found.uncompared, [left_out(Some("Hole1 fails"), None)]);
        let found = differences_with((&old, known()), (&new[2..], missing(known())), None);
        assert_eq!(told(&found), ["Added note - > Deburr all edges"]);
        assert_eq!(found.uncompared, [left_out(None, Some("Hole1 fails"))]);
        // A view the newer drawing no longer has and the older couldn't draw isn't "removed" either.
        let found = differences_with((&[], missing(vec![])), (&new[4..], vec![]), None);
        assert_eq!(told(&found), ["Added note - > Deburr all edges"]);
        assert_eq!(found.uncompared, [Uncompared { new: None, ..left_out(Some("Hole1 fails"), None) }]);
    }

    /// What neither sheet shows wasn't compared, though both miss it for one reason: it may still have
    /// been edited. So with the centre marks a view leaves out on both; those it draws are compared.
    #[test]
    fn what_neither_sheet_could_draw_is_said() {
        let (old, _) = example();
        let lost = |object: u64, kind: ObjectKind| Known { missing: Some("its edge is gone".into()), ..of_view(object, kind) };
        let drawn: Vec<Group> = old.iter().filter(|group| group.object != 10).cloned().collect();
        let both = |known: Vec<Known>, new: &[Group]| differences_with((&drawn, known.clone()), (new, known), None);
        let left_out = |kind: ObjectKind, object: u64| Uncompared {
            kind,
            old: Some(object),
            new: Some(object),
            view: Some(VIEW),
            why: Why::Missing { older: Some("its edge is gone".into()), newer: Some("its edge is gone".into()) },
        };
        let found = both(vec![lost(10, ObjectKind::Dimension), of_view(11, ObjectKind::Dimension)], &drawn);
        assert_eq!((told(&found), &found.uncompared[..]), (vec![], &[left_out(ObjectKind::Dimension, 10)][..]));
        let marks = vec![lost(VIEW, ObjectKind::CentreMark), of_view(11, ObjectKind::Dimension)];
        let found = both(marks.clone(), &drawn);
        assert_eq!((told(&found), &found.uncompared[..]), (vec![], &[left_out(ObjectKind::CentreMark, VIEW)][..]));
        let unmarked: Vec<Group> = drawn.iter().filter(|group| group.kind != ObjectKind::CentreMark).cloned().collect();
        let found = both(marks, &unmarked);
        assert_eq!((told(&found), &found.uncompared[..]), (vec!["Changed view marks -1 +0".into()], &[left_out(ObjectKind::CentreMark, VIEW)][..]));
    }

    /// An annotation one of two unrelated drawings couldn't draw may be the one the other has: it is
    /// not compared, and that one neither came nor went. One that reads the same is taken first, and
    /// one more than those missing did come.
    #[test]
    fn an_annotation_a_sheet_could_not_draw_may_be_the_one_the_other_has() {
        let at = p(100.0, 100.0);
        let sheet = |view: u64, of: Vec<Group>| [plate(view, at, 60.0, 3.0), of].concat();
        let other = VIEW + 100;
        let missing = |object: u64, kind, words: Option<&str>| Known {
            words: words.map(Into::into),
            missing: Some("its edge is gone".into()),
            ..of_view(object, kind)
        };
        let shown = |object: u64, kind, words: Option<&str>| Known { words: words.map(Into::into), ..Known::new(object, kind, Some(other)) };
        let dimension_there = sheet(other, vec![dimension(110, "60", p(130.0, 150.0))]);
        let (bare, lost) = (sheet(VIEW, vec![]), missing(10, ObjectKind::Dimension, None));
        let known_there = vec![shown(110, ObjectKind::Dimension, None)];
        let found = differences_with((&bare, vec![lost.clone()]), (&dimension_there, known_there.clone()), None);
        assert_eq!((told(&found), found.uncompared.len()), (vec![], 1), "{found:?}");
        assert_eq!((found.uncompared[0].old, found.uncompared[0].new), (Some(10), Some(110)));
        let found = differences_with((&dimension_there, known_there), (&bare, vec![lost]), None);
        assert_eq!((told(&found), found.uncompared.len()), (vec![], 1), "{found:?}");
        assert_eq!((found.uncompared[0].old, found.uncompared[0].new), (Some(110), Some(10)));
        // Frames, whose words are known: the one in the view's middle says something else.
        let frame = |object: u64, middle: Vec2| group(object, ObjectKind::FeatureFrame, vec![line(middle, middle + p(9.0, 0.0))]);
        let frames = sheet(other, vec![frame(111, p(130.0, 120.0)), frame(112, p(180.0, 160.0))]);
        let known = vec![shown(111, ObjectKind::FeatureFrame, Some("⌖ 0.2 A")), shown(112, ObjectKind::FeatureFrame, Some("⌖ 0.1 A"))];
        let found = differences_with((&bare, vec![missing(12, ObjectKind::FeatureFrame, Some("⌖ 0.1 A"))]), (&frames, known), None);
        assert_eq!(told(&found), ["Added feature_frame - > ⌖ 0.2 A"]);
        assert_eq!((found.uncompared[0].old, found.uncompared[0].new), (Some(12), Some(112)));
    }

    /// The example drawn again by hand in another file, so no id is the same.
    #[test]
    fn sheets_without_a_shared_history_pair_by_text_look_and_place() {
        let (old, new) = example();
        let renamed = |groups: Vec<Group>| groups.into_iter().map(|g| Group { object: g.object + 100, ..g }).collect::<Vec<_>>();
        let of = |known: Vec<Known>| known.into_iter().map(|k| Known { object: k.object + 100, view: Some(VIEW + 100), ..k }).collect::<Vec<_>>();
        let expected =
            ["Changed view lines -1 +1 ~0", "Changed dimension ⌀6 > ⌀8", "Added note - > Deburr all edges", "Moved dimension - > 60 by 0.0,5.0"];
        let (new, known_new) = (renamed(new), of(known()));
        assert_eq!(told(&differences_with((&old, known()), (&new, known_new.clone()), None)), expected);
        // A view the other file couldn't draw may be the one that is left over.
        let missing = Known { missing: Some("no body".into()), ..Known::new(VIEW, ObjectKind::View, None) };
        let found = differences_with((&[], vec![missing]), (&new, known_new), None);
        assert_eq!(told(&found), ["Added note - > Deburr all edges"]);
        assert_eq!((found.uncompared[0].old, found.uncompared[0].new), (Some(VIEW), Some(VIEW + 100)));
    }

    /// In one drawing, a note deleted and made again just as it was is no change, though its id is
    /// another. Made again elsewhere it is another note.
    #[test]
    fn an_object_made_again_as_it_was_is_no_change() {
        let old = [note(20, "Deburr all edges", p(20.0, 40.0)), note(21, "Paint", p(20.0, 30.0))];
        let new = [note(20, "Deburr all edges", p(20.0, 40.0)), note(22, "Paint", p(20.0, 30.0))];
        assert_eq!(told(&differences(&old, &new)), [""; 0]);
        let elsewhere = [new[0].clone(), note(22, "Paint", p(60.0, 30.0))];
        assert_eq!(told(&differences(&old, &elsewhere)), ["Added note - > Paint", "Removed note Paint > -"]);
    }

    #[test]
    fn a_view_that_lost_its_centre_marks_says_so() {
        let old = plate(VIEW, p(100.0, 100.0), 60.0, 3.0);
        assert_eq!(told(&differences(&old, &old[..1])), ["Changed view marks -1 +0"]);
        // Longer arms on the same circle don't follow it.
        let mut longer = old.clone();
        longer[1].items[0] = line(p(100.0, 110.0), p(120.0, 110.0));
        assert_eq!(told(&differences(&old, &longer)), ["Changed view marks -1 +1"]);
    }

    #[test]
    fn another_style_in_the_same_place_is_told_from_a_line_that_went() {
        let old = plate(VIEW, p(100.0, 100.0), 60.0, 3.0);
        let mut hidden = old.clone();
        if let Item::Stroke { pattern, .. } = &mut hidden[0].items[4] {
            *pattern = Some(Dashes { lengths_mm: vec![3.0, 1.5], phase_mm: 0.0 });
        }
        assert_eq!(told(&differences(&old, &hidden)), ["Changed view lines -0 +0 ~1"]);
    }

    #[test]
    fn a_table_tells_the_texts_that_differ() {
        let table = |cells: &[(&str, f64, f64)]| {
            let mut items = vec![line(p(200.0, 20.0), p(280.0, 20.0))];
            items.extend(cells.iter().map(|(said, x, y)| text(said, p(*x, *y))));
            [group(30, ObjectKind::TitleBlock, items)]
        };
        let old = table(&[("Bracket", 220.0, 30.0), ("A", 260.0, 30.0), ("1:1", 220.0, 24.0)]);
        let new = table(&[("Bracket", 220.0, 30.0), ("B", 260.0, 30.0), ("1:1", 220.0, 24.0), ("Steel", 260.0, 24.0)]);
        assert_eq!(told(&differences(&old, &new)), ["Changed title_block [A > B] [- > Steel]"]);
        assert_eq!(told(&differences(&new, &old)), ["Changed title_block [B > A] [Steel > -]"]);
        assert_eq!(told(&differences(&old, &old)), [""; 0]);
    }

    /// A text of a table that reads the same in another font, size or lean is one that differs, though
    /// only a word of its line is. Two texts that changed places differ too, but not those that make
    /// room for a new row.
    #[test]
    fn a_table_tells_a_text_that_is_lettered_otherwise_or_stands_elsewhere() {
        let table = |items: Vec<Item>| [group(30, ObjectKind::TitleBlock, [vec![line(p(200.0, 20.0), p(280.0, 20.0))], items].concat())];
        let lettered = |said: &str, middle: Vec2, how: fn(&mut TextRun)| {
            let mut item = text(said, middle);
            if let Item::Text(run) = &mut item {
                how(run);
            }
            item
        };
        let plain: fn(&mut TextRun) = |_| {};
        let title = |how| table(vec![lettered("Bracket", p(220.0, 30.0), how), text("A", p(260.0, 30.0))]);
        let ways: [fn(&mut TextRun); 3] = [|run| run.font = [1; 32], |run| run.scale = 0.0035, |run| run.slant = 0.2];
        for how in ways {
            assert_eq!(told(&differences(&title(plain), &title(how))), ["Changed title_block [Bracket > Bracket]"]);
            assert_eq!(told(&differences(&title(how), &title(how))), [""; 0]);
            // "Steel S235" in two runs, the second of them lettered otherwise.
            let two = |how| table(vec![text("Steel", p(225.0, 24.0)), lettered("S235", p(235.0, 24.0), how)]);
            assert_eq!(told(&differences(&two(plain), &two(how))), ["Changed title_block [Steel S235 > Steel S235]"]);
        }
        let rows = |said: &[&str]| table(said.iter().zip(0..).map(|(said, k)| text(said, p(220.0, 60.0 - 6.0 * f64::from(k)))).collect());
        assert_eq!(told(&differences(&rows(&["Bolt", "Nut"]), &rows(&["Nut", "Bolt"]))), ["Changed title_block [Bolt > Nut] [Nut > Bolt]"]);
        assert_eq!(told(&differences(&rows(&["Bolt", "Nut"]), &rows(&["Pin", "Bolt", "Nut"]))), ["Changed title_block [- > Pin]"]);
    }

    #[test]
    fn sheets_of_two_sizes_say_so_once() {
        let sheet = |size_mm| Sheet { size_mm, groups: &[], known: vec![] };
        let found = compare(&sheet(p(297.0, 210.0)), &sheet(p(420.0, 297.0)), TOL, &|_, _| None, &mut Work::new(1000)).unwrap();
        assert_eq!(told(&found), ["Changed sheet_border 297 × 210 mm > 420 × 297 mm"]);
    }

    #[test]
    fn a_picture_is_changed_the_same_or_not_told() {
        let shaded = |side: f64, by: f64| {
            let rect = Aabb2 { min: p(50.0 + by, 50.0), max: p(50.0 + by + side, 90.0) };
            [group(VIEW, ObjectKind::SheetImage, vec![Item::Picture(Picture { source: 1, rect, opacity: 1.0, clip: None })])]
        };
        let found = |new: &[Group], same| differences_with((&shaded(40.0, 0.0), vec![]), (new, vec![]), same);
        assert_eq!(found(&shaded(40.0, 0.0), Some(true)), Differences::default());
        assert_eq!(told(&found(&shaded(40.0, 0.0), Some(false))), ["Changed sheet_image picture"]);
        assert_eq!(told(&found(&shaded(40.0, 5.0), Some(true))), ["Moved sheet_image by 5.0,0.0"]);
        assert_eq!(told(&found(&shaded(45.0, 0.0), Some(true))), ["Changed sheet_image picture"]);
        let untold = found(&shaded(40.0, 0.0), None);
        assert!(untold.changes.is_empty() && untold.uncompared[0].why == Why::Picture);
    }

    /// A sheet at the record limit: 100 views of 249 lines each, one line of each 0.5 mm longer in the
    /// newer one, and 16,000 short lines that look alike, each an object of its own. It is told within
    /// the work a command allows, and one that isn't is refused.
    #[test]
    fn a_full_sheet_is_compared_within_its_work() {
        let full = |by: f64| {
            let view = |n: u64| {
                let at = p(20.0 * (n % 20) as f64, 25.0 * (n / 20) as f64);
                let bar = |k: u64| line(at + p(0.0, 0.08 * k as f64), at + p(if k == 7 { 15.0 + by } else { 15.0 }, 0.08 * k as f64));
                group(n + 1, ObjectKind::View, (0..249).map(bar).collect())
            };
            let mark = |n: u64| {
                let at = p((n % 400) as f64, 150.0 + (n / 400) as f64);
                group(1000 + n, ObjectKind::Fill, vec![line(at, at + p(0.4, 0.0))])
            };
            (0..100).map(view).chain((0..16_000).map(mark)).collect::<Vec<Group>>()
        };
        let (old, new) = (full(0.0), full(0.5));
        Scene::new(p(420.0, 297.0), new.clone()).validate().unwrap();
        assert!(new.iter().map(Group::records).sum::<usize>() > 95_000);
        fn sheet(groups: &[Group]) -> Sheet<'_> {
            Sheet { size_mm: p(420.0, 297.0), groups, known: vec![] }
        }
        let found = |new: &[Group], work| compare(&sheet(&old), &sheet(new), TOL, &|_, _| None, &mut Work::new(work));
        // The same drawing, and one that shares no id with it.
        let other: Vec<Group> = new.iter().map(|g| Group { object: g.object + 1_000_000, ..g.clone() }).collect();
        for new in [&new, &other] {
            let changes = found(new, 100_000_000).unwrap().changes;
            assert_eq!(changes.len(), 100);
            assert!(changes.iter().all(|change| change.lines == Some(Lines { removed: 0, added: 1, restyled: 0 })), "{:?}", changes[0]);
        }
        assert_eq!(found(&new, 100_000), Err(TooDetailed));
    }
}
