use cad_geom::det::DetMath;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_geom::drawing_sheet::{self, Orientation, PaperSize};
use solidcraft_geom::drawing_view::NamedView;

use super::*;
use crate::drawing::Source;
use crate::drawing::view::{View, ViewKind, ViewPlace};
use crate::drawing_view::{ViewDirection, ViewOverrides};
use crate::format::DRAWING;
use crate::ids::IdSource;
use crate::persistent_name::MAX_NAME_LEN;

const SEED: u64 = 4896;
/// The body every reference here is on, and the feature that made it.
const BODY: &str = "Box";
const FEATURE: u64 = 7;

fn body_corner(edges: &[&str]) -> BodyPoint {
    BodyPoint {
        body: BODY.into(),
        origin_feature: FEATURE,
        edges: edges.iter().map(|e| e.to_string()).collect(),
        centre: false,
        end_of_first: None,
        extreme: None,
        extreme_along: None,
        path: Vec::new(),
    }
}

fn corner(edges: &[&str]) -> ModelPoint {
    ModelPoint::Body(body_corner(edges))
}

fn edge(name: &str) -> ModelEdge {
    ModelEdge { body: BODY.into(), origin_feature: FEATURE, name: name.into(), path: Vec::new() }
}

/// A drawing of one design on one A3 sheet, its front view at 1:2 at (150, 150), and on the view a
/// linear dimension between two corners, an edge's length and an angle between two edges: their
/// ids, in the order they were added.
fn measured() -> (Drawing, [u64; 3]) {
    let mut id_source = IdSource::seeded(SEED);
    let a3 = drawing_sheet::Sheet::standard(PaperSize::A3, Orientation::Landscape);
    let mut d = Drawing::new("Box", "en", "Sheet 1", a3, None, &BTreeSet::new(), &mut id_source).unwrap();
    let source = d.allocate_id(&mut id_source).unwrap();
    d.sources.push(Source { id: source, path: None });
    let (view, sheet) = (d.allocate_id(&mut id_source).unwrap(), d.sheets[0].id);
    let kind = ViewKind::Base { source, view: ViewDirection::Named(NamedView::Front) };
    let settings = ViewOverrides { scale: Some("1:2".parse().unwrap()), ..ViewOverrides::default() };
    d.add_views([Arc::new(View {
        id: view,
        sheet,
        kind,
        place: ViewPlace::At([150.0, 150.0]),
        settings,
        reference_shown_percent: 0.0,
        centre_marks: None,
        breaks: None,
        label: None,
        rotation: 0.0,
        name: String::new(),
    })]);
    let kinds = [
        DimensionKind::Linear {
            a: corner(&["F1:front|F1:bottom", "F1:front|F1:left"]),
            b: corner(&["F1:front|F1:bottom", "F1:front|F1:right"]),
            direction: LinearDirection::Horizontal,
            reading: Reading::Projected,
        },
        DimensionKind::Length { edge: edge("F1:front|F1:top"), direction: LinearDirection::Aligned, reading: Reading::True },
        DimensionKind::Angle {
            a: edge("F1:front|F1:top").into(),
            b: edge("F2:chamfer|F1:front").into(),
            reading: Reading::Projected,
            other_side: true,
        },
    ];
    let texts = [TextPlace::Centred, TextPlace::At([0.0, -20.0]), TextPlace::At([12.5, 30.0])];
    let mut added = [0; 3];
    for ((kind, text), id) in kinds.into_iter().zip(texts).zip(&mut added) {
        *id = d.allocate_id(&mut id_source).unwrap();
        d.add_dimensions([Arc::new(Dimension {
            id: *id,
            view,
            kind,
            offset_mm: -10.0,
            text,
            decimals: 2,
            override_text: None,
            tolerance: None,
            role: Default::default(),
            last_good: None,
            from_model: None,
            tolerance_from: None,
            text_height: None,
            text_direction: None,
            length_format: None,
            alternate_unit: None,
            first_end: None,
            second_end: None,
            jogged: false,
            extension_from_point: false,
            extension_beside_round: false,
        })]);
    }
    d.validate().unwrap();
    (d, added)
}

fn file(d: &Drawing) -> Value {
    serde_json::from_str(&d.to_json().unwrap()).unwrap()
}

/// Dimension `id` in a drawing's file.
fn dim<'a>(v: &'a mut Value, id: &str) -> &'a mut Value {
    v["dimensions"].as_array_mut().unwrap().iter_mut().find(|x| x["id"] == id).unwrap()
}

/// Why `d`'s file, changed by `edit`, is refused, or "read".
fn refused(d: &Drawing, edit: impl FnOnce(&mut Value)) -> String {
    let mut v = file(d);
    edit(&mut v);
    Drawing::from_json(&v.to_string()).map_or_else(|e| e.to_string(), |_| "read".into())
}

/// A dimension saves its text height only when it sets one of its own; otherwise it follows the
/// drawing's, an older dimension having no key reads the same, and anything but a height in 1 to
/// 50 mm is refused.
#[test]
fn a_dimensions_text_height_is_saved_only_when_it_sets_one() {
    let (d, added) = measured();
    let id = ids::encode(added[0]);
    let v = file(&d);
    assert!(v["dimensions"][0].get("text_height").is_none(), "unset keeps the drawing's");
    let mut taller = d.clone();
    Arc::make_mut(&mut taller.dimensions[0]).text_height = Some(7.0);
    let mut v = file(&taller);
    dim(&mut v, &id)["text_height"] = json!(7.0);
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().dimensions[0].text_height, Some(7.0));
    for hostile in [json!(0.5), json!(50.5)] {
        let why = refused(&d, |v| dim(v, &id)["text_height"] = hostile.clone());
        assert_ne!(why, "read", "{hostile}");
        assert!(why.contains("1 to 50"), "{why}");
    }
    for hostile in [json!("7"), json!([7.0])] {
        assert_ne!(refused(&d, |v| dim(v, &id)["text_height"] = hostile.clone()), "read", "{hostile}");
    }
}

/// A dimension saves its length format only when it sets one of its own (#27833), as the drawing
/// writes its own; otherwise it follows the drawing's, an older dimension having no key reads the
/// same, and a fraction no drawing rounds to, or anything but a format, is refused.
#[test]
fn a_dimensions_length_format_is_saved_only_when_it_sets_one() {
    use crate::drawing::length_format::LengthFormat;
    let (d, added) = measured();
    let id = ids::encode(added[0]);
    assert!(dim(&mut file(&d), &id).get("length_format").is_none(), "unset follows the drawing's");
    for (format, saved) in [
        (LengthFormat::Decimal, json!("decimal")),
        (LengthFormat::FractionalInch { denominator: 64 }, json!({"fractional_inch": {"denominator": 64}})),
    ] {
        let mut own = d.clone();
        let at = own.dimension_index(added[0]).unwrap();
        Arc::make_mut(&mut own.dimensions[at]).length_format = Some(format);
        let mut v = file(&own);
        assert_eq!(dim(&mut v, &id)["length_format"], saved);
        let read = Drawing::from_json(&v.to_string()).unwrap();
        assert_eq!(read.dimension(added[0]).map(|d| d.length_format), Some(Some(format)));
    }
    let why = refused(&d, |v| dim(v, &id)["length_format"] = json!({"fractional_inch": {"denominator": 12}}));
    assert!(why.contains("1/2, 1/4"), "{why}");
    for hostile in [json!("thirds"), json!(16), json!({"fractional_inch": {}}), json!({"fractional_inch": {"denominator": 300}})] {
        assert_ne!(refused(&d, |v| dim(v, &id)["length_format"] = hostile.clone()), "read", "{hostile}");
    }
}

/// A broken view keeps its linear, length and angle dimensions (#34337: an angle on a broken view
/// was refused whatever its edges), through a save and a read, and still refuses a kind the break
/// can't lay out yet, a radius.
#[test]
fn broken_views_keep_linear_and_angle_dimensions_and_refuse_unmapped_dimension_kinds() {
    use crate::drawing::view::ViewBreaks;
    use solidcraft_geom::drawing_break::Band;

    let (mut drawing, _) = measured();
    Arc::make_mut(&mut drawing.views[0]).breaks = Some(ViewBreaks {
        line_angle: -std::f64::consts::FRAC_PI_2,
        shortening_axis: [1.0, 0.0],
        bands: vec![Band { start: 40.0, end: 80.0, gap_mm: 6.0 }],
    });
    drawing.validate().unwrap();
    assert_eq!(drawing.dimensions.len(), 3);
    assert_eq!(Drawing::from_json(&drawing.to_json().unwrap()).unwrap(), drawing);
    let mut radial = drawing.clone();
    let angle = radial.dimensions.iter().position(|dimension| matches!(dimension.kind, DimensionKind::Angle { .. })).unwrap();
    Arc::make_mut(&mut radial.dimensions[angle]).kind = DimensionKind::Radial { edge: edge("F3:hole"), diameter: false, linear: None };
    let why = radial.validate().unwrap_err().to_string();
    assert!(why.contains("a radial, sphere, cone, chain, baseline or ordinate dimension on a broken view"), "{why}");
}

/// A dimension saves what it measures by name, its offset, its text's place and its decimals, and
/// nothing it leaves out. The dimensions save by id, whatever order they were added in, and read
/// back as saved, the same bytes again; a file that lists them in another order reads by id. An
/// older drawing reads with none, and a drawing with none writes none.
#[test]
fn dimensions_save_what_they_measure_and_read_back_as_saved() {
    let (d, added) = measured();
    let [linear_id, length_id, angle_id] = added.map(ids::encode);
    let view = ids::encode(d.views[0].id);
    let mut v = file(&d);
    let box_corner = |edges: [&str; 2]| json!({"body": "Box", "origin_feature": 7, "edges": edges});
    assert_eq!(
        *dim(&mut v, &linear_id),
        json!({
            "id": linear_id, "view": view,
            "kind": {"linear": {
                "a": box_corner(["F1:front|F1:bottom", "F1:front|F1:left"]),
                "b": box_corner(["F1:front|F1:bottom", "F1:front|F1:right"]),
                "direction": "horizontal", "reading": "projected"
            }},
            "offset_mm": -10.0, "text": "centred", "decimals": 2
        })
    );
    let length = dim(&mut v, &length_id).clone();
    let top_edge = json!({"body": "Box", "origin_feature": 7, "name": "F1:front|F1:top"});
    assert_eq!(length["kind"], json!({"length": {"edge": top_edge, "direction": "aligned", "reading": "true"}}));
    assert_eq!(length["text"], json!({"at": [0.0, -20.0]}));
    assert_eq!(dim(&mut v, &angle_id)["kind"]["angle"]["other_side"], json!(true));
    let mut one_side = v.clone();
    dim(&mut one_side, &angle_id)["kind"]["angle"].as_object_mut().unwrap().remove("other_side");
    let one_side = Drawing::from_json(&one_side.to_string()).unwrap();
    assert_eq!(dim(&mut file(&one_side), &angle_id)["kind"]["angle"].get("other_side"), None, "the usual side, not written");
    let listed: Vec<u64> = v["dimensions"].as_array().unwrap().iter().map(|x| ids::decode(x["id"].as_str().unwrap()).unwrap()).collect();
    let mut by_id = added.to_vec();
    by_id.sort_unstable();
    assert_eq!(listed, by_id);
    let reopened = Drawing::from_json(&d.to_json().unwrap()).unwrap();
    assert_eq!(reopened, d);
    assert_eq!(reopened.to_json().unwrap(), d.to_json().unwrap());
    let mut other_order = v.clone();
    other_order["dimensions"].as_array_mut().unwrap().reverse();
    assert_eq!(Drawing::from_json(&other_order.to_string()).unwrap(), d);
    let mut unsorted = d.clone();
    unsorted.dimensions.reverse();
    assert_eq!(unsorted.validate().unwrap_err().to_string(), "a drawing lists its dimensions by id");
    let mut none = d.clone();
    none.dimensions.clear();
    assert_eq!(file(&none).get("dimensions"), None, "no dimensions, none written");
    let older = json!({
        "format": DRAWING.format_string(1), "id": "0000000000002", "name": "Old", "sources": [], "language": "en",
        "sheets": [{"id": "0000000000001", "name": "S", "sheet": {"size": {"standard": "a4"}}}]
    });
    assert!(Drawing::from_json(&older.to_string()).unwrap().dimensions.is_empty());
}

/// A drawing saved before end styles reads with none, ends every line in a filled arrow and saves
/// the same bytes again. A sheet's style and those of a dimension's two ends save by name and read
/// back; an end's own wins over its sheet's, alone, and a name no style has is refused.
#[test]
fn end_styles_save_by_name_and_older_drawings_keep_filled_arrows() {
    use solidcraft_geom::paper::annotate::EndStyle;
    let (d, [linear, length, angle]) = measured();
    let saved = d.to_json().unwrap();
    assert!(["terminator", "first_end", "second_end"].iter().all(|key| !saved.contains(key)), "no end style, none written");
    let reopened = Drawing::from_json(&saved).unwrap();
    assert_eq!(reopened.to_json().unwrap(), saved);
    assert!(reopened.dimensions.iter().all(|one| reopened.dimension_ends(one) == [EndStyle::FilledArrow; 2]));
    assert_eq!(reopened.sheet_terminator(0), EndStyle::FilledArrow);

    let mut v = file(&d);
    v["sheets"][0]["terminator"] = json!("oblique");
    dim(&mut v, &ids::encode(linear))["first_end"] = json!("dot");
    dim(&mut v, &ids::encode(angle))["second_end"] = json!("none");
    let styled = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(styled.sheet_terminator(0), EndStyle::Oblique);
    let ends = |id| styled.dimension_ends(styled.dimension(id).unwrap());
    assert_eq!(ends(linear), [EndStyle::Dot, EndStyle::Oblique], "only its first end is its own");
    assert_eq!(ends(angle), [EndStyle::Oblique, EndStyle::None], "only its second end is its own");
    assert_eq!(ends(length), [EndStyle::Oblique; 2], "the sheet's");
    assert_eq!(Drawing::from_json(&styled.to_json().unwrap()).unwrap(), styled);
    assert_eq!(file(&styled)["sheets"][0]["terminator"], json!("oblique"));

    let unknown = refused(&d, |v| v["sheets"][0]["terminator"] = json!("arrow"));
    assert!(unknown.contains("arrow"), "{unknown}");
    let unknown = refused(&d, |v| dim(v, &ids::encode(linear))["second_end"] = json!(3));
    assert_ne!(unknown, "read");
}

/// Only a jogged radius saves `jogged` (#33719); it is read back, and any other dimension's is refused.
#[test]
fn only_a_radius_is_saved_jogged() {
    let (d, [linear, length, _]) = measured();
    assert!(!d.to_json().unwrap().contains("\"jogged\""));
    let why = refused(&d, |v| dim(v, &ids::encode(linear))["jogged"] = json!(true));
    assert!(why.contains("only a radius has a jogged line"), "{why}");
    let radius = |diameter: bool| {
        let mut v = file(&d);
        let one = dim(&mut v, &ids::encode(length));
        one["kind"] = json!({"radial": {"edge": one["kind"]["length"]["edge"], "diameter": diameter}});
        one["jogged"] = json!(true);
        Drawing::from_json(&v.to_string())
    };
    let jogged = radius(false).unwrap();
    assert!(jogged.dimension(length).unwrap().jogged);
    assert_eq!(Drawing::from_json(&jogged.to_json().unwrap()).unwrap(), jogged);
    assert!(radius(true).is_err());
}

/// A dimension placed now saves no `extension_from_point` mark, so its extension lines start past a
/// visible edge in line with them (#32542). A drawing saved before then (format 32 without this change
/// in its `format_pending`) marks its linear and length dimensions as it opens, but not its angle, so each draws
/// as it did; the mark is saved and read back.
#[test]
fn an_older_drawings_extension_lines_keep_starting_from_their_points() {
    let (d, [linear, length, angle]) = measured();
    assert!(d.dimensions.iter().all(|one| !one.extension_from_point));
    assert!(!d.to_json().unwrap().contains("extension_from_point"), "a dimension placed now saves no mark");
    let mut v = file(&d);
    let before: Vec<String> = DRAWING.pending_names().into_iter().filter(|name| name != "dimension-extension-from-point").collect();
    v["format"] = json!(DRAWING.format_string(32));
    v["format_pending"] = json!(before);
    let older = Drawing::from_json(&v.to_string()).unwrap();
    let marked = |id| older.dimension(id).unwrap().extension_from_point;
    assert_eq!([marked(linear), marked(length), marked(angle)], [true, true, false]);
    let saved = older.to_json().unwrap();
    assert_eq!(dim(&mut serde_json::from_str::<Value>(&saved).unwrap(), &ids::encode(linear))["extension_from_point"], json!(true), "{saved}");
    assert_eq!(Drawing::from_json(&saved).unwrap(), older, "and keeps it");
}

/// A drawing from before extension lines started past a rounded corner's round (#44296; format 39
/// without this change in its `format_pending`) marks its linear and length dimensions as it opens,
/// but not its angle, so each draws as it did; the mark is saved and read back. A dimension placed
/// now has none.
#[test]
fn an_older_drawings_extension_lines_keep_starting_beside_a_round() {
    let (d, [linear, length, angle]) = measured();
    assert!(!d.to_json().unwrap().contains("extension_beside_round"), "a dimension placed now saves no mark");
    let mut v = file(&d);
    v["format"] = json!(DRAWING.format_string(39));
    v["format_pending"] = json!(DRAWING.pending_names().into_iter().filter(|name| name != "dimension-extension-past-round").collect::<Vec<_>>());
    let older = Drawing::from_json(&v.to_string()).unwrap();
    let marked = |id| older.dimension(id).unwrap().extension_beside_round;
    assert_eq!([marked(linear), marked(length), marked(angle)], [true, true, false]);
    assert!(d.dimensions.iter().chain(&older.dimensions).all(|one| !one.extension_from_point), "no other mark");
    assert_eq!(Drawing::from_json(&older.to_json().unwrap()).unwrap(), older, "and keeps it");
}

/// What reading refuses, each rule by name, on both sides of every cap: the view a dimension is
/// on, the names, the feature and the path of its references, a corner's edges, its direction and
/// reading, its offset and text place, its decimals and its text, its id, how many there are, and
/// fields it doesn't know.
#[test]
fn the_dimensions_rules_are_kept_on_reading() {
    let (d, added) = measured();
    let [linear_id, length_id, angle_id] = added.map(ids::encode);
    let rule = |id: &str, rule: &str| format!("damaged drawing: dimension {id}: {rule}");
    let nothing = ids::encode(99);
    let on = format!("it is on view {nothing}, which the drawing doesn't have");
    assert_eq!(refused(&d, |v| dim(v, &linear_id)["view"] = json!(nothing)), rule(&linear_id, &on));
    // Names: the body's 1 to 512 bytes, an edge's and a corner's edges' 1 to `MAX_NAME_LEN` (an
    // edge is named after two or more faces, whose names can each take 512 bytes, #24361), without
    // control characters.
    let names = "a name in a reference is 1 to 512 bytes, without control characters";
    let edge_names = format!("an edge's name in a reference is 1 to {MAX_NAME_LEN} bytes, without control characters");
    let body = |name: &str| refused(&d, |v| dim(v, &length_id)["kind"]["length"]["edge"]["body"] = json!(name));
    let edge_name = |name: &str| refused(&d, |v| dim(v, &angle_id)["kind"]["angle"]["b"]["name"] = json!(name));
    let corner_edge = |name: &str| refused(&d, |v| dim(v, &linear_id)["kind"]["linear"]["a"]["edges"][1] = json!(name));
    for fits in ["x".repeat(512), "é".repeat(256), "F1:front|F1:top".into()] {
        assert_eq!([body(&fits), edge_name(&fits), corner_edge(&fits)], ["read", "read", "read"], "{} bytes", fits.len());
    }
    for long in ["x".repeat(513), "é".repeat(256) + "a", "x".repeat(MAX_NAME_LEN)] {
        let expected = [rule(&length_id, names), "read".into(), "read".into()];
        assert_eq!([body(&long), edge_name(&long), corner_edge(&long)], expected, "{} bytes", long.len());
    }
    for broken in ["x".repeat(MAX_NAME_LEN + 1), String::new(), "two\nlines".into(), "nul\0".into()] {
        let expected = [rule(&length_id, names), rule(&angle_id, &edge_names), rule(&linear_id, &edge_names)];
        assert_eq!([body(&broken), edge_name(&broken), corner_edge(&broken)], expected, "{} bytes", broken.len());
    }
    // A corner is where 2 to 16 named edges meet.
    let edges = |n: usize| {
        refused(&d, |v| dim(v, &linear_id)["kind"]["linear"]["b"]["edges"] = json!((0..n).map(|i| format!("F1:e{i}")).collect::<Vec<_>>()))
    };
    let meet = rule(&linear_id, "a corner is where 2 to 16 named edges meet");
    assert_eq!([edges(0), edges(1), edges(2), edges(16), edges(17)], [meet.clone(), meet.clone(), "read".into(), "read".into(), meet]);
    // One named edge with `end_of_first` alone: the end of it no other edge reaches (#30320).
    let alone = |n: usize, centre: bool| {
        refused(&d, |v| {
            let b = &mut dim(v, &linear_id)["kind"]["linear"]["b"];
            b["edges"] = json!((0..n).map(|i| format!("F1:e{i}")).collect::<Vec<_>>());
            b["end_of_first"] = json!("alone");
            if centre {
                b["centre"] = json!(true);
            }
        })
    };
    let one = rule(&linear_id, "the end no other edge reaches is of a corner of one named edge");
    let of_two = rule(&linear_id, "the end of the first edge is of a corner of two edges");
    assert_eq!([alone(0, false), alone(1, false), alone(2, false), alone(1, true)], [one.clone(), "read".into(), one, of_two]);
    // One named circle or arc with `extreme`: its outermost point along the dimension's own
    // direction (#28247), never with a centre, an end or another edge, nor on an aligned dimension.
    let outermost = |n: usize, also: &str, direction: &str| {
        refused(&d, |v| {
            let linear = &mut dim(v, &linear_id)["kind"]["linear"];
            linear["direction"] = json!(direction);
            let b = &mut linear["b"];
            b["edges"] = json!((0..n).map(|i| format!("F3:e{i}")).collect::<Vec<_>>());
            b["extreme"] = json!("high");
            match also {
                "centre" => b["centre"] = json!(true),
                "end" => b["end_of_first"] = json!("start"),
                "unit" => b["extreme_along"] = json!([0.6, 0.8, 0]),
                "long" => b["extreme_along"] = json!([3, 4, 0]),
                "no side" => {
                    b["extreme_along"] = json!([1, 0, 0]);
                    b["extreme"] = Value::Null;
                }
                _ => {}
            }
        })
    };
    // The direction it was picked along (#36404) is a unit direction, of an outermost point only.
    let long = rule(&linear_id, "the direction an outermost point was picked along is a unit direction");
    let no_side = rule(&linear_id, "only an outermost point has a direction it was picked along");
    assert_eq!(
        [outermost(1, "unit", "horizontal"), outermost(1, "long", "horizontal"), outermost(1, "no side", "horizontal")],
        ["read".to_string(), long, no_side]
    );
    let one = rule(&linear_id, "an outermost point is of one named circle or arc");
    let aligned =
        rule(&linear_id, "an outermost point of a circle or an arc is on a dimension measured horizontally, vertically or along a direction");
    let read = || "read".to_string();
    assert_eq!(
        [outermost(1, "", "horizontal"), outermost(1, "", "vertical"), outermost(0, "", "horizontal"), outermost(2, "", "horizontal")],
        [read(), read(), one.clone(), one.clone()]
    );
    assert_eq!([outermost(1, "centre", "horizontal"), outermost(1, "end", "horizontal"), outermost(1, "", "aligned")], [one.clone(), one, aligned]);
    // A centre is of one named circle or arc, and saves as `centre`.
    let centred = |n: usize| {
        let mut v = file(&d);
        let b = &mut dim(&mut v, &linear_id)["kind"]["linear"]["b"];
        b["centre"] = json!(true);
        b["edges"] = json!((0..n).map(|i| format!("F3:e{i}")).collect::<Vec<_>>());
        let read = Drawing::from_json(&v.to_string()).map_err(|e| e.to_string())?;
        Ok::<_, String>(dim(&mut file(&read), &linear_id)["kind"]["linear"]["b"].clone())
    };
    let one = Err(rule(&linear_id, "a centre is of one named circle or arc"));
    assert_eq!([centred(0), centred(2)], [one.clone(), one]);
    assert_eq!(centred(1), Ok(json!({"body": "Box", "origin_feature": 7, "edges": ["F3:e0"], "centre": true})));
    // The feature that made the body, and the occurrence path.
    let feature = rule(&length_id, "a reference names the feature that made its body");
    assert_eq!(refused(&d, |v| dim(v, &length_id)["kind"]["length"]["edge"]["origin_feature"] = json!(0)), feature);
    let path = |p: Vec<u64>| refused(&d, |v| dim(v, &angle_id)["kind"]["angle"]["a"]["path"] = json!(p));
    let deep = rule(&angle_id, "an occurrence path is at most 64 occurrences, none of them 0");
    assert_eq!([path(vec![3; 64]), path(vec![3; 65]), path(vec![3, 0]), path(vec![])], ["read".into(), deep.clone(), deep, "read".to_string()]);
    // A direction to measure along that isn't zero, and a true length measured aligned.
    let along = |a: Value| refused(&d, |v| dim(v, &length_id)["kind"]["length"]["direction"] = json!({"along": a}));
    let zero = rule(&length_id, "the direction to measure along is zero or not finite");
    assert_eq!(along(json!([0.0, 0.0])), zero);
    assert!(along(json!([1e308, 1e308])).ends_with("is out of range"), "the file's own number check, before the record's");
    // A whole number passes the file's check but would save as one past it: the record refuses it.
    assert_eq!(along(json!([u64::MAX, 0])), rule(&length_id, "the direction to measure along is at most 1000000000 each way"));
    assert_eq!(along(json!([1_000_000_000, 1])), rule(&length_id, "a true length is measured aligned"), "1e9 each way passes");
    assert_eq!(along(json!([0.0, 2.0])), rule(&length_id, "a true length is measured aligned"), "along, read true");
    let projected_along = refused(&d, |v| {
        dim(v, &length_id)["kind"]["length"]["direction"] = json!({"along": [0.0, 2.0]});
        dim(v, &length_id)["kind"]["length"]["reading"] = json!("projected");
    });
    assert_eq!(projected_along, "read");
    let true_horizontal = refused(&d, |v| dim(v, &linear_id)["kind"]["linear"]["reading"] = json!("true"));
    assert_eq!(true_horizontal, rule(&linear_id, "a true length is measured aligned"));
    // On paper: the offset and the text's place.
    let paper = rule(&angle_id, "its offset and its text's place are at most 5000 mm on paper");
    let offset = |mm: f64| refused(&d, |v| dim(v, &angle_id)["offset_mm"] = json!(mm));
    let text = |at: [f64; 2]| refused(&d, |v| dim(v, &angle_id)["text"] = json!({"at": at}));
    assert_eq!([offset(5000.0), offset(-5000.0), offset(5000.001), offset(-5000.001)], ["read".into(), "read".into(), paper.clone(), paper.clone()]);
    assert_eq!([text([5000.0, -5000.0]), text([5000.001, 0.0]), text([0.0, -5000.001])], ["read".into(), paper.clone(), paper]);
    // Decimals, and the text shown instead of the number.
    let decimals = |n: u64| refused(&d, |v| dim(v, &angle_id)["decimals"] = json!(n));
    assert_eq!([decimals(0), decimals(6), decimals(7)], ["read".into(), "read".into(), rule(&angle_id, "it shows at most 6 decimals")]);
    assert!(decimals(256).starts_with("damaged drawing: "), "past a u8");
    let instead = |text: &str| refused(&d, |v| dim(v, &linear_id)["override_text"] = json!(text));
    let text_rule = rule(&linear_id, "the text shown instead of its number is 1 to 1024 bytes");
    assert_eq!(
        [instead("≈80"), instead(&"x".repeat(1024)), instead(""), instead(&"x".repeat(1025))],
        ["read".into(), "read".into(), text_rule.clone(), text_rule]
    );
    // Its id is the drawing's: never another object's.
    let view_id = ids::encode(d.views[0].id);
    assert_eq!(refused(&d, |v| dim(v, &length_id)["id"] = json!(view_id)), format!("damaged drawing: two objects have the id {view_id}"));
    // Fields it doesn't know, at every level.
    let unknown: [fn(&mut Value, &str); 5] = [
        |v, id| dim(v, id)["label"] = json!("A"),
        |v, id| dim(v, id)["kind"]["linear"]["tolerance"] = json!(0.1),
        |v, id| dim(v, id)["kind"]["linear"]["a"]["point"] = json!([0.0, 0.0, 0.0]),
        |v, id| dim(v, id)["text"] = json!({"at": [1.0, 2.0], "angle": 3.0}),
        |v, id| dim(v, id)["kind"] = json!({"baseline": {}}),
    ];
    for (i, edit) in unknown.into_iter().enumerate() {
        assert!(refused(&d, |v| edit(v, &linear_id)).starts_with("damaged drawing: "), "{i}");
    }
    // At most MAX_DIMENSIONS dimensions.
    let many = |n: usize| {
        let mut v = file(&d);
        let one = dim(&mut v, &linear_id).clone();
        let copies = (1..=n as u64).map(|i| {
            let mut copy = one.clone();
            copy["id"] = json!(ids::encode(i));
            copy
        });
        v["dimensions"] = Value::Array(copies.collect());
        Drawing::from_json(&v.to_string()).map(|d| d.dimensions.len()).map_err(|e| e.to_string())
    };
    assert_eq!(many(MAX_DIMENSIONS), Ok(MAX_DIMENSIONS));
    assert_eq!(many(MAX_DIMENSIONS + 1), Err(format!("damaged drawing: a drawing has at most {MAX_DIMENSIONS} dimensions")));
}

/// Two lines at 45° read 45°, and 135° on the other side, whichever way each runs: the angle
/// between their directions is 45° or 135° by how the kernel runs the edges.
#[test]
fn an_angle_between_lines_reads_the_same_whichever_way_they_run() {
    let (acute, obtuse) = (45f64.to_radians(), 135f64.to_radians());
    for between in [acute, obtuse] {
        assert!((between_lines(between, false) - acute).abs() < 1e-12, "{between}");
        assert!((between_lines(between, true) - obtuse).abs() < 1e-12, "{between}");
    }
}

/// A radial dimension saves its edge, and `diameter` only when it is one; its edge keeps an edge's
/// rules, and it has no reading.
#[test]
fn a_radial_dimension_saves_its_edge_and_whether_it_is_a_diameter() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    let radial = |diameter| DimensionKind::Radial { edge: edge("F3:hole|F1:front"), diameter, linear: None };
    let kind = radial(true);
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 5.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        extension_beside_round: false,
    })]);
    d.validate().unwrap();
    let radial_id = ids::encode(id);
    let mut v = file(&d);
    let hole = json!({"body": "Box", "origin_feature": 7, "name": "F3:hole|F1:front"});
    assert_eq!(dim(&mut v, &radial_id)["kind"], json!({"radial": {"edge": hole, "diameter": true}}));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    dim(&mut v, &radial_id)["kind"]["radial"].as_object_mut().unwrap().remove("diameter");
    let radius = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(radius.dimension(id).map(|r| &r.kind), Some(&radial(false)));
    assert_eq!(dim(&mut file(&radius), &radial_id)["kind"]["radial"].get("diameter"), None, "a radius, not written");
    let names =
        format!("damaged drawing: dimension {radial_id}: an edge's name in a reference is 1 to {MAX_NAME_LEN} bytes, without control characters");
    assert_eq!(refused(&d, |v| dim(v, &radial_id)["kind"]["radial"]["edge"]["name"] = json!("")), names);
    assert!(refused(&d, |v| dim(v, &radial_id)["kind"]["radial"]["reading"] = json!("true")).starts_with("damaged drawing: "));
}

/// A diameter shown as a linear dimension saves the way it runs, and reads back the same. Only a
/// diameter is shown so, never `aligned` (a circle has no segment to align with), and a way to
/// run along keeps a direction's rules.
#[test]
fn a_linear_diameter_saves_its_way_and_keeps_its_rules() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    let edge = edge("F3:hole|F1:front");
    let kind = DimensionKind::Radial { edge, diameter: true, linear: Some(LinearDirection::Vertical) };
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 5.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        alternate_unit: None,
        length_format: None,
        first_end: None,
        second_end: None,
        extension_from_point: false,
        jogged: false,
        extension_beside_round: false,
        role: Default::default(),
    })]);
    d.validate().unwrap();
    let radial_id = ids::encode(id);
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &radial_id)["kind"]["radial"]["linear"], json!("vertical"));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    let at = |what: &str| format!("damaged drawing: dimension {radial_id}: {what}");
    let radius = refused(&d, |v| dim(v, &radial_id)["kind"]["radial"]["diameter"] = json!(false));
    assert_eq!(radius, at("a radius is never shown as a linear dimension: only a diameter is"));
    let aligned = refused(&d, |v| dim(v, &radial_id)["kind"]["radial"]["linear"] = json!("aligned"));
    let no_segment = "a linear diameter runs horizontal, vertical or along a way: a circle has no segment to align with";
    assert_eq!(aligned, at(no_segment));
    let zero = refused(&d, |v| dim(v, &radial_id)["kind"]["radial"]["linear"] = json!({"along": [0.0, 0.0]}));
    assert_eq!(zero, at("the direction to measure along is zero or not finite"));
}

/// A dimension's own text direction is saved and read back; one saved without it follows its
/// drawing (none of its own), and a direction it doesn't know is refused.
#[test]
fn a_dimensions_own_text_direction_is_saved_and_an_old_one_follows_its_drawing() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind: DimensionKind::Radial { edge: edge("F3:hole|F1:front"), diameter: true, linear: None },
        offset_mm: 5.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: Some(TextDirection::Unidirectional),
        alternate_unit: None,
        length_format: None,
        first_end: None,
        second_end: None,
        extension_from_point: false,
        jogged: false,
        extension_beside_round: false,
        role: Default::default(),
    })]);
    d.validate().unwrap();
    let key = ids::encode(id);
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &key)["text_direction"], json!("unidirectional"));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    dim(&mut v, &key).as_object_mut().unwrap().remove("text_direction");
    let old = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(old.dimension(id).and_then(|r| r.text_direction), None, "follows its drawing");
    assert_eq!(dim(&mut file(&old), &key).get("text_direction"), None, "none of its own, not written");
    assert!(refused(&d, |v| dim(v, &key)["text_direction"] = json!("sideways")).starts_with("damaged drawing"));
}

/// A chain saves its points in order and its direction, and keeps its rules on reading: 3 to
/// [`MAX_CHAIN_POINTS`] points, each with a point's rules, a direction to measure along that isn't
/// zero, no reading (it reads projected) and no text instead of its members' numbers.
#[test]
fn a_chain_saves_its_points_in_order_and_keeps_its_rules() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    let hole = |n: u64| {
        let rim = format!("F{n}:hole|F1:front");
        ModelPoint::Body(BodyPoint { centre: true, ..body_corner(&[rim.as_str()]) })
    };
    let points = vec![corner(&["F1:front|F1:bottom", "F1:front|F1:left"]), hole(3), hole(4), hole(5)];
    let kind = DimensionKind::Chain { points, direction: LinearDirection::Horizontal };
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 8.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        extension_beside_round: false,
    })]);
    d.validate().unwrap();
    let chain_id = ids::encode(id);
    let mut v = file(&d);
    let first = json!({"body": "Box", "origin_feature": 7, "edges": ["F1:front|F1:bottom", "F1:front|F1:left"]});
    let centre = |n: u64| json!({"body": "Box", "origin_feature": 7, "edges": [format!("F{n}:hole|F1:front")], "centre": true});
    let saved = json!({"chain": {"points": [first, centre(3), centre(4), centre(5)], "direction": "horizontal"}});
    assert_eq!(dim(&mut v, &chain_id)["kind"], saved);
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    let rule = |rule: &str| format!("damaged drawing: dimension {chain_id}: {rule}");
    let count = |n: usize| {
        refused(&d, |v| {
            let points = &mut dim(v, &chain_id)["kind"]["chain"]["points"];
            let one = points[1].clone();
            *points = json!(vec![one; n]);
        })
    };
    let three_to = rule(&format!("a chain has 3 to {MAX_CHAIN_POINTS} points"));
    let counts = [count(0), count(2), count(3), count(MAX_CHAIN_POINTS), count(MAX_CHAIN_POINTS + 1)];
    assert_eq!(counts, [three_to.clone(), three_to.clone(), "read".into(), "read".into(), three_to]);
    let two_edges = refused(&d, |v| dim(v, &chain_id)["kind"]["chain"]["points"][2]["edges"] = json!(["F3:a", "F3:b"]));
    assert_eq!(two_edges, rule("a centre is of one named circle or arc"));
    let zero = refused(&d, |v| dim(v, &chain_id)["kind"]["chain"]["direction"] = json!({"along": [0.0, 0.0]}));
    assert_eq!(zero, rule("the direction to measure along is zero or not finite"));
    let instead = refused(&d, |v| dim(v, &chain_id)["override_text"] = json!("60"));
    assert_eq!(instead, rule("a chain shows its members' numbers, never a text instead"));
    let auxiliary = refused(&d, |v| dim(v, &chain_id)["role"] = json!("auxiliary"));
    assert_eq!(auxiliary, rule("a chain's members are normal dimensions, never auxiliary or exact"));
    let reading = refused(&d, |v| dim(v, &chain_id)["kind"]["chain"]["reading"] = json!("projected"));
    assert!(reading.starts_with("damaged drawing: "), "{reading}");
}

/// A baseline set saves its origin, its targets in the order given and its direction, and keeps
/// its rules on reading: 2 to [`MAX_SET_TARGETS`] targets (one is a linear dimension), each with a
/// point's rules, the origin too, a direction to measure along that isn't zero, no reading (it
/// reads projected) and no text instead of its members' numbers. Two targets may be one point.
#[test]
fn a_baseline_set_saves_its_origin_and_targets_and_keeps_its_rules() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    let hole = |n: u64| {
        let rim = format!("F{n}:hole|F1:front");
        ModelPoint::Body(BodyPoint { centre: true, ..body_corner(&[rim.as_str()]) })
    };
    let origin = corner(&["F1:front|F1:bottom", "F1:front|F1:left"]);
    let kind = DimensionKind::Baseline { origin, targets: vec![hole(4), hole(3), hole(5), hole(3)], direction: LinearDirection::Horizontal };
    let dimension = Dimension {
        id,
        view,
        kind,
        offset_mm: 8.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        extension_beside_round: false,
    };
    d.add_dimensions([Arc::new(dimension)]);
    d.validate().unwrap();
    let set_id = ids::encode(id);
    let mut v = file(&d);
    let first = json!({"body": "Box", "origin_feature": 7, "edges": ["F1:front|F1:bottom", "F1:front|F1:left"]});
    let centre = |n: u64| json!({"body": "Box", "origin_feature": 7, "edges": [format!("F{n}:hole|F1:front")], "centre": true});
    let saved = json!({"baseline": {"origin": first, "targets": [centre(4), centre(3), centre(5), centre(3)], "direction": "horizontal"}});
    assert_eq!(dim(&mut v, &set_id)["kind"], saved);
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    assert_eq!(d.to_json().unwrap(), Drawing::from_json(&d.to_json().unwrap()).unwrap().to_json().unwrap(), "the same bytes again");
    let rule = |rule: &str| format!("damaged drawing: dimension {set_id}: {rule}");
    let count = |n: usize| {
        refused(&d, |v| {
            let targets = &mut dim(v, &set_id)["kind"]["baseline"]["targets"];
            let one = targets[1].clone();
            *targets = json!(vec![one; n]);
        })
    };
    let two_to = rule(&format!("a baseline set has 2 to {MAX_SET_TARGETS} targets"));
    let counts = [count(0), count(1), count(2), count(MAX_SET_TARGETS), count(MAX_SET_TARGETS + 1)];
    assert_eq!(counts, [two_to.clone(), two_to.clone(), "read".into(), "read".into(), two_to]);
    let two_edges = refused(&d, |v| dim(v, &set_id)["kind"]["baseline"]["targets"][2]["edges"] = json!(["F3:a", "F3:b"]));
    assert_eq!(two_edges, rule("a centre is of one named circle or arc"));
    let no_origin = refused(&d, |v| dim(v, &set_id)["kind"]["baseline"]["origin"]["edges"] = json!(["F1:front|F1:bottom"]));
    assert_eq!(no_origin, rule(&format!("a corner is where 2 to {MAX_VERTEX_EDGES} named edges meet")));
    let zero = refused(&d, |v| dim(v, &set_id)["kind"]["baseline"]["direction"] = json!({"along": [0.0, 0.0]}));
    assert_eq!(zero, rule("the direction to measure along is zero or not finite"));
    let instead = refused(&d, |v| dim(v, &set_id)["override_text"] = json!("60"));
    assert_eq!(instead, rule("a set shows each target's number, never a text instead"));
    for (field, value) in [("reading", json!("projected")), ("points", json!([]))] {
        let unknown = refused(&d, |v| dim(v, &set_id)["kind"]["baseline"][field] = value);
        assert!(unknown.starts_with("damaged drawing: "), "{field}: {unknown}");
    }
    let unnamed = refused(&d, |v| {
        dim(v, &set_id)["kind"]["baseline"].as_object_mut().unwrap().remove("origin");
    });
    assert!(unnamed.starts_with("damaged drawing: "), "{unnamed}");
}

/// An ordinate set saves as a baseline set does, as `ordinate`, and has 1 to [`MAX_SET_TARGETS`]
/// targets: its origin shows 0 beside them. It keeps a set's other rules.
#[test]
fn an_ordinate_set_saves_its_origin_and_targets_and_keeps_its_rules() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    let origin = corner(&["F1:front|F1:bottom", "F1:front|F1:left"]);
    let target = ModelPoint::Body(BodyPoint { centre: true, ..body_corner(&["F3:hole|F1:front"]) });
    let kind = DimensionKind::Ordinate { origin, targets: vec![target], direction: LinearDirection::Vertical };
    let dimension = Dimension {
        id,
        view,
        kind,
        offset_mm: 8.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        extension_beside_round: false,
    };
    d.add_dimensions([Arc::new(dimension)]);
    d.validate().unwrap();
    let set_id = ids::encode(id);
    let mut v = file(&d);
    let first = json!({"body": "Box", "origin_feature": 7, "edges": ["F1:front|F1:bottom", "F1:front|F1:left"]});
    let hole = json!({"body": "Box", "origin_feature": 7, "edges": ["F3:hole|F1:front"], "centre": true});
    assert_eq!(dim(&mut v, &set_id)["kind"], json!({"ordinate": {"origin": first, "targets": [hole], "direction": "vertical"}}));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    let rule = |rule: &str| format!("damaged drawing: dimension {set_id}: {rule}");
    let count = |n: usize| {
        refused(&d, |v| {
            let targets = &mut dim(v, &set_id)["kind"]["ordinate"]["targets"];
            let one = targets[0].clone();
            *targets = json!(vec![one; n]);
        })
    };
    let one_to = rule(&format!("an ordinate set has 1 to {MAX_SET_TARGETS} targets"));
    let counts = [count(0), count(1), count(MAX_SET_TARGETS), count(MAX_SET_TARGETS + 1)];
    assert_eq!(counts, [one_to.clone(), "read".into(), "read".into(), one_to]);
    let instead = refused(&d, |v| dim(v, &set_id)["override_text"] = json!("60"));
    assert_eq!(instead, rule("a set shows each target's number, never a text instead"));
    let zero = refused(&d, |v| dim(v, &set_id)["kind"]["ordinate"]["direction"] = json!({"along": [0.0, 0.0]}));
    assert_eq!(zero, rule("the direction to measure along is zero or not finite"));
    let no_origin = refused(&d, |v| dim(v, &set_id)["kind"]["ordinate"]["origin"]["edges"] = json!(["F1:front|F1:bottom"]));
    assert_eq!(no_origin, rule(&format!("a corner is where 2 to {MAX_VERTEX_EDGES} named edges meet")));
}

/// A cylinder, a sphere or a cone dimension saves its face by name, and the face keeps a reference's rules.
#[test]
fn a_cylinder_sphere_or_cone_dimension_saves_its_face() {
    let face = ModelFace { body: BODY.into(), origin_feature: FEATURE, name: "F4:boss".into(), path: vec![3] };
    let kinds = [
        ("cylinder", DimensionKind::Cylinder { face: face.clone() }),
        ("sphere", DimensionKind::Sphere { face: face.clone() }),
        ("cone", DimensionKind::Cone { face: face.clone() }),
    ];
    for (key, kind) in kinds {
        let (mut d, _) = measured();
        let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
        d.add_dimensions([Arc::new(Dimension {
            id,
            view,
            kind,
            offset_mm: 6.0,
            text: TextPlace::Centred,
            decimals: 1,
            override_text: None,
            tolerance: None,
            role: Default::default(),
            last_good: None,
            from_model: None,
            tolerance_from: None,
            text_height: None,
            text_direction: None,
            length_format: None,
            alternate_unit: None,
            first_end: None,
            second_end: None,
            jogged: false,
            extension_from_point: false,
            extension_beside_round: false,
        })]);
        d.validate().unwrap();
        let encoded = ids::encode(id);
        let mut v = file(&d);
        let saved = json!({key: {"face": {"body": "Box", "origin_feature": 7, "name": "F4:boss", "path": [3]}}});
        assert_eq!(dim(&mut v, &encoded)["kind"], saved);
        assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
        let rule = |rule: &str| format!("damaged drawing: dimension {encoded}: {rule}");
        let changed = |field: &str, value: Value| refused(&d, |v| dim(v, &encoded)["kind"][key]["face"][field] = value);
        assert_eq!(changed("name", json!("")), rule("a name in a reference is 1 to 512 bytes, without control characters"));
        assert_eq!(changed("origin_feature", json!(0)), rule("a reference names the feature that made its body"));
        assert_eq!(changed("path", json!([0])), rule("an occurrence path is at most 64 occurrences, none of them 0"));
        assert!(changed("edges", json!(["F4:boss"])).starts_with("damaged drawing: "), "{key}: a face has no edges");
    }
}

/// An inch length shows the places it is asked for. 38.1 mm is 1.5 in (38.1 / 25.4 =
/// 1.5000000000000002), so 0, 1, 2 and 3 places read "2", "1.5", "1.50" and "1.500". 80 mm is
/// 80 / 25.4 = 3.1496062992125986 in: two places round it to "3.15", four keep "3.1496".
#[test]
fn an_inch_length_shows_the_decimals_it_asks_for() {
    let inch_and_a_half = 38.1;
    assert_eq!(reading_label(LabelKind::Length, inch_and_a_half, "in", 0), "2");
    assert_eq!(reading_label(LabelKind::Length, inch_and_a_half, "in", 1), "1.5");
    assert_eq!(reading_label(LabelKind::Length, inch_and_a_half, "in", 2), "1.50");
    assert_eq!(reading_label(LabelKind::Length, inch_and_a_half, "in", 3), "1.500");
    assert_eq!(reading_label(LabelKind::Diameter, inch_and_a_half, "in", 1), "⌀1.5");
    assert_eq!(reading_label(LabelKind::Length, 80.0, "in", 2), "3.15");
    assert_eq!(reading_label(LabelKind::Length, 80.0, "in", 4), "3.1496");
    assert_eq!(reading_label(LabelKind::Length, inch_and_a_half, "mm", 0), "38");
    assert_eq!(reading_label(LabelKind::Length, inch_and_a_half, "mm", 1), "38.1");
}

/// A half-way value rounds to even on its decimal digits, as the tolerance beside it does, whichever
/// way a unit's conversion leaves its last binary digit. 3/8 in is 9.525 mm, which reads back as
/// 0.37499999999999994 in: two places are 0.38, as 2 3/8 in (2.375 exactly) reads 2.38, and 7/8
/// and 1 3/8 in read 0.88 and 1.38. 1/8 in and 5/8 in round down to even, as before. In millimetres
/// 1.015 (1.0149999999999999) reads 1.02. An angle of 7.5° (7.499999999999999 back from radians)
/// reads 8° at no places, as 1.5° reads 2°, and 52.5° (52.50000000000001) reads 52°, as 2.5° reads 2°.
#[test]
fn a_half_way_value_rounds_to_even_whatever_its_conversion_left() {
    for (inches, places, expected) in [
        (0.375, 2, "0.38"),
        (2.375, 2, "2.38"),
        (0.875, 2, "0.88"),
        (1.375, 2, "1.38"),
        (0.125, 2, "0.12"),
        (0.625, 2, "0.62"),
        (0.0625, 3, "0.062"),
        (0.4375, 3, "0.438"),
    ] {
        assert_eq!(reading_label(LabelKind::Length, inches * 25.4, "in", places), expected, "{inches} in at {places} places");
    }
    assert_eq!(reading_label(LabelKind::Diameter, 9.525, "in", 2), "⌀0.38");
    assert_eq!(reading_label(LabelKind::Radius, 0.375 * 25.4, "inch", 2), "R0.38");
    assert_eq!(reading_label(LabelKind::Length, -0.375 * 25.4, "in", 2), "-0.38", "a hyphen-minus, as before");
    assert_eq!(reading_label(LabelKind::Length, 1.015, "mm", 2), "1.02");
    assert_eq!(reading_label(LabelKind::Length, 12.345, "mm", 2), "12.34");
    let degrees = |d: f64| d.to_radians();
    for (angle, places, expected) in [(7.5, 0, "8°"), (1.5, 0, "2°"), (52.5, 0, "52°"), (2.5, 0, "2°"), (22.5, 1, "22.5°")] {
        assert_eq!(reading_label(LabelKind::Angle, degrees(angle), "mm", places), expected, "{angle}° at {places} places");
    }
    // What the shared formatter can't show is written as it always was.
    assert_eq!(reading_label(LabelKind::Length, 1e13, "mm", 1), "10000000000000.0");
}

#[test]
fn a_profile_formats_half_way_dimensions_on_their_decimal_digits() {
    use crate::display_units::DecimalMarker;

    let number = NumberFormat { marker: DecimalMarker::Comma, trailing_zeros: false, ..NumberFormat::default() };
    let label = |kind, value, places| profiled_label(kind, value, "in", places, LengthFormat::Decimal, number);
    assert_eq!(label(LabelKind::Length, 9.525, 2), "0,38");
    assert_eq!(label(LabelKind::Length, 12.7, 2), "0,5");
    assert_eq!(label(LabelKind::Angle, 7.5_f64.to_radians(), 0), "8°");
    assert_eq!(label(LabelKind::Angle, 22.5_f64.to_radians(), 2), "22,50°");
}

/// The linear dimension of [`measured`] at 62.5 mm in a drawing with the built-in profile `profile`, new or
/// one that prints as it was saved, with `tolerance` and a text of its own: what it says, and the tolerance
/// as the sheet stacks it.
fn read_in_profile(
    profile: &str,
    prints_as_saved: bool,
    tolerance: DimensionTolerance,
    own_text: Option<&str>,
) -> (String, Option<ResolvedTolerance>) {
    let (mut d, [linear, ..]) = measured();
    d.drafting_profile = crate::drafting_profile::DraftingProfile::library().into_iter().find(|p| p.id == profile);
    assert!(d.drafting_profile.is_some(), "no built-in profile {profile}");
    d.prints_as_saved = prints_as_saved;
    let mut record = d.dimension(linear).unwrap().clone();
    (record.tolerance, record.override_text) = (Some(tolerance), own_text.map(String::from));
    let number = profiled_label(LabelKind::Length, 62.5, "mm", record.decimals, d.length_format, d.dimension_number_format("mm"));
    let value = Measured { value: 62.5, foreshortened: false };
    let shown = resolve_display(
        &record,
        record.tolerance.as_ref(),
        Some(value),
        Some(LabelKind::Length),
        Some(&number),
        "",
        "mm",
        d.length_format,
        d.tolerance_number_format(),
    );
    (shown.0.unwrap(), shown.1)
}

/// A new drawing writes a tolerance and both limits with the decimal mark of its profile, as the value
/// beside them. Words a user typed stay as they typed them.
#[test]
fn a_new_drawings_tolerances_have_its_profiles_decimal_mark() {
    let read = |tolerance, own_text| read_in_profile("iso_129_1", false, tolerance, own_text);
    let same = || DimensionTolerance::PlusMinus { plus: 0.05, minus: 0.05 };
    assert_eq!(read(same(), None), ("62,50 ±0,05".into(), Some(ResolvedTolerance::Inline("±0,05".into()))));
    let stacked = ResolvedTolerance::Stacked { before: "62,50".into(), upper: "+0,10".into(), lower: "−0,05".into(), after: String::new() };
    assert_eq!(read(DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.05 }, None), ("62,50 +0,10/−0,05".into(), Some(stacked)));
    let limits = ResolvedTolerance::Limits { before: String::new(), upper: "62,60".into(), lower: "62,45".into(), after: String::new() };
    assert_eq!(read(DimensionTolerance::Limits { upper: 62.6, lower: 62.45 }, None), ("62,60/62,45".into(), Some(limits)));
    assert_eq!(read(same(), Some("1.5 mm lip, {value}")).0, "1.5 mm lip, 62,50 ±0,05");
    assert_eq!(read(same(), Some("62.50 REF")), ("62.50 REF".into(), None));
}

/// A drawing that prints as it was saved keeps the point its tolerances and limits had, beside a value that
/// had the profile's comma already. A profile with a point writes them as it did: one that drops a value's
/// trailing zeros keeps a tolerance's.
#[test]
fn a_saved_drawings_tolerances_keep_their_point() {
    let unequal = || DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.05 };
    let limits = || DimensionTolerance::Limits { upper: 62.6, lower: 62.4 };
    let same = || DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.1 };
    let read = |profile, saved, tolerance| read_in_profile(profile, saved, tolerance, None).0;
    assert_eq!(read("iso_129_1", true, unequal()), "62,50 +0.10/−0.05");
    assert_eq!(read("iso_129_1", true, limits()), "62.60/62.40");
    for saved in [false, true] {
        assert_eq!(read("iso_decimal_point", saved, unequal()), "62.50 +0.10/−0.05");
        assert_eq!(read("asme_y14_5", saved, unequal()), "62.5 +0.10/−0.05");
        assert_eq!(read("asme_y14_5", saved, same()), "62.5 ±0.10");
        assert_eq!(read("asme_y14_5", saved, limits()), "62.60/62.40");
    }
}

/// Fractional inches change a length only where the unit is the inch. The decimal format, and
/// every other unit and an angle under the fractional one, read exactly as `reading_label` does.
#[test]
fn fractional_inches_apply_to_inch_lengths_only() {
    use crate::drawing::length_format::LengthFormat::{Decimal, FractionalInch};
    let sixteenths = FractionalInch { denominator: 16 };
    let inch_and_three_eighths = 34.925;
    assert_eq!(reading_label_in(LabelKind::Length, inch_and_three_eighths, "in", 3, sixteenths), "1 3/8");
    assert_eq!(reading_label_in(LabelKind::Length, inch_and_three_eighths, "inch", 0, sixteenths), "1 3/8", "the decimals are not used");
    assert_eq!(reading_label_in(LabelKind::Diameter, 12.7, "in", 2, sixteenths), "⌀1/2");
    assert_eq!(reading_label_in(LabelKind::Radius, 25.4, "in", 2, sixteenths), "R1");
    assert_eq!(reading_label_in(LabelKind::SphericalDiameter, 19.05, "in", 2, FractionalInch { denominator: 4 }), "S⌀3/4");
    // Everything else is the decimal it was.
    for (kind, value, units, decimals) in [
        (LabelKind::Length, inch_and_three_eighths, "mm", 2),
        (LabelKind::Length, inch_and_three_eighths, "cm", 1),
        (LabelKind::Length, inch_and_three_eighths, "ft", 4),
        (LabelKind::Length, inch_and_three_eighths, "in", 3),
        (LabelKind::Diameter, 20.0, "mm", 0),
        (LabelKind::Angle, 0.5, "in", 2),
    ] {
        assert_eq!(reading_label_in(kind, value, units, decimals, Decimal), reading_label(kind, value, units, decimals), "{kind:?} {units}");
        if units != "in" {
            assert_eq!(reading_label_in(kind, value, units, decimals, sixteenths), reading_label(kind, value, units, decimals), "{kind:?} {units}");
        }
    }
    assert_eq!(reading_label_in(LabelKind::Angle, 0.5, "in", 2, sixteenths), reading_label(LabelKind::Angle, 0.5, "in", 2), "an angle");
    assert_eq!(
        reading_label_in(LabelKind::Length, f64::NAN, "in", 2, sixteenths),
        reading_label(LabelKind::Length, f64::NAN, "in", 2),
        "not a number"
    );
}

/// A sphere's size reads S⌀ or SR, the diameter sign as a diameter's (ISO 129-1).
#[test]
fn a_spheres_label_is_sr_or_s_diameter() {
    assert_eq!(reading_label(LabelKind::SphericalDiameter, 20.0, "mm", 2), "S⌀20.00");
    assert_eq!(reading_label(LabelKind::SphericalRadius, 10.0, "mm", 1), "SR10.0");
    assert_eq!(reading_label(LabelKind::Diameter, 20.0, "mm", 0), "⌀20", "unchanged");
}

/// A length reads its sign, with a hyphen-minus as the drawing's other numbers (#15539), but one
/// that reads zero reads 0, never -0: -0, and a hair below zero, in millimetres and in inches. Past a
/// hair it keeps its sign and takes the decimals that show it.
#[test]
fn a_length_that_reads_zero_has_no_sign() {
    assert_eq!(reading_label(LabelKind::Length, -20.0, "mm", 2), "-20.00");
    assert_eq!(reading_label(LabelKind::Length, -0.006, "mm", 2), "-0.01", "rounds away from zero");
    for (value, units, decimals, zero) in [(-0.0, "mm", 2, "0.00"), (-0.00004, "mm", 2, "0.00"), (-0.00004, "m", 0, "0"), (-1e-6, "in", 2, "0.00")] {
        assert_eq!(reading_label(LabelKind::Length, value, units, decimals), zero, "{value} {units}");
        assert_eq!(reading_label(LabelKind::Length, -value, units, decimals), zero, "{} {units}", -value);
    }
    assert_eq!(reading_label(LabelKind::Length, -0.004, "mm", 2), "-0.004");
    assert_eq!(reading_label(LabelKind::Length, -4.0, "m", 2), "-0.004");
}

/// A length that would read 0 at its decimals takes the ones that show its first digit, in the
/// drawing's number style, as a hole callout's does (#43636). One that shows a digit already keeps
/// its text, and so do an angle, a fraction, and a length 6 decimals can't show.
#[test]
fn a_small_length_takes_the_decimals_that_show_it() {
    use crate::display_units::DecimalMarker;

    for (kind, mm, units, decimals, text) in [
        (LabelKind::Diameter, 4.0, "m", 2, "⌀0.004"),
        (LabelKind::Radius, 2.0, "m", 2, "R0.002"),
        (LabelKind::Length, 0.1, "in", 2, "0.004"),
        (LabelKind::Length, 0.004, "mm", 2, "0.004"),
        (LabelKind::Length, 0.4, "mm", 0, "0.4"),
        // Half-way, which rounds to an even 0; and a first digit at the last decimal but one.
        (LabelKind::Length, 5.0, "m", 2, "0.005"),
        (LabelKind::Length, 0.5, "mm", 0, "0.5"),
        (LabelKind::Length, 1.0, "m", 2, "0.001"),
        (LabelKind::Length, 0.0995, "mm", 0, "0.10"),
        (LabelKind::Length, 0.01, "m", 2, "0.00001"),
        // As they were.
        (LabelKind::Length, 6.0, "m", 2, "0.01"),
        (LabelKind::Length, 0.6, "mm", 0, "1"),
        (LabelKind::Length, 60.0, "m", 2, "0.06"),
        (LabelKind::Length, 0.0004, "m", 2, "0.00"),
        (LabelKind::Angle, 1e-5, "mm", 2, "0.00°"),
    ] {
        assert_eq!(reading_label(kind, mm, units, decimals), text, "{mm} mm in {units} at {decimals}");
    }
    let sixteenths = LengthFormat::FractionalInch { denominator: 16 };
    assert_eq!(reading_label_in(LabelKind::Length, 0.1, "in", 2, sixteenths), "0", "a fraction");
    let number = NumberFormat { marker: DecimalMarker::Comma, trailing_zeros: false, ..NumberFormat::default() };
    let styled = |mm: f64| profiled_label(LabelKind::Length, mm, "m", 2, LengthFormat::Decimal, number);
    assert_eq!((styled(4.0).as_str(), styled(0.0)), ("0,004", styled(0.000_01)));
}

/// The tolerance beside a small length has at least its decimals, and what the paper allows is read
/// from the number it shows, not from the 0 it would have shown (#43636). Limits have their own.
#[test]
fn a_small_lengths_tolerance_is_written_beside_the_number_it_shows() {
    let (drawing, added) = measured();
    let mut d = drawing.dimension(added[0]).unwrap().clone();
    let point = NumberFormat::default();
    let text = |d: &Dimension, mm: f64| {
        let shown = profiled_label(LabelKind::Length, mm, "m", d.decimals, LengthFormat::Decimal, point);
        let measured = Measured { value: mm, foreshortened: false };
        let (text, _, warnings) =
            resolve_display(d, d.tolerance.as_ref(), Some(measured), Some(LabelKind::Length), Some(&shown), "", "m", LengthFormat::Decimal, point);
        (text.unwrap(), warnings)
    };
    let allowed = |d: &Dimension, mm: f64| limits_shown_mm(d, d.tolerance.as_ref(), mm, "m", LengthFormat::Decimal, &point).unwrap();
    let is = |(low, high): (f64, f64), (lower, upper): (f64, f64)| (low - lower).abs() < 1e-9 && (high - upper).abs() < 1e-9;
    d.decimals = 2;
    d.tolerance = Some(DimensionTolerance::PlusMinus { plus: 1.0, minus: 1.0 });
    // The measurement is inside 0.004 ±0.001, so there is nothing to warn of.
    assert_eq!(text(&d, 4.0), ("0.004 ±0.001".into(), Vec::new()));
    assert!(is(allowed(&d, 4.0), (3.0, 5.0)), "{:?}", allowed(&d, 4.0));
    d.tolerance = Some(DimensionTolerance::PlusMinus { plus: 10.0, minus: 10.0 });
    assert_eq!(text(&d, 4.0).0, "0.004 ±0.010", "as many as the number");
    assert_eq!(text(&d, 40.0).0, "0.04 ±0.01", "one that showed a digit is as it was");
    d.tolerance = Some(DimensionTolerance::Limits { upper: 40.0, lower: 0.0 });
    assert_eq!(text(&d, 4.0).0, "0.04/0.00", "a limit of nothing stays 0");
    assert!(is(allowed(&d, 4.0), (0.0, 40.0)), "{:?}", allowed(&d, 4.0));
}

/// A dimension between two cylinders' silhouettes saves each one's face and side, and its
/// direction; each face keeps a reference's rules, a side is near or far, and it reads as the view
/// shows it (no `reading`).
#[test]
fn a_silhouettes_dimension_saves_each_face_and_side() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 1)).unwrap());
    let face = |name: &str| ModelFace { body: BODY.into(), origin_feature: FEATURE, name: name.into(), path: Vec::new() };
    let (a, b) = (Silhouette { face: face("F4:boss"), side: SilhouetteSide::Near }, Silhouette { face: face("F5:pin"), side: SilhouetteSide::Far });
    let kind = DimensionKind::Silhouettes { a, b, direction: LinearDirection::Vertical };
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 6.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        extension_beside_round: false,
    })]);
    d.validate().unwrap();
    let silhouettes = ids::encode(id);
    let mut v = file(&d);
    let face = |name: &str| json!({"body": "Box", "origin_feature": 7, "name": name});
    let saved = json!({"silhouettes": {"a": {"face": face("F4:boss"), "side": "near"}, "b": {"face": face("F5:pin"), "side": "far"}, "direction": "vertical"}});
    assert_eq!(dim(&mut v, &silhouettes)["kind"], saved);
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    let rule = |rule: &str| format!("damaged drawing: dimension {silhouettes}: {rule}");
    let changed = |edit: &dyn Fn(&mut Value)| refused(&d, |v| edit(&mut dim(v, &silhouettes)["kind"]["silhouettes"]));
    assert_eq!(changed(&|k| k["b"]["face"]["name"] = json!("")), rule("a name in a reference is 1 to 512 bytes, without control characters"));
    assert_eq!(changed(&|k| k["a"]["face"]["origin_feature"] = json!(0)), rule("a reference names the feature that made its body"));
    assert_eq!(changed(&|k| k["direction"] = json!({"along": [0.0, 0.0]})), rule("the direction to measure along is zero or not finite"));
    let malformed: [fn(&mut Value); 3] = [|k| k["a"]["side"] = json!("left"), |k| k["reading"] = json!("true"), |k| k["b"]["edges"] = json!([])];
    for edit in malformed {
        let why = changed(&edit);
        assert!(why.starts_with("damaged drawing: "), "{why}");
    }
}

/// A direction along a picked line saves as its plane coordinates and reads back as the same
/// direction: what W19a measures along.
#[test]
fn a_direction_along_a_line_saves_as_its_coordinates() {
    let along = LinearDirection::Along(Vec2::new(0.6, 0.8));
    assert_eq!(serde_json::to_value(along).unwrap(), json!({"along": [0.6, 0.8]}));
    assert_eq!(serde_json::from_value::<LinearDirection>(json!({"along": [0.6, 0.8]})).unwrap(), along);
    assert_eq!(serde_json::to_value(Reading::True).unwrap(), json!("true"));
}

/// A last good value saves only when there is one, reads back as saved, and an older drawing reads
/// with none.
#[test]
fn a_last_good_value_saves_only_when_there_is_one() {
    let (mut d, [linear, ..]) = measured();
    let id = ids::encode(linear);
    assert_eq!(dim(&mut file(&d), &id).get("last_good"), None, "none: not written");
    let at = d.dimension_index(linear).unwrap();
    Arc::make_mut(&mut d.dimensions[at]).last_good = Some(80.5);
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &id)["last_good"], json!(80.5));
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(read, d);
    assert_eq!(read.to_json().unwrap(), d.to_json().unwrap(), "the same bytes again");
    dim(&mut v, &id).as_object_mut().unwrap().remove("last_good");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().dimension(linear).unwrap().last_good, None);
}

/// A dimension brought in from the model saves which model dimension it shows, a sketch's constraint
/// or a feature's parameter, and reads back as saved; one with none writes none, and an older drawing
/// reads with none. `showing` finds the dimension that shows a model dimension, on any view, and a
/// file a hand edit doubled one in still opens, `showing` giving the first.
#[test]
fn a_dimension_saves_which_model_dimension_it_shows() {
    let (mut d, [linear, length, _]) = measured();
    let (linear_id, length_id) = (ids::encode(linear), ids::encode(length));
    assert_eq!(dim(&mut file(&d), &linear_id).get("from_model"), None, "none: not written");
    let width = ModelDimension::Sketch { sketch: 3, constraint: "c12".into() };
    let depth = ModelDimension::Feature { feature: 7, param: "Distance".into() };
    assert_eq!((d.showing(&width), d.showing(&depth)), (None, None));
    let at = |d: &Drawing, id| d.dimension_index(id).unwrap();
    let i = at(&d, linear);
    Arc::make_mut(&mut d.dimensions[i]).from_model = Some(width.clone());
    let j = at(&d, length);
    Arc::make_mut(&mut d.dimensions[j]).from_model = Some(depth.clone());
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &linear_id)["from_model"], json!({"sketch": {"sketch": 3, "constraint": "c12"}}));
    assert_eq!(dim(&mut v, &length_id)["from_model"], json!({"feature": {"feature": 7, "param": "Distance"}}));
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(read, d);
    assert_eq!(read.to_json().unwrap(), d.to_json().unwrap(), "the same bytes again");
    assert_eq!((read.showing(&width), read.showing(&depth)), (Some(linear), Some(length)));
    // Another constraint of the sketch, or the same id in another sketch, is another model dimension.
    assert_eq!(read.showing(&ModelDimension::Sketch { sketch: 3, constraint: "c13".into() }), None);
    assert_eq!(read.showing(&ModelDimension::Sketch { sketch: 4, constraint: "c12".into() }), None);
    assert_eq!(read.showing(&ModelDimension::Feature { feature: 3, param: "c12".into() }), None);
    // An older drawing has none.
    dim(&mut v, &linear_id).as_object_mut().unwrap().remove("from_model");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().dimension(linear).unwrap().from_model, None);
    // Doubled by hand: it opens, and the first dimension by id shows it.
    let mut doubled = file(&d);
    dim(&mut doubled, &length_id)["from_model"] = json!({"sketch": {"sketch": 3, "constraint": "c12"}});
    let read = Drawing::from_json(&doubled.to_string()).unwrap();
    assert_eq!(read.showing(&width), Some(linear.min(length)));
}

/// A dimension saves whose tolerance it shows (#39134), by the sketch dimension and never the
/// tolerance; one that follows none writes nothing, an older drawing's has none, and the name keeps
/// the rule of the one it shows. A model dimension the design doesn't have says nothing.
#[test]
fn a_dimension_saves_whose_tolerance_it_shows() {
    let (mut d, [linear, ..]) = measured();
    let id = ids::encode(linear);
    let plain = file(&d);
    assert_eq!(dim(&mut plain.clone(), &id).get("tolerance_from"), None, "none: not written");
    let width = ModelDimension::Sketch { sketch: 3, constraint: "c12".into() };
    let i = d.dimension_index(linear).unwrap();
    Arc::make_mut(&mut d.dimensions[i]).tolerance_from = Some(width.clone());
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &id)["tolerance_from"], json!({"sketch": {"sketch": 3, "constraint": "c12"}}));
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(read, d);
    assert!(read.dimension(linear).unwrap().own().is_plain(), "the tolerance isn't copied");
    assert_eq!(read.showing(&width), None, "it only borrows the tolerance: another may still show the dimension");
    dim(&mut v, &id).as_object_mut().unwrap().remove("tolerance_from");
    assert_eq!(v, plain, "an older drawing's reads with none");

    let rule = format!("dimension {id}: the model dimension whose tolerance it shows is named in 1 to 256 bytes, without control characters");
    for bad in [String::new(), "x".repeat(257), "c\n1".into()] {
        let said = refused(&d, |v| dim(v, &id)["tolerance_from"] = json!({"sketch": {"sketch": 3, "constraint": bad}}));
        assert!(said.ends_with(&rule), "{said}");
    }
    assert_eq!(Document::default().annotated(&width), None);
}

/// A model dimension's constraint id or parameter label is 1 to 256 bytes without control
/// characters, its kind one of the two, and nothing else is in it; a file with any other is refused.
#[test]
fn a_model_dimensions_rules_are_kept_on_reading() {
    let (d, [linear, ..]) = measured();
    let id = ids::encode(linear);
    let rule = format!("damaged drawing: dimension {id}: the model dimension it shows is named in 1 to 256 bytes, without control characters");
    let shows = |from: Value| refused(&d, |v| dim(v, &id)["from_model"] = from);
    let sketch = |name: &str| shows(json!({"sketch": {"sketch": 3, "constraint": name}}));
    let feature = |name: &str| shows(json!({"feature": {"feature": 7, "param": name}}));
    for fits in ["x".repeat(256), "é".repeat(128), "c1".into()] {
        assert_eq!([sketch(&fits), feature(&fits)], ["read", "read"], "{} bytes", fits.len());
    }
    for bad in [String::new(), "x".repeat(257), "c\n1".into(), "c\u{7}".into()] {
        assert_eq!([sketch(&bad), feature(&bad)], [rule.clone(), rule.clone()], "{bad:?}");
    }
    let damaged = [
        json!({"sketch": {"sketch": 3}}),
        json!({"sketch": {"sketch": -1, "constraint": "c1"}}),
        json!({"sketch": {"sketch": 3, "constraint": "c1", "param": "Distance"}}),
        json!({"view": {"view": 3, "name": "c1"}}),
        json!("sketch"),
        json!({"sketch": {"sketch": 3, "constraint": "c1"}, "feature": {"feature": 7, "param": "Distance"}}),
    ];
    for from in damaged {
        assert!(shows(from.clone()).starts_with("damaged drawing: "), "{from}");
    }
    // Any feature id reads: one the design no longer has only leaves its model dimension unshown.
    assert_eq!(shows(json!({"feature": {"feature": u64::MAX, "param": "Distance"}})), "read");
}

/// A last good value is from 0 to the largest number a drawing saves; a file with any other is
/// refused, and so is a record built with one that JSON can't hold.
#[test]
fn a_last_good_value_keeps_its_rule() {
    let (d, [linear, ..]) = measured();
    let id = ids::encode(linear);
    let with = |value: Value| refused(&d, |v| dim(v, &id)["last_good"] = value);
    for good in [json!(0.0), json!(-0.0), json!(5e-324), json!(80), json!(MAX_REAL)] {
        assert_eq!(with(good.clone()), "read", "{good}");
    }
    for bad in [json!(-5e-324), json!(-1.0)] {
        assert!(with(bad.clone()).contains("last good"), "{bad}: {}", with(bad.clone()));
    }
    // Past every drawing's largest number: the file's own check refuses it first.
    let past = MAX_REAL * (1.0 + f64::EPSILON);
    for bad in [json!(past), json!(f64::MAX), json!(-f64::MAX)] {
        assert_ne!(with(bad.clone()), "read", "{bad}");
    }
    let mut direct = d.clone();
    Arc::make_mut(&mut direct.dimensions[0]).last_good = Some(past);
    assert!(direct.validate().is_err());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut direct = d.clone();
        Arc::make_mut(&mut direct.dimensions[0]).last_good = Some(bad);
        assert!(direct.validate().is_err(), "{bad}");
    }
}

/// What dimensions last read goes into their records by drawing and dimension, leaving out a
/// dimension or a drawing no longer there and a value the record would refuse. A drawing with no
/// new value stays shared with the document it was copied from, and that document keeps none.
#[test]
fn keep_last_good_keeps_only_what_a_record_may_save() {
    let (first, [a, b, c]) = measured();
    let second = Drawing { id: first.id + 1, ..first.clone() };
    let (one, two) = (first.id, second.id);
    let mut doc = Document::new("Box");
    doc.drawings = vec![Arc::new(first), Arc::new(second)];
    let before = doc.clone();
    let values = BTreeMap::from([
        ((one, a), 80.0),
        ((one, b), MAX_REAL),
        ((one, c), MAX_REAL * 2.0),
        ((one, 1), 5.0),
        ((one, u64::MAX), 5.0),
        ((two + 1, a), 5.0),
    ]);
    doc.keep_last_good(&values);
    let read = |doc: &Document, drawing: usize, id| doc.drawings[drawing].dimension(id).unwrap().last_good;
    assert_eq!([read(&doc, 0, a), read(&doc, 0, b), read(&doc, 0, c)], [Some(80.0), Some(MAX_REAL), None]);
    assert_eq!([read(&doc, 1, a), read(&doc, 1, b), read(&doc, 1, c)], [None; 3], "another drawing's dimensions, with the same ids");
    assert!(Arc::ptr_eq(&doc.drawings[1], &before.drawings[1]), "no new value: still shared");
    assert_eq!(read(&before, 0, a), None, "the document it was copied from keeps none");
    doc.drawings.iter().for_each(|d| d.validate().unwrap());
    let kept = doc.clone();
    doc.keep_last_good(&values);
    assert!(Arc::ptr_eq(&doc.drawings[0], &kept.drawings[0]), "the same values again: still shared");
}

/// Whatever a read hands over, at every boundary and over random bit patterns, the saved record is
/// one a file can open: a design is never lost to its last good values.
#[test]
fn keep_last_good_never_writes_a_record_a_file_refuses() {
    let (d, [linear, ..]) = measured();
    let id = d.id;
    let mut doc = Document::new("Box");
    doc.drawings = vec![Arc::new(d)];
    let tricky = [0.0, -0.0, 5e-324, MAX_REAL, MAX_REAL * (1.0 + f64::EPSILON), -1.0, 1e12, f64::MAX, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    let mut bits = 0x9E37_79B9_7F4A_7C15_u64;
    let random = std::iter::repeat_with(|| {
        bits = bits.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
        f64::from_bits(bits)
    });
    for value in tricky.into_iter().chain(random.take(2000)) {
        doc.keep_last_good(&BTreeMap::from([((id, linear), value)]));
        let saved = doc.drawings[0].to_json().unwrap();
        let read = Drawing::from_json(&saved).unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(read.dimension(linear).unwrap().last_good, doc.drawings[0].dimension(linear).unwrap().last_good, "{value}");
    }
}

/// A lost edge's leads, from its body's face names: the blend face that rounds it and a piece of that
/// face (a later cut's), then the edges they bound, then the faces of the feature that made it, at most
/// 16, no face twice. Another fillet's face rounds another edge, so it leads nowhere. A `~k` on the
/// name finds the same blend; a name no blend rounds leads to its makers' faces only, as a face's
/// does, and a name that doesn't read, or whose feature made nothing here, leads nowhere.
#[test]
fn lost_leads_list_the_blend_then_its_edges_then_the_makers_faces() {
    let blends = ["F5:blend:F1:+z|F1:-y", "F5:blend:F1:+z|F1:-y#[F1:+x,F7:+z]", "F6:blend:F1:+x|F1:+z"];
    let mut faces: Vec<String> = ["F1:+z", "F1:-y", "F1:+x"].into_iter().chain(blends).map(String::from).collect();
    faces.extend((0..40).map(|k| format!("F1:face:{k}")));
    let leads = Leads::new(BODY, &faces);
    // Edges 0, 1, 3 and 5 bound the blend or its piece; 2 and 4 don't.
    let edge_faces = [vec![0, 3], vec![1, 3], vec![0, 2], vec![3, 4], vec![2, 5], vec![4, 1]];
    let lead_face = |index: usize| Candidate::Face { body: BODY.into(), index };
    let lead_edge = |index: usize| Candidate::Edge { body: BODY.into(), index };
    let box_faces = |n: usize| [0, 1, 2].into_iter().chain(6..).take(n).map(lead_face);
    let mut expected = vec![lead_face(3), lead_face(4), lead_edge(0), lead_edge(1), lead_edge(3), lead_edge(5)];
    expected.extend(box_faces(10));
    let found = leads.for_edge("F1:+z|F1:-y", &edge_faces);
    assert_eq!(found, expected);
    assert_eq!(found.len(), MAX_CANDIDATES);
    assert_eq!(leads.for_edge("F1:+z|F1:-y~2", &edge_faces), expected, "a numbered edge's blend");
    let makers: Vec<Candidate> = box_faces(MAX_CANDIDATES).collect();
    assert_eq!(leads.for_edge("F1:-y|F1:+x", &edge_faces), makers, "no blend rounds it");
    assert_eq!(leads.for_face("F1:+z"), makers, "a face's");
    assert!(leads.for_edge("F1:+z|", &edge_faces).is_empty(), "a name that doesn't read");
    assert!(leads.for_edge("F9:+z|F9:-y", &edge_faces).is_empty(), "a feature that made nothing here");
}

/// Quarter arcs of radius `r` round `c` in the plane z = 0, from `from` degrees, as a tessellated edge.
fn arc_at(c: [f64; 2], r: f64, from: f64) -> (usize, Vec<Vec3>) {
    let at = |d: f64| Vec3::new(c[0] + r * (from + d).to_radians().det_cos(), c[1] + r * (from + d).to_radians().det_sin(), 0.0);
    (0, (0..=9).map(|i| at(f64::from(i) * 10.0)).collect())
}

/// Pieces are one circle only when every one lies on it: another centre or radius, however near, is
/// another circle, and a straight piece isn't a circle. Pieces too short to read a circle from alone
/// are read together, so short arcs of one circle are it and of two circles aren't; a piece of only
/// two points could be a chord, and no pieces are none.
#[test]
fn pieces_are_one_circle_only_when_they_all_lie_on_it() {
    let c = [40.0, 15.0];
    let first = arc_at(c, 6.0, 0.0);
    let found = one_circle(&[first.clone(), arc_at(c, 6.0, 180.0)]).unwrap();
    assert!(found.dist(Vec3::new(40.0, 15.0, 0.0)) < 1e-9, "{found:?}");
    assert!(one_circle(std::slice::from_ref(&first)).is_some());
    assert!(one_circle(&[first.clone(), arc_at([40.0 + 1e-9, 15.0], 6.0, 180.0)]).is_some(), "rounding is the same circle");
    assert!(one_circle(&[first.clone(), arc_at([40.0 + 1e-3, 15.0], 6.0, 180.0)]).is_none(), "another centre");
    assert!(one_circle(&[first.clone(), arc_at(c, 6.0 + 1e-3, 180.0)]).is_none(), "another radius");
    let above: Vec<Vec3> = arc_at(c, 6.0, 180.0).1.iter().map(|p| Vec3::new(p.x, p.y, 5.0)).collect();
    assert!(one_circle(&[first.clone(), (1, above)]).is_none(), "the same circle moved along its axis");
    let tilted: Vec<Vec3> = arc_at(c, 6.0, 180.0).1.iter().map(|p| Vec3::new(40.0, p.y, p.x - 40.0)).collect();
    assert!(one_circle(&[first.clone(), (1, tilted)]).is_none(), "round another axis");
    let line: Vec<Vec3> = (0..5).map(|i| Vec3::new(f64::from(i), 0.0, 0.0)).collect();
    assert!(one_circle(&[first.clone(), (1, line)]).is_none(), "a straight piece");
    assert!(one_circle(&[first.clone(), (1, first.1[..3].to_vec())]).is_some(), "too short to read, but on it");
    let off: Vec<Vec3> = first.1[..3].iter().map(|p| Vec3::new(p.x + 1e-3, p.y, p.z)).collect();
    assert!(one_circle(&[first.clone(), (1, off)]).is_none(), "too short to read, and off it");
    assert!(one_circle(&[first.clone(), (1, first.1[..2].to_vec())]).is_none(), "two points could be a chord");
    let short = |c: [f64; 2]| (1, arc_at(c, 6.0, 180.0).1[..3].to_vec());
    let three = (0, first.1[..3].to_vec());
    assert!(one_circle(&[three.clone(), short(c)]).is_some(), "short arcs of one circle, read together");
    assert!(one_circle(&[three, short([45.0, 15.0])]).is_none(), "short arcs of two circles of one radius");
    assert!(one_circle(&[]).is_none());
}

/// Faces lie on one cone when they share its apex, its axis's way and its half-angle, within the
/// cylinder's margins: a double cone's other half (the same apex and axis line, facing the other
/// way) is another surface, and so is a cone whose half-angle or apex is off by more.
#[test]
fn faces_lie_on_one_cone_by_its_apex_axis_and_half_angle() {
    let cone = |apex: Vec3, axis: Vec3, half_angle: f64| Curved::Cone(Cone { apex, axis, half_angle });
    let a = cone(Vec3::ZERO, Vec3::Z, 0.5);
    assert!(a.same(&cone(Vec3::new(1e-7, 0.0, 0.0), Vec3::Z, 0.5 + 1e-6), 1e-6));
    assert!(!a.same(&cone(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), 0.5), 1e-6), "a double cone's other half");
    assert!(!a.same(&cone(Vec3::ZERO, Vec3::Z, 0.5 + 1e-3), 1e-6), "another half-angle");
    assert!(!a.same(&cone(Vec3::new(1e-3, 0.0, 0.0), Vec3::Z, 0.5), 1e-6), "another apex");
    assert!(!a.same(&Curved::Sphere(Sphere { center: Vec3::ZERO, radius: 1.0 }), 1e-6));
}

/// A text is read as a template: `{value}` the measured number, doubled braces a brace each, and a
/// text written with [`text_literal`] comes back as its own characters, which is how an older
/// drawing's text is carried over.
#[test]
fn a_text_template_fills_its_value_and_keeps_literal_braces() {
    assert_eq!(text_shown("2× {value} THRU", Some("⌀6.00")), "2× ⌀6.00 THRU");
    assert_eq!(text_shown("{value}", Some("6.00")), "6.00");
    assert_eq!(text_shown("{value} / {value}", Some("6")), "6 / 6");
    assert_eq!(text_shown("2× {value}", None), "2× ?", "nothing measured to show");
    assert!(text_shows_value("TYP {value}") && !text_shows_value("SEE NOTE") && !text_shows_value("{{value}}"));
    for old in ["SEE NOTE", "{value}", "a {b} c", "}{", "{{x}}", "Ø6 {THRU"] {
        let kept = text_literal(old);
        assert_eq!(text_shown(&kept, Some("9")), old, "an older text shows what it showed");
        assert!(!text_shows_value(&kept), "{old}: and stays words");
    }
}

// A sphere's contour and a cone's silhouette end where the faces do, whatever curves the faces'
// rim edges are (#13011). Each body is turned so its sphere sits at the origin and its cone's axis
// runs along z; each expected value is a closed form. Where a rim edge is a circle, a line or an
// ellipse the cut is exact (1e-9). Where the record holds it as a B-spline fitted to where two
// surfaces meet (a hole in a ball), the cut is exact on that spline, which is within the edge's
// own tolerance of the closed form.

/// `a` with `b` joined to it, or cut from it.
fn joined(a: solidcraft_kernel::Body, b: solidcraft_kernel::Body) -> solidcraft_kernel::Body {
    solidcraft_kernel::boolean(&a, &b, solidcraft_kernel::BoolOp::Union).unwrap().unwrap()
}
fn less(a: solidcraft_kernel::Body, b: solidcraft_kernel::Body) -> solidcraft_kernel::Body {
    solidcraft_kernel::boolean(&a, &b, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap()
}

fn dimension_cylinder(cut: bool, frame: Mat) -> (Document, Model, ModelBody) {
    let mut doc = Document::new("Face dimensions");
    let feature = doc
        .add_feature(
            crate::FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "5".into(),
                height: "8".into(),
                operation: crate::Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
    let mut body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 8.0).unwrap();
    if cut {
        // The chord at x = 3 leaves the round at x = -5 and a flat at x = 3.
        let tool = solidcraft_kernel::box_solid(Vec3::new(3.0, -6.0, -1.0), Vec3::new(6.0, 6.0, 9.0)).unwrap();
        body = less(body, tool);
    }
    let mut b = ModelBody::new(BODY.into(), body, feature);
    b.names = crate::naming::NameCell::known(Arc::new((0..b.body.face_count()).map(|i| format!("F{feature}:face:{i}")).collect()));
    doc.body_offsets.insert(BODY.into(), frame);
    let state = crate::ModelState::default().with_bodies(vec![b.clone()]);
    let model = Model::showing(&doc, Arc::new(state));
    (doc, model, b)
}

fn dimension_frames() -> [Mat; 2] {
    [crate::IDENTITY, [[0.6, 0.8, 0.0, 0.0], [-0.48, 0.36, 0.8, 0.0], [0.64, -0.48, 0.6, 0.0], [17.0, 2.0, 3.0, 1.0]]]
}

fn dimension_face(body: &ModelBody, index: usize) -> ModelFace {
    // Model dimensions already have a saved face name when they reach the measurement code.
    let name = face_names(body)[index].clone();
    ModelFace { body: body.name.clone(), origin_feature: body.feature, name, path: Vec::new() }
}

/// A point on any edge of a body finds that edge, wherever the body is placed (#42580): on a whole
/// cylinder its two rims and the seam its side closes along, and on one cut flat its arcs and
/// straight edges. The point is the edge's own curve's, 0.37 of the way along it, so it is on that
/// edge alone. 0.004 off a rim, square to its plane and away from the body, still finds it: less
/// than the 0.0128 (a thousandth of the 12.8 diagonal) a point may be off a drawn edge.
#[test]
fn a_point_on_an_edge_finds_it_on_a_placed_body() {
    for (frame, cut) in dimension_frames().into_iter().flat_map(|frame| [(frame, false), (frame, true)]) {
        let (doc, model, b) = dimension_cylinder(cut, frame);
        let edges = b.body.edge_count();
        assert_eq!(edges, if cut { 6 } else { 3 }, "the cylinder's edges");
        for e in 0..edges {
            let curve = b.body.edge_curve(e).unwrap();
            let [t0, t1] = curve.interval();
            let on = curve.point(t0 + (t1 - t0) * 0.37).unwrap();
            let mut picker = Picker::new(&doc, &model, &[]);
            let at = |p: Vec3| EdgePick::Point(apply_point(&frame, p));
            assert_eq!(picker.edge(&at(on)).unwrap(), (0, e), "cut {cut}, edge {e} at {on:?}");
            if let Some(out) = [(0.0, -1.0), (8.0, 1.0)].into_iter().find(|(z, _)| (on.z - z).abs() < 1e-9).map(|(_, out)| out) {
                assert_eq!(picker.edge(&at(on + Vec3::Z * (0.004 * out))).unwrap(), (0, e), "cut {cut}, off edge {e}");
            }
        }
    }
}

/// An edge that is only nearly round has no centre to pick (#42580). The rod's rim is an ellipse
/// with half axes 10 and 10.012, in quarters. The circle through a quarter's ends and middle leaves
/// it by 0.001 halfway between them, and a centre is read only to a hundred-thousandth of the part's
/// size, 0.0003 here. By its index and by a point on it, it is no circle. The same rod with one
/// radius, 10, has a centre at every quarter.
#[test]
fn a_nearly_round_edge_has_no_centre_to_pick() {
    for (across, round) in [(10.012, false), (10.0, true)] {
        let corner = |x: f64, y: f64| Vec2::new(x * 10.0, y * across);
        let turn = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)].map(|(x, y)| corner(x, y));
        let quarter = |k: usize| Seg2::Conic { a: turn[k], apex: turn[k] + turn[k + 1], b: turn[k + 1], w: 0.5f64.sqrt() };
        let outer = cad_values::Loop2 { segs: (0..4).map(quarter).collect() };
        let rod = solidcraft_kernel::extrude(&Plane::XY, &[cad_values::Region2 { outer, holes: vec![] }], 0.0, 8.0).unwrap().pop().unwrap();
        let b = ModelBody::new(BODY.into(), rod, FEATURE);
        let (doc, _, _) = dimension_cylinder(false, crate::IDENTITY);
        let mut doc = doc;
        doc.body_offsets.clear();
        let model = Model::showing(&doc, Arc::new(crate::ModelState::default().with_bodies(vec![b.clone()])));
        let mut rims = 0;
        for index in 0..b.body.edge_count() {
            let curve = b.body.edge_curve(index).unwrap();
            let [t0, t1] = curve.interval();
            let at = curve.point(t0 + (t1 - t0) * 0.37).unwrap();
            let rim = curve.point(t0).unwrap().z == curve.point(t1).unwrap().z;
            rims += usize::from(rim);
            for pick in [EdgePick::Index { body: BODY.into(), index }, EdgePick::Point(at)] {
                assert_eq!(doc.edge_is_round(&model, &pick, &[]), rim && round, "{across}, edge {index}");
            }
        }
        assert!(rims >= 2, "{across}: {rims} rims");
    }
}

/// A cylinder's two end discs, each written as a radius revolved about the axis with the disc's own
/// plane as its net, are flat faces (#36626). The ends of a cylinder of radius 5 from z 0 to z 8 have
/// their middles on the axis there, and face out of the material: down at z 0 and up at z 8,
/// whichever way the revolution runs (`forward`).
#[test]
fn a_disc_written_as_a_flat_revolution_is_a_flat_face_that_faces_out() {
    use solidcraft_kernel::api::record::brep::Surface;
    for (frame, forward) in dimension_frames().into_iter().flat_map(|frame| [(frame, true), (frame, false)]) {
        let (doc, _, mut b) = dimension_cylinder(false, frame);
        let mut record = b.body.try_record().unwrap().clone();
        let mut discs = Vec::new();
        for (index, face) in record.faces.iter_mut().enumerate() {
            let Surface::Plane { origin, u_axis, v_axis } = &face.surface else { continue };
            let (origin, u_axis, v_axis) = (Vec3::from(*origin), Vec3::from(*u_axis), Vec3::from(*v_axis));
            let [[u0, u1], [v0, v1]] = face.domain;
            // The plane as a net over the face's domain, in the same (u, v): its trims stay as they are.
            let at = |u: f64, v: f64| -> [f64; 3] { (origin + u_axis * u + v_axis * v).into() };
            face.nurbs = Some(
                Surface::Spline {
                    u_knots: vec![u0, u0, u1, u1],
                    v_knots: vec![v0, v0, v1, v1],
                    points: vec![vec![at(u0, v0), at(u0, v1)], vec![at(u1, v0), at(u1, v1)]],
                }
                .into(),
            );
            let centre = [0.0, 0.0, origin.z];
            face.surface = Surface::PlacedRevolution {
                profile: Box::new(Curve::Line { start: centre, end: [5.0, 0.0, origin.z] }),
                origin: centre,
                axis: [0.0, 0.0, 1.0],
                matrix: crate::IDENTITY,
                forward,
            };
            discs.push((index, origin.z));
        }
        assert_eq!(discs.len(), 2, "a cylinder has two flat ends");
        b.body = solidcraft_kernel::Body::from_record(record).unwrap();
        let model = Model::showing(&doc, Arc::new(crate::ModelState::default().with_bodies(vec![b.clone()])));
        for &(index, z) in &discs {
            let out = if z < 4.0 { -Vec3::Z } else { Vec3::Z };
            let flat = doc.flat_face(&model, &dimension_face(&b, index)).unwrap().expect("a disc is flat");
            assert!(flat.normal.dist(apply_vector(&frame, out)) < 1e-9, "z {z}, forward {forward}: {flat:?}");
            assert!(flat.middle.dist(apply_point(&frame, Vec3::new(0.0, 0.0, z))) < 1e-5, "z {z}, forward {forward}: {flat:?}");
        }
        // The round side isn't flat.
        let side = (0..b.body.face_count()).find(|i| discs.iter().all(|(disc, _)| disc != i)).unwrap();
        assert_eq!(doc.flat_face(&model, &dimension_face(&b, side)).unwrap(), None);
    }
}

fn dimension_points(found: &Found, value: f64, expected: &[Vec3]) {
    assert!((found.measured.value - value).abs() < 1e-8, "value: {:?}", found.measured);
    assert_eq!(found.points.len(), expected.len());
    for point in expected {
        assert!(found.points.iter().any(|p| p.dist(*point) < 1e-8), "expected {point:?} in {:?}", found.points);
    }
}

#[test]
fn exact_face_dimensions_pick_the_round_and_flat_overall_bounds() {
    for frame in dimension_frames() {
        let (doc, model, _) = dimension_cylinder(true, frame);
        let basis = Plane::new(Vec3::ZERO, apply_vector(&frame, Vec3::X), apply_vector(&frame, Vec3::Z)).unwrap();
        let DimensionKind::Faces { a, b, direction } = doc.overall_kind(&model, BODY, &[], &basis, false).unwrap() else {
            panic!("expected a face-to-face overall dimension");
        };
        let got = Lookup::new(&doc, &model).faces(&a, &b, direction, &basis).unwrap();
        let points = [(-5.0, 0.0), (-5.0, 8.0), (3.0, 0.0), (3.0, 8.0)].map(|(x, z)| apply_point(&frame, Vec3::new(x, 0.0, z)));
        // The flat face is 8 mm tall on paper. Its two endpoint depths may be either side of the chord.
        let on_view = |p: Vec3| Vec3::new(p.dot(basis.x), 0.0, p.dot(basis.y));
        let got = Found { points: got.points.into_iter().map(on_view).collect(), ..got };
        dimension_points(&got, 8.0, &points.map(on_view));
    }
}

#[test]
fn exact_face_dimensions_read_both_cylinder_silhouettes() {
    for frame in dimension_frames() {
        let (doc, model, body) = dimension_cylinder(false, frame);
        let basis = Plane::new(Vec3::ZERO, apply_vector(&frame, Vec3::X), apply_vector(&frame, Vec3::Z)).unwrap();
        let index = curved_of(&body).iter().position(|c| matches!(c, Some(Curved::Cylinder(_)))).unwrap();
        let face = dimension_face(&body, index);
        assert!(body.cached_mesh().is_none());
        assert_eq!(doc.seen_cylinder(&model, &face, &basis).unwrap().on, [true; 2]);
        let got = Lookup::new(&doc, &model).cylinder(&face, &basis).unwrap();
        let points = [(-5.0, 0.0), (-5.0, 8.0), (5.0, 0.0), (5.0, 8.0)].map(|(x, z)| apply_point(&frame, Vec3::new(x, 0.0, z)));
        dimension_points(&got, 10.0, &points);
        assert!(body.cached_mesh().is_none(), "cylinder dimension tessellated the body");
    }
}

#[test]
fn exact_face_dimensions_keep_silhouettes_far_from_the_origin() {
    let mut frame = crate::IDENTITY;
    frame[3] = [1e12, 1e12, 0.0, 1.0];
    let (doc, model, body) = dimension_cylinder(false, frame);
    let basis = Plane::new(Vec3::ZERO, Vec3::new(0.28, 0.96, 0.0), Vec3::Z).unwrap();
    let index = curved_of(&body).iter().position(|c| matches!(c, Some(Curved::Cylinder(_)))).unwrap();
    let face = dimension_face(&body, index);
    assert!(body.cached_mesh().is_none());
    assert_eq!(doc.seen_cylinder(&model, &face, &basis).unwrap().on, [true; 2]);
    assert!(body.cached_mesh().is_none(), "silhouette selection tessellated the body");
}

#[test]
fn exact_face_dimensions_reach_the_extrema_of_round_planar_rims() {
    for frame in dimension_frames() {
        let (doc, model, body) = dimension_cylinder(false, frame);
        // The view's horizontal is independent of the seam angle of the circular edges.
        let across = Vec3::new(0.6, 0.8, 0.0);
        let basis = Plane::new(Vec3::ZERO, apply_vector(&frame, across), apply_vector(&frame, Vec3::Z)).unwrap();
        let faces: Vec<_> = (0..body.body.face_count()).filter(|&i| body.body.planar_face(i).is_some()).map(|i| dimension_face(&body, i)).collect();
        let [a, b] = faces.as_slice() else {
            panic!("expected two planar caps");
        };
        assert!(body.cached_mesh().is_none());
        let got = Lookup::new(&doc, &model).faces(a, b, LinearDirection::Vertical, &basis).unwrap();
        let points = [(-5.0, 0.0), (-5.0, 8.0), (5.0, 0.0), (5.0, 8.0)].map(|(x, z)| apply_point(&frame, across * x + Vec3::Z * z));
        dimension_points(&got, 8.0, &points);
        assert!(body.cached_mesh().is_none(), "flat face dimension tessellated the body");
    }
}

/// The cone with its base of `radius` at z = 0 and its top of `top` (0: an apex) `height` above,
/// revolved about z as a design's cone is.
fn cone_solid(radius: f64, top: f64, height: f64) -> solidcraft_kernel::Body {
    let mut section = vec![Vec2::ZERO, Vec2::new(radius, 0.0), Vec2::new(top, height)];
    if top > 0.0 {
        section.push(Vec2::new(0.0, height));
    }
    let region = cad_values::Region2 { outer: cad_values::Loop2::polygon(&section), holes: vec![] };
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    solidcraft_kernel::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, TAU).unwrap().pop().unwrap()
}

/// A ball of `radius` at the origin on a boss of radius 5 along -z, from z = -20 to 0.
fn ball_on_boss(radius: f64) -> solidcraft_kernel::Body {
    joined(
        solidcraft_kernel::sphere(Vec3::ZERO, radius).unwrap(),
        solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 5.0, 20.0).unwrap(),
    )
}

/// A ball of radius 12 at the origin on the box from (-40, -20, -30) whose top is z = `top`.
fn cap_on_box(top: f64) -> solidcraft_kernel::Body {
    joined(
        solidcraft_kernel::sphere(Vec3::ZERO, 12.0).unwrap(),
        solidcraft_kernel::box_solid(Vec3::new(-40.0, -20.0, -30.0), Vec3::new(40.0, 20.0, top)).unwrap(),
    )
}

/// A ball of radius 5 at the origin less a hole of radius 1 about x = 3 along z.
fn ball_with_a_hole() -> solidcraft_kernel::Body {
    less(solidcraft_kernel::sphere(Vec3::ZERO, 5.0).unwrap(), solidcraft_kernel::cylinder(Vec3::new(3.0, 0.0, -10.0), Vec3::Z, 1.0, 20.0).unwrap())
}

/// `b`, its faces on a `which` surface, and their rim ([`rim`]).
fn rimmed(b: &solidcraft_kernel::Body, which: fn(&Curved) -> bool) -> (ModelBody, Vec<usize>, Vec<usize>) {
    let b = ModelBody::new("B".into(), b.clone(), 1);
    let faces: Vec<usize> = curved_of(&b).iter().enumerate().filter(|(_, c)| c.as_ref().is_some_and(which)).map(|(f, _)| f).collect();
    assert!(!faces.is_empty());
    let rim = rim(&b, &faces);
    (b, faces, rim)
}

/// The arc of the contour of the sphere of `radius` at the origin, seen on the plane of `x` and
/// `y`, that its faces on `b` hold ([`contour_on`]).
fn contour_arc(b: &solidcraft_kernel::Body, radius: f64, x: Vec3, y: Vec3) -> Option<(f64, f64)> {
    let (b, faces, rim) = rimmed(b, |c| matches!(c, Curved::Sphere(_)));
    contour_on(&b, &Plane { origin: Vec3::ZERO, x, y }, &Sphere { center: Vec3::ZERO, radius }, &faces, &rim).unwrap()
}

/// The piece of the silhouette from `apex` towards `towards`, of the cone along -z whose faces on
/// `b` hold it ([`ray_on`]), as distances from the apex, out to 40.
fn silhouette_piece(b: &solidcraft_kernel::Body, apex: Vec3, towards: Vec3) -> Option<(f64, f64)> {
    let (b, faces, rim) = rimmed(b, |c| matches!(c, Curved::Cone(_)));
    ray_on(&b, apex, -Vec3::Z, (towards - apex).normalized().unwrap(), 40.0, &faces, &rim).unwrap()
}

/// The largest tolerance of the edges of `rim` on `b`: how far its fitted curves may lie from
/// where the surfaces meet.
fn rim_tolerance(b: &solidcraft_kernel::Body, which: fn(&Curved) -> bool) -> f64 {
    let (b, _, rim) = rimmed(b, which);
    rim.iter().filter_map(|e| b.body.try_record().unwrap().edges.get(*e)).map(|e| e.tolerance).fold(0.0, f64::max)
}

fn reads(got: Option<(f64, f64)>, want: (f64, f64), within: f64) -> bool {
    got.is_some_and(|(a, b)| (a - want.0).abs() <= within && (b - want.1).abs() <= within)
}

/// The front view's contour (x along X, y along Z) and the one seen along z.
const FRONT: (Vec3, Vec3) = (Vec3::X, Vec3::Z);
const ALONG_Z: (Vec3, Vec3) = (Vec3::X, Vec3::Y);

/// A ball of radius 6 on a boss of radius 5: its faces end at the circle z = -sqrt 11, so from the
/// front its contour is on them from 2 pi - asin(sqrt 11 / 6) round to pi + asin(sqrt 11 / 6). Seen
/// along the boss the rim's plane is parallel to the contour's: the whole contour.
#[test]
fn a_ball_on_a_boss_reads_its_contour_to_the_boss() {
    let b = ball_on_boss(6.0);
    let front = contour_arc(&b, 6.0, FRONT.0, FRONT.1);
    assert!(reads(front, (5.697499763722435, 4.312963740504095), 1e-9), "{front:?}");
    let along = contour_arc(&b, 6.0, ALONG_Z.0, ALONG_Z.1);
    assert!(reads(along, (0.0, TAU), 1e-9), "{along:?}");
}

/// A ball of radius 7 on the boss, less the box from (-4, 2, 4), 8 by 8 by 6, behind it: the
/// notch's rims lie at y >= 2, so they never cut the front contour (y = 0), and the arc ends at
/// the boss alone, where z = -sqrt 24.
#[test]
fn a_notch_behind_the_ball_cuts_nothing() {
    let b = less(ball_on_boss(7.0), solidcraft_kernel::box_solid(Vec3::new(-4.0, 2.0, 4.0), Vec3::new(4.0, 10.0, 10.0)).unwrap());
    let front = contour_arc(&b, 7.0, FRONT.0, FRONT.1);
    assert!(reads(front, (5.507991933869225, 4.691979400210516), 1e-9), "{front:?}");
}

/// A ball of radius 12 on a box whose top is z = 8: from the front its contour is on the cap from
/// asin(2/3) to pi - asin(2/3). From above the contour lies inside the box: off the faces. Caps of
/// 11 and 12 degrees, either side of one of the old 32 steps, read as wide as they are.
#[test]
fn a_cap_on_a_box_reads_above_the_box() {
    let b = cap_on_box(8.0);
    let front = contour_arc(&b, 12.0, FRONT.0, FRONT.1);
    assert!(reads(front, (0.7297276562269663, 1.6821373411358604), 1e-9), "{front:?}");
    assert_eq!(contour_arc(&b, 12.0, ALONG_Z.0, ALONG_Z.1), None);
    for (top, want) in
        [(11.944754380406145, (1.4748032179352084, 0.19198621771937624)), (11.934262744419279, (1.4660765716752369, 0.20943951023931956))]
    {
        let front = contour_arc(&cap_on_box(top), 12.0, FRONT.0, FRONT.1);
        assert!(reads(front, want, 1e-9), "{top}: {front:?}");
    }
}

/// The ball on the boss seen along (1, -1, 1) / sqrt 3, off every axis: the contour's frame is
/// x = (1, 1, 0) / sqrt 2, y = (-1, 1, 2) / sqrt 6, and the boss's rim z = -sqrt 11 cuts it where
/// sin t = -sqrt 11 / (6 * 2 / sqrt 6).
#[test]
fn a_ball_on_a_boss_seen_off_axis_reads_to_the_boss() {
    let (x, y) = (Vec3::new(0.7071067811865475, 0.7071067811865475, 0.0), Vec3::new(-0.408248290463863, 0.408248290463863, 0.816496580927726));
    let arc = contour_arc(&ball_on_boss(6.0), 6.0, x, y);
    assert!(reads(arc, (5.539502187087446, 4.628958893774073), 1e-9), "{arc:?}");
}

/// A cone on a box: base radius 10 on the box's top (z = 0), apex `height` above. Each silhouette
/// is on the cone from the apex to the base circle, sqrt(100 + height^2) along it, from the front
/// and from the right.
#[test]
fn a_cone_on_a_box_reads_from_its_apex_to_its_base() {
    for (height, slant) in [(20.0, 22.360679774997898), (10.0, 14.142135623730951)] {
        let b =
            joined(cone_solid(10.0, 0.0, height), solidcraft_kernel::box_solid(Vec3::new(-40.0, -20.0, -30.0), Vec3::new(40.0, 20.0, 0.0)).unwrap());
        for towards in [Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)] {
            let piece = silhouette_piece(&b, Vec3::new(0.0, 0.0, height), towards);
            assert!(reads(piece, (0.0, slant), 1e-9), "{height}, {towards:?}: {piece:?}");
        }
    }
}

/// Half a cone: the cone (radius 10, 20 high) less its half where x >= 0. The cut's straight edges
/// meet the silhouettes' plane only at the apex, so the right silhouette is off the faces; the left
/// one is on them from the apex to the base, sqrt 500 along it.
#[test]
fn half_a_cone_keeps_one_silhouette() {
    let b = less(cone_solid(10.0, 0.0, 20.0), solidcraft_kernel::box_solid(Vec3::new(0.0, -15.0, -1.0), Vec3::new(15.0, 15.0, 24.0)).unwrap());
    let apex = Vec3::new(0.0, 0.0, 20.0);
    assert_eq!(silhouette_piece(&b, apex, Vec3::new(10.0, 0.0, 0.0)), None);
    let left = silhouette_piece(&b, apex, Vec3::new(-10.0, 0.0, 0.0));
    assert!(reads(left, (0.0, 22.360679774997898), 1e-9), "{left:?}");
}

/// #13011: a frustum (base 4, top 1, 6 high, its apex at z = 8) less the box from x = 1.05. On the
/// silhouette (4t, 0, 8 - 8t) the faces hold t from 1/4 (the top circle) to 1.05/4 (the cut's
/// hyperbola): 0.0125 of its sqrt 80, shorter than one of the old steps, read with its ends.
#[test]
fn a_stretch_shorter_than_a_step_reads_with_its_ends() {
    let b = less(cone_solid(4.0, 1.0, 6.0), solidcraft_kernel::box_solid(Vec3::new(1.05, -10.0, -1.0), Vec3::new(11.05, 10.0, 9.0)).unwrap());
    let within = rim_tolerance(&b, |c| matches!(c, Curved::Cone(_))).max(1e-9) * 10.0;
    let piece = silhouette_piece(&b, Vec3::new(0.0, 0.0, 8.0), Vec3::new(4.0, 0.0, 0.0));
    assert!(reads(piece, (2.23606797749979, 2.3478713763747794), within), "{within}: {piece:?}");
}

/// #13011: the same frustum less the box from x = 2: the top circle starts the silhouette's piece
/// at t = 1/4 and the cut's hyperbola ends it at t = 1/2, (2, 0, 4).
#[test]
fn a_cone_cut_along_its_axis_reads_to_its_hyperbola() {
    let b = less(cone_solid(4.0, 1.0, 6.0), solidcraft_kernel::box_solid(Vec3::new(2.0, -10.0, -1.0), Vec3::new(12.0, 10.0, 9.0)).unwrap());
    let within = rim_tolerance(&b, |c| matches!(c, Curved::Cone(_))).max(1e-9) * 10.0;
    let piece = silhouette_piece(&b, Vec3::new(0.0, 0.0, 8.0), Vec3::new(4.0, 0.0, 0.0));
    assert!(reads(piece, (2.23606797749979, 4.47213595499958), within), "{within}: {piece:?}");
}

/// #13011: the ball with a hole about x = 3, whose rims are not circles. From the front they cut
/// the contour where x = 2, at atan2(sqrt 21, 2) and its mirror, and where x = 4; the longest arc on
/// the faces runs from the first round through x = -5.
#[test]
fn a_ball_with_a_hole_reads_to_the_holes_rims() {
    let b = ball_with_a_hole();
    let within = rim_tolerance(&b, |c| matches!(c, Curved::Sphere(_))).max(1e-9) * 10.0 / 5.0;
    let front = contour_arc(&b, 5.0, FRONT.0, FRONT.1);
    assert!(reads(front, (1.1592794807274085, 3.9646263457247692), within), "{within}: {front:?}");
}

/// #13011: the same ball seen along (7, -24, 0) / 25, off its axes: the contour's frame is
/// x = (24, 7, 0) / 25, y = z. A point s along x is on the hole where s^2 - 6 s (24 / 25) + 8 = 0,
/// s = (72 -+ sqrt 184) / 25, so the rims cut the contour at acos(s / 5), inside the rim edges,
/// not at a vertex. The longest arc on the faces runs from acos((72 - sqrt 184) / 125) round
/// through x < 0 to its mirror, a span of 2 pi less twice that.
#[test]
fn a_ball_with_a_hole_seen_off_axis_reads_to_the_holes_rims() {
    let b = ball_with_a_hole();
    let within = rim_tolerance(&b, |c| matches!(c, Curved::Sphere(_))).max(1e-9) * 10.0 / 5.0;
    let arc = contour_arc(&b, 5.0, Vec3::new(0.96, 0.28, 0.0), Vec3::Z);
    assert!(reads(arc, (1.0843552943321244, 4.114_474_718_515_337), within), "{within}: {arc:?}");
}

/// #13011: a ball of radius 5 at the origin less a hole of radius 1 along x at z = 3, so from the
/// front the hole takes the contour where z is 2 to 4 on both sides, above its middle only. The
/// longest arc on the faces runs below: from pi - asin 0.4 round through 3 pi / 2 to asin 0.4, a
/// span of pi + 2 asin 0.4. Read with the contour's axes either way up, it would be the arc above.
#[test]
fn a_ball_with_a_hole_above_its_middle_reads_the_arc_below() {
    let b = less(
        solidcraft_kernel::sphere(Vec3::ZERO, 5.0).unwrap(),
        solidcraft_kernel::cylinder(Vec3::new(-10.0, 0.0, 3.0), Vec3::X, 1.0, 20.0).unwrap(),
    );
    let within = rim_tolerance(&b, |c| matches!(c, Curved::Sphere(_))).max(1e-9) * 10.0 / 5.0;
    let front = contour_arc(&b, 5.0, FRONT.0, FRONT.1);
    assert!(reads(front, (2.7300758075223053, 3.9646263457247692), within), "{within}: {front:?}");
}

/// A sphere's or a cone's faces ending at more than 128 edges are refused before any edge is
/// read, as before.
#[test]
fn faces_ending_at_too_many_edges_are_refused() {
    let (b, faces, _) = rimmed(&ball_on_boss(6.0), |c| matches!(c, Curved::Sphere(_)));
    let many: Vec<usize> = (0..=MAX_RIM_EDGES).collect();
    let seen = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let sphere = contour_on(&b, &seen, &Sphere { center: Vec3::ZERO, radius: 6.0 }, &faces, &many);
    assert!(matches!(&sphere, Err(Status::Unmeasurable(why)) if why.contains("more than 128 edges")), "{sphere:?}");
    let cone = ray_on(&b, Vec3::ZERO, Vec3::Z, Vec3::X, 10.0, &faces, &many);
    assert!(matches!(&cone, Err(Status::Unmeasurable(why)) if why.contains("more than 128 edges")), "{cone:?}");
}

/// The ball's sphere face copied out of the ball on the boss as a sheet: its rim, the circle
/// z = -sqrt 11, is a free edge with no face across it, so where the front contour crosses it
/// nothing says which way the faces go on. The dimension says so, and why, rather than guess.
#[test]
fn a_free_edge_across_the_contour_is_refused_with_its_cause() {
    let sheet = solidcraft_kernel::copy_faces(&ball_on_boss(6.0), &[Vec3::new(0.0, 0.0, 6.0)]).unwrap();
    let (b, faces, rim) = rimmed(&sheet, |c| matches!(c, Curved::Sphere(_)));
    let seen = Plane { origin: Vec3::ZERO, x: FRONT.0, y: FRONT.1 };
    let got = contour_on(&b, &seen, &Sphere { center: Vec3::ZERO, radius: 6.0 }, &faces, &rim);
    let refused = |why: &str| why.contains("without exactly one face across it") && why.ends_with("give a radius another way");
    assert!(matches!(&got, Err(Status::Unmeasurable(why)) if refused(why)), "{got:?}");
}

/// A corner's `end_of_first` reads as `start` or `end`, and as the flag it was first saved as:
/// `true` is the end the first edge runs to, `false` or nothing is no end. It is written back as
/// the end it names, and not at all when there is none.
#[test]
fn a_corner_reads_its_saved_end_of_first_old_or_new() {
    let corner = |end: Value| {
        let mut saved = json!({"body": BODY, "origin_feature": FEATURE, "edges": ["a", "b"], "centre": false, "path": []});
        if !end.is_null() {
            saved["end_of_first"] = end;
        }
        serde_json::from_value::<ModelPoint>(saved).unwrap()
    };
    for (saved, reads) in [
        (json!("start"), Some(EdgeEnd::Start)),
        (json!("end"), Some(EdgeEnd::End)),
        (json!(true), Some(EdgeEnd::End)),
        (json!(false), None),
        (Value::Null, None),
    ] {
        let point = corner(saved.clone());
        let ModelPoint::Body(body_point) = &point else { panic!("expected body point: {point:?}") };
        assert_eq!(body_point.end_of_first, reads, "{saved}");
        let written = serde_json::to_value(&point).unwrap();
        assert_eq!(written.get("end_of_first"), reads.map(|end| serde_json::to_value(end).unwrap()).as_ref(), "{saved}");
    }
    assert!(
        serde_json::from_value::<ModelPoint>(
            json!({"body": BODY, "origin_feature": FEATURE, "edges": ["a", "b"], "centre": false, "path": [], "end_of_first": "middle"})
        )
        .is_err()
    );
}

/// A midpoint (#32542) is a corner of one named straight edge saved with `end_of_first: midpoint`:
/// it saves and reads back as it was, and a midpoint of two edges, or of a centre, is refused. It is
/// a drawing-format change, so a release that reads up to format 26 knows a drawing with one is newer,
/// not damaged: a point this build can't read, in a newer drawing, sets only its dimension aside. The
/// rest opens, the notice names it, and a save puts it back as it was.
#[test]
fn a_midpoint_saves_and_a_newer_point_is_set_aside_and_kept() {
    assert!(DRAWING.current() > 26, "a drawing with a midpoint is numbered as one format 26 can read");
    let middle = |point: BodyPoint| ModelPoint::Body(BodyPoint { end_of_first: Some(EdgeEnd::Midpoint), ..point });
    let point = middle(body_corner(&["F1:front|F1:top"]));
    let saved = serde_json::to_value(&point).unwrap();
    assert_eq!(saved["end_of_first"], "midpoint", "{saved}");
    assert_eq!(serde_json::from_value::<ModelPoint>(saved).unwrap(), point);
    check_point(&point).unwrap();
    assert!(check_point(&middle(body_corner(&["a", "b"]))).is_err(), "a midpoint is of one edge");
    assert!(check_point(&middle(BodyPoint { centre: true, ..body_corner(&["a"]) })).is_err(), "a centre isn't a midpoint");

    let slot = |point: BodyPoint| ModelPoint::Body(BodyPoint { end_of_first: Some(EdgeEnd::SlotCentre), ..point });
    let ends = slot(body_corner(&["F1:a|F1:top", "F1:b|F1:top"]));
    let saved = serde_json::to_value(&ends).unwrap();
    assert_eq!(saved["end_of_first"], "slot_centre", "{saved}");
    assert_eq!(serde_json::from_value::<ModelPoint>(saved).unwrap(), ends);
    check_point(&ends).unwrap();
    assert!(check_point(&slot(body_corner(&["a"]))).is_err(), "a slot's centre is of its two round ends");

    let (mut d, [linear, length, angle]) = measured();
    let i = d.dimension_index(linear).unwrap();
    if let DimensionKind::Linear { b, .. } = &mut Arc::make_mut(&mut d.dimensions[i]).kind {
        *b = point;
    }
    d.validate().unwrap();
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap(), d, "it reads back as it was saved");

    let mut future = file(&d);
    dim(&mut future, &ids::encode(linear))["kind"]["linear"]["b"]["end_of_first"] = json!("future_point");
    assert!(Drawing::from_json(&future.to_string()).is_err(), "this build's own file refuses a point it can't read");
    future["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    let opened = Drawing::from_json(&future.to_string()).unwrap();
    assert!(opened.dimension(linear).is_none(), "the dimension with the point is set aside");
    assert!(opened.dimension(length).is_some() && opened.dimension(angle).is_some(), "the others open");
    let notice = &opened.newer_file.as_ref().unwrap().not_understood;
    assert!(notice.iter().any(|entry| entry.starts_with("dimension")), "{notice:?}");
    assert_eq!(file(&opened)["dimensions"], future["dimensions"], "the dimension goes back as it was");
}

/// #32542 Q1: a drawing's dimension spacing defaults to the 10 mm every new dimension has always
/// taken, and is saved only when set: back at the default, the drawing saves as before. A spacing
/// that is 0, negative, longer than a sheet or not a number is refused, in the record and in a file,
/// and so is a key the spacing doesn't have. It is a drawing-format change, so a release that reads up
/// to format 26 knows a drawing with one is newer: a field it doesn't read, in a newer drawing, is set
/// aside and named, the drawing places at the default, and a save keeps the field as it was.
#[test]
fn a_dimension_spacing_saves_only_when_set_and_a_newer_field_is_kept() {
    assert!(DRAWING.current() > 26, "a drawing with a spacing is numbered as one format 26 can read");
    let (mut d, [linear, ..]) = measured();
    let before = d.to_json().unwrap();
    assert_eq!((d.dimension_spacing(), DimensionSpacing::DEFAULT.offset_mm), (DimensionSpacing::DEFAULT, 10.0));
    assert!(file(&d).get("dimension_spacing").is_none(), "none saved");

    let wide = DimensionSpacing { offset_mm: 14.0 };
    d.set_dimension_spacing(wide);
    d.validate().unwrap();
    assert_eq!(file(&d)["dimension_spacing"], json!({"offset_mm": 14.0}));
    assert_eq!(Drawing::from_json(&d.to_json().unwrap()).unwrap().dimension_spacing(), wide, "it reads back");
    d.set_dimension_spacing(DimensionSpacing::DEFAULT);
    assert_eq!((d.dimension_spacing, d.to_json().unwrap()), (None, before), "back at the default it saves as before");

    for offset_mm in [0.0, -1.0, MAX_SIDE_MM * 2.0, f64::NAN, f64::INFINITY] {
        let mut bad = d.clone();
        bad.dimension_spacing = Some(DimensionSpacing { offset_mm });
        assert!(bad.validate().is_err(), "{offset_mm}");
    }
    for spacing in [json!({"offset_mm": -5.0}), json!({"offset_mm": "wide"}), json!({"offset_mm": 12.0, "gap_mm": 1.0}), json!(12.0)] {
        let mut bad = file(&d);
        bad["dimension_spacing"] = spacing.clone();
        assert!(Drawing::from_json(&bad.to_string()).is_err(), "{spacing}");
    }

    // The last release reads `dimension_spacing` as this build reads a field it doesn't know.
    let mut future = file(&d);
    future["future_spacing"] = json!({"offset_mm": 14.0});
    assert!(Drawing::from_json(&future.to_string()).is_err(), "this build's own file refuses a field it doesn't read");
    future["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    let opened = Drawing::from_json(&future.to_string()).unwrap();
    assert_eq!(opened.newer_file.as_ref().unwrap().not_understood, ["field `future_spacing`"]);
    assert_eq!((opened.dimension_spacing(), opened.dimension(linear).is_some()), (DimensionSpacing::DEFAULT, true), "the rest opens");
    assert_eq!(file(&opened)["future_spacing"], future["future_spacing"], "a save keeps it as it was");
}

/// A dimension's tolerance or fit code saves only when set, roundtrips across save/reopen,
/// leaves older drawings without `tolerance` unchanged, and enforces its validation rules.
#[test]
fn a_dimension_tolerance_saves_validates_and_formats() {
    let (mut d, [linear, length, angle]) = measured();
    let linear_id = ids::encode(linear);
    let length_id = ids::encode(length);
    let angle_id = ids::encode(angle);
    assert_eq!(dim(&mut file(&d), &linear_id).get("tolerance"), None, "none: not written");

    let at = |d: &Drawing, id| d.dimension_index(id).unwrap();
    let i = at(&d, linear);
    Arc::make_mut(&mut d.dimensions[i]).tolerance = Some(DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.1 });
    let j = at(&d, length);
    Arc::make_mut(&mut d.dimensions[j]).tolerance = Some(DimensionTolerance::Limits { upper: 80.1, lower: 79.9 });
    let k = at(&d, angle);
    Arc::make_mut(&mut d.dimensions[k]).tolerance = Some(DimensionTolerance::PlusMinus { plus: 0.5_f64.to_radians(), minus: 0.25_f64.to_radians() });

    let mut v = file(&d);
    assert_eq!(dim(&mut v, &linear_id)["tolerance"], json!({"plus": 0.1, "minus": 0.1}));
    assert_eq!(dim(&mut v, &length_id)["tolerance"], json!({"upper": 80.1, "lower": 79.9}));
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(read, d);

    // An older drawing lacking `tolerance` reads cleanly with `None`.
    dim(&mut v, &linear_id).as_object_mut().unwrap().remove("tolerance");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().dimension(linear).unwrap().tolerance, None);

    // Invalid tolerances and unknown fields are refused.
    assert!(refused(&d, |v| dim(v, &linear_id)["tolerance"] = json!({"plus": 0.1, "minus": -0.1})).contains("upper deviation"));
    assert!(refused(&d, |v| dim(v, &linear_id)["tolerance"] = json!({"upper": 19.9, "lower": 20.1})).contains("upper limit"));
    assert!(refused(&d, |v| dim(v, &linear_id)["tolerance"] = json!({"fit": "H99"})).contains("fit class"));
    assert!(refused(&d, |v| dim(v, &angle_id)["tolerance"] = json!({"fit": "H7"})).contains("angle dimension cannot have an ISO fit"));
    assert!(refused(&d, |v| dim(v, &linear_id)["tolerance"] = json!({"plus": 0.1, "minus": 0.1, "extra": 1})).starts_with("damaged drawing:"));

    // A fit code is accepted on linear/radial dimensions.
    let mut with_fit = d.clone();
    Arc::make_mut(&mut with_fit.dimensions[i]).tolerance = Some(DimensionTolerance::Fit { fit: "H7".into() });
    with_fit.validate().unwrap();
    let fit_v = file(&with_fit);
    assert_eq!(fit_v["dimensions"][i]["tolerance"], json!({"fit": "H7"}));
}

/// A dimension's role saves only when it is auxiliary or exact, roundtrips, reads as normal in an
/// older drawing, takes no tolerance, and an auxiliary dimension's number reads in parentheses.
#[test]
fn a_dimension_role_saves_refuses_a_tolerance_and_reads_in_parentheses() {
    let (mut d, [linear, length, _]) = measured();
    let linear_id = ids::encode(linear);
    let length_id = ids::encode(length);
    assert_eq!(dim(&mut file(&d), &linear_id).get("role"), None, "normal: not written");
    let i = d.dimension_index(linear).unwrap();
    Arc::make_mut(&mut d.dimensions[i]).role = DimensionRole::Auxiliary;
    let j = d.dimension_index(length).unwrap();
    Arc::make_mut(&mut d.dimensions[j]).role = DimensionRole::Exact;
    d.validate().unwrap();
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &linear_id)["role"], json!("auxiliary"));
    assert_eq!(dim(&mut v, &length_id)["role"], json!("exact"));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);

    dim(&mut v, &linear_id).as_object_mut().unwrap().remove("role");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().dimension(linear).unwrap().role, DimensionRole::Normal);

    let toleranced = refused(&d, |v| dim(v, &length_id)["tolerance"] = json!({"plus": 0.1, "minus": 0.1}));
    assert!(toleranced.contains("an auxiliary or exact dimension takes no tolerance"), "{toleranced}");
    assert!(refused(&d, |v| dim(v, &linear_id)["role"] = json!("reference")).starts_with("damaged drawing:"));

    assert_eq!(in_role(DimensionRole::Auxiliary, "80".into()), "(80)");
    assert_eq!(in_role(DimensionRole::Exact, "80".into()), "80", "a box, drawn around it, not text");
    assert_eq!(in_role(DimensionRole::Normal, "80 ±0.1".into()), "80 ±0.1");
}

/// A role is a drawing-format change, so a release that reads up to format 26 knows a drawing with
/// one is newer, not damaged. A role this build can't read, in a newer drawing, sets only its
/// dimension aside: the rest opens, the notice names it, and a save puts it back as it was.
#[test]
fn a_newer_dimension_role_is_set_aside_and_kept() {
    assert!(DRAWING.current() > 26, "a drawing with a role is numbered as one format 26 can read");
    let (d, [linear, length, angle]) = measured();
    let mut future = file(&d);
    dim(&mut future, &ids::encode(linear))["role"] = json!("future_role");
    assert!(Drawing::from_json(&future.to_string()).is_err(), "this build's own file refuses an unknown role");

    future["format"] = json!(DRAWING.format_string(DRAWING.current() + 1));
    let opened = Drawing::from_json(&future.to_string()).unwrap();
    assert!(opened.dimension(linear).is_none(), "the dimension with the role is set aside");
    assert!(opened.dimension(length).is_some() && opened.dimension(angle).is_some(), "the others open");
    let notice = &opened.newer_file.as_ref().unwrap().not_understood;
    assert!(notice.iter().any(|entry| entry.starts_with("dimension")), "{notice:?}");
    assert_eq!(file(&opened)["dimensions"], future["dimensions"], "the dimension goes back as it was");
}

/// A newer drawing (one naming a change this build doesn't know) from before extension lines started
/// past an edge: the extension step marks a dimension it sets aside, so that record keeps no
/// original text; saved and reopened, it holds the saved text and the step doesn't run again. Both
/// are the same drawing: a kept record is its value, its text only how it is written.
#[test]
fn a_set_aside_dimension_the_extension_step_marked_reads_back_the_same() {
    let (d, [linear, _, _]) = measured();
    let mut older = file(&d);
    dim(&mut older, &ids::encode(linear))["role"] = json!("future_role");
    let mut pending: Vec<String> = DRAWING.pending_names().into_iter().filter(|name| name != "dimension-extension-from-point").collect();
    pending.push("not-a-change-anyone-made".into());
    older["format"] = json!(DRAWING.format_string(32));
    older["format_pending"] = json!(pending);
    let opened = Drawing::from_json(&older.to_string()).unwrap();
    assert!(opened.newer_file.is_some() && opened.dimension(linear).is_none(), "set aside");
    let saved = opened.to_json().unwrap();
    assert_eq!(dim(&mut serde_json::from_str::<Value>(&saved).unwrap(), &ids::encode(linear))["extension_from_point"], json!(true), "marked");
    // Saving writes this build's number, so only the number the file is noted to say may differ.
    let mut again = Drawing::from_json(&saved).unwrap();
    let noted = Arc::make_mut(again.newer_file.as_mut().unwrap());
    assert_eq!(noted.format, DRAWING.current());
    noted.format = 32;
    assert_eq!(again, opened);
}
/// A line-intersection point (`ModelPoint::Intersection`) saves as `{"intersection": {"a", "b"}}`,
/// round-trips cleanly alongside existing body points, exposes both underlying references/paths,
/// and enforces validation and unknown-field rules on both lines.
#[test]
fn a_line_intersection_point_saves_validates_and_exposes_both_references() {
    let (mut d, _) = measured();
    let (view, id) = (d.views[0].id, d.allocate_id(&mut IdSource::seeded(SEED + 2)).unwrap());
    let face_a = ModelFace { body: "Pipe1".into(), origin_feature: 2, name: "F2:side".into(), path: vec![10] };
    let face_b = ModelFace { body: "Pipe2".into(), origin_feature: 3, name: "F3:side".into(), path: vec![11] };
    let edge_c = ModelEdge { body: "Plate".into(), origin_feature: 4, name: "F4:top|F4:front".into(), path: vec![12] };
    let p_a = ModelPoint::intersection(ModelLine::Axis(face_a.clone()), ModelLine::Axis(face_b.clone()));
    let p_b = ModelPoint::intersection(ModelLine::Axis(face_b.clone()), ModelLine::Edge(edge_c.clone()));
    let kind = DimensionKind::Linear { a: p_a, b: p_b, direction: LinearDirection::Aligned, reading: Reading::Projected };
    assert_eq!(kind.paths(), vec![&[10][..], &[11][..], &[11][..], &[12][..]]);
    assert_eq!(kind.references(), vec![Reference::Face(&face_a), Reference::Face(&face_b), Reference::Face(&face_b), Reference::Edge(&edge_c)]);
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 10.0,
        text: TextPlace::Centred,
        decimals: 2,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        text_direction: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        extension_beside_round: false,
        length_format: None,
        alternate_unit: None,
    })]);
    d.validate().unwrap();
    let dim_id = ids::encode(id);
    let mut v = file(&d);
    assert_eq!(
        dim(&mut v, &dim_id)["kind"]["linear"]["a"],
        json!({
            "intersection": {
                "a": {"axis": {"body": "Pipe1", "origin_feature": 2, "name": "F2:side", "path": [10]}},
                "b": {"axis": {"body": "Pipe2", "origin_feature": 3, "name": "F3:side", "path": [11]}}
            }
        })
    );
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);

    // Invalid names, zero feature id, bad path, or unknown fields are refused.
    assert!(refused(&d, |v| dim(v, &dim_id)["kind"]["linear"]["a"]["intersection"]["a"]["axis"]["origin_feature"] = json!(0)).contains("feature"));
    assert!(refused(&d, |v| dim(v, &dim_id)["kind"]["linear"]["a"]["intersection"]["a"]["axis"]["path"] = json!([0])).contains("occurrence path"));
    assert!(refused(&d, |v| dim(v, &dim_id)["kind"]["linear"]["a"]["intersection"]["a"]["axis"]["name"] = json!("")).contains("name in a reference"));
    assert!(
        refused(&d, |v| dim(v, &dim_id)["kind"]["linear"]["a"]["intersection"]["extra"] = json!(1)).starts_with("damaged drawing:"),
        "unknown field inside intersection"
    );
    assert!(
        refused(&d, |v| dim(v, &dim_id)["kind"]["linear"]["a"]["extra"] = json!(1)).starts_with("damaged drawing:"),
        "unknown field beside intersection"
    );
}

/// Where one edge ends alone (#30320): a cone with its apex 20 above its base of radius 10,
/// revolved about z as a design's cone is. Its apex is the end of the seam alone; every other
/// end has another edge, and the base circle is closed.
#[test]
fn a_cones_apex_is_the_end_of_its_seam_alone() {
    let cone = cone_solid(10.0, 0.0, 20.0);
    let alone: Vec<(usize, Vec<Vec3>)> = (0..cone.edge_count())
        .map(|e| (e, lone_vertices(&cone, &[e]).into_iter().filter_map(|v| cone.vertex_point(v)).collect::<Vec<_>>()))
        .filter(|(_, ends)| !ends.is_empty())
        .collect();
    assert_eq!(alone.len(), 1, "only the seam ends alone: {alone:?}");
    assert!(alone[0].1.len() == 1 && alone[0].1[0].dist(Vec3::new(0.0, 0.0, 20.0)) < 1e-9, "at the apex: {alone:?}");
}

/// A drawing that shows its units (#34893) writes the unit after a length: once, after a numeric
/// tolerance and before a fit, and with the number where the dimension's own text shows it. An angle
/// keeps its degree sign. The drawing's choice is saved only when it is on.
#[test]
fn a_drawing_writes_the_unit_after_its_lengths_only_when_asked() {
    let (mut d, [linear, _, _]) = measured();
    assert_eq!(unit_after(&d, "mm", LengthFormat::Decimal), "", "a drawing starts without");
    assert!(file(&d).get("show_units").is_none(), "off: not written");
    d.show_units = true;
    let v = file(&d);
    assert_eq!(v["show_units"], json!(true));
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d, "it reads back");
    assert_ne!(refused(&d, |v| v["show_units"] = json!("mm")), "read");
    assert_eq!([unit_after(&d, "mm", LengthFormat::Decimal), unit_after(&d, "in", LengthFormat::FractionalInch { denominator: 8 })], [" mm", " in"]);

    let mut one = d.dimension(linear).unwrap().clone();
    one.decimals = 0;
    let mut reads = |tolerance: Option<DimensionTolerance>, own: Option<&str>, kind: LabelKind, bare: &str, after: &str| {
        one.tolerance = tolerance;
        one.override_text = own.map(str::to_owned);
        let (text, tolerance, _) = resolve_display(
            &one,
            one.tolerance.as_ref(),
            Some(Measured { value: 80.0, foreshortened: false }),
            Some(kind),
            Some(bare),
            after,
            "mm",
            LengthFormat::Decimal,
            d.tolerance_number_format(),
        );
        (text.unwrap(), tolerance)
    };
    let (length, bore) = (LabelKind::Length, LabelKind::Diameter);
    let limits = DimensionTolerance::Limits { upper: 80.1, lower: 79.9 };
    let uneven = DimensionTolerance::PlusMinus { plus: 0.2, minus: 0.1 };
    let even = DimensionTolerance::PlusMinus { plus: 0.1, minus: 0.1 };
    let fit = DimensionTolerance::Fit { fit: "H7".into() };
    assert_eq!(reads(None, None, length, "80", " mm").0, "80 mm");
    assert_eq!(reads(None, Some("4X {value} THRU"), length, "80", " mm").0, "4X 80 mm THRU");
    assert_eq!(reads(None, Some("SEE NOTE"), length, "80", " mm").0, "SEE NOTE");
    assert_eq!(reads(Some(even), None, length, "80", " mm"), ("80 ±0.1 mm".into(), Some(ResolvedTolerance::Inline("±0.1 mm".into()))));
    assert_eq!(reads(Some(fit), None, bore, "⌀80", " mm"), ("⌀80 mm H7".into(), Some(ResolvedTolerance::Inline("H7".into()))));
    for (tolerance, plain) in [(uneven, "80 +0.2/-0.1"), (limits, "80.1/79.9")] {
        let (text, parts) = reads(Some(tolerance.clone()), None, length, "80", " mm");
        assert_eq!(text.replace('−', "-"), format!("{plain} mm"));
        let Some(ResolvedTolerance::Stacked { after, .. } | ResolvedTolerance::Limits { after, .. }) = parts else { panic!("{parts:?}") };
        assert_eq!(after, " mm", "beside the pair, once");
        assert_eq!(reads(Some(tolerance), None, length, "80", "").0.replace('−', "-"), plain, "without: as before");
    }
}

/// A body called [`BODY`] in a design that places it by `frame`, its faces named by their numbers.
fn placed_body(body: solidcraft_kernel::Body, frame: Mat) -> (Document, Model, ModelBody) {
    let (mut doc, _, mut b) = dimension_cylinder(false, frame);
    let faces = (0..body.face_count()).map(|i| format!("F{}:face:{i}", b.feature)).collect();
    b = ModelBody::new(BODY.into(), body, b.feature);
    b.names = crate::naming::NameCell::known(Arc::new(faces));
    doc.body_offsets.insert(BODY.into(), frame);
    let model = Model::showing(&doc, Arc::new(crate::ModelState::default().with_bodies(vec![b.clone()])));
    (doc, model, b)
}

/// The line that edge `index` of the body called [`BODY`] is named as.
fn line_of(doc: &Document, model: &Model, index: usize) -> Result<ModelLine> {
    doc.line_reference(model, &LinePick::Edge { pick: EdgePick::Index { body: BODY.into(), index }, path: Vec::new() })
}

/// A drawing takes the straight edges of a body another kernel holds (#42580): the probe kernel's
/// box, 10 by 20 by 30, which never gives a record. Each of its 12 edges runs from the start to the end
/// of its own curve, placed with the body. Each can be named as a line under a name of its own, and that
/// name leads back to the same edge, for its line and for its midpoint. It isn't asked for its record.
#[test]
fn the_straight_edges_of_a_body_another_kernel_holds_are_read_without_its_record() {
    for frame in dimension_frames() {
        let probe = Arc::new(solidcraft_kernel_probe::ProbeBox::new([0.0; 3], [10.0, 20.0, 30.0]).unwrap());
        let (doc, model, b) = placed_body(solidcraft_kernel::Body::held(probe.clone()), frame);
        let (mut lengths, mut names) = (Vec::new(), BTreeSet::new());
        for e in 0..12 {
            let Some(Curve::Line { start, end }) = b.body.edge_exact(e).map(|e| e.curve) else { panic!("edge {e} is a line") };
            lengths.push(Vec3::from(start).dist(Vec3::from(end)));
            let want = [start, end].map(|p| apply_point(&frame, p.into()));
            assert_eq!(straight_ends(&b, e, &frame), Some(want), "edge {e}");
            let line = line_of(&doc, &model, e).unwrap_or_else(|why| panic!("edge {e}: {why}"));
            let (read, ..) = Lookup::new(&doc, &model).model_line(&line, None).unwrap_or_else(|why| panic!("edge {e}: {why:?}"));
            for end in want {
                assert!((end - read.origin).cross(read.dir).len() <= 1e-9 * read.dir.len(), "edge {e}: {read:?} misses {end:?}");
            }
            let ModelLine::Edge(edge) = line else { panic!("edge {e} is named as an edge") };
            assert!(names.insert(edge.name.clone()), "edge {e} shares the name `{}`", edge.name);
            let middle = CornerPick::Midpoint(EdgePick::Index { body: BODY.into(), index: e });
            let middle = doc.corner_reference(&model, &middle, &[]).unwrap_or_else(|why| panic!("edge {e}: {why}"));
            let read = Lookup::new(&doc, &model).point(&middle, None, None, None).unwrap_or_else(|why| panic!("edge {e}: {why:?}"));
            assert!(read.at.dist(want[0].lerp(want[1], 0.5)) < 1e-9, "edge {e}: {:?}", read.at);
        }
        lengths.sort_by(f64::total_cmp);
        assert_eq!(lengths, [[10.0; 4], [20.0; 4], [30.0; 4]].concat());
        assert_eq!(straight_ends(&b, 12, &frame), None, "past its edges");
        assert_eq!(probe.exports(), 0, "its record was asked for");
    }
}

/// The ends of a straight edge are its two vertices in the edge's own order, to the last bit, and no
/// other edge has any: a cylinder of radius 5 and height 8 has one, its seam, and its two rims are
/// closed circles. The plane x = 3 cuts the seam away and leaves the wall's two sides, two chords and
/// two arcs. A body turned after it was made gives its turned vertices.
#[test]
fn a_straight_edges_ends_are_its_vertices_in_order_and_a_round_edge_has_none() {
    let turned =
        |b: &solidcraft_kernel::Body| solidcraft_kernel::transform(b, Vec3::new(1.0, 2.0, 3.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 2.0), 0.7).unwrap();
    let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 8.0).unwrap();
    let (_, _, flat_sided) = dimension_cylinder(true, crate::IDENTITY);
    let cube = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(0.1, 0.2, 0.3)).unwrap();
    let bodies = [
        ("a cylinder", cylinder.clone(), 1, 3),
        ("a turned cylinder", turned(&cylinder), 1, 3),
        ("a box", cube.clone(), 12, 12),
        ("a turned box", turned(&cube), 12, 12),
        ("a cylinder with a flat side", flat_sided.body, 4, 6),
    ];
    for (what, body, straight, edges) in bodies {
        assert_eq!(body.edge_count(), edges, "{what}");
        let record = body.try_record().unwrap().clone();
        for frame in dimension_frames() {
            let (doc, model, b) = placed_body(body.clone(), frame);
            let mut lines = 0;
            for (e, edge) in record.edges.iter().enumerate() {
                let bits = |ends: Option<[Vec3; 2]>| ends.map(|ends| ends.map(|p| [p.x, p.y, p.z].map(f64::to_bits)));
                let line = matches!(edge.curve, Curve::Line { .. });
                let want = line.then(|| edge.vertices.map(|v| apply_point(&frame, record.vertices[v as usize].point.into())));
                assert_eq!(bits(straight_ends(&b, e, &frame)), bits(want), "{what}, edge {e}");
                lines += usize::from(line);
                // A round edge is taken too: a view may see it edge-on.
                assert!(line_of(&doc, &model, e).is_ok(), "{what}, edge {e}");
            }
            assert_eq!(lines, straight, "{what}");
            assert_eq!(straight_ends(&b, edges, &frame), None, "{what}, past its edges");
        }
    }
}

/// What isn't a straight edge is still refused as a line. A cone of radius 4 at z = 0 and 1 at z = 6, cut
/// by the plane x = 2, has a hyperbola there, from the base up to (2, 0, 4), where the cone's seam splits
/// it: two edges, and every other edge is taken. A mesh body has no edges at all.
#[test]
fn a_hyperbola_and_a_mesh_body_give_no_line() {
    let cutter = solidcraft_kernel::box_solid(Vec3::new(2.0, -10.0, -1.0), Vec3::new(12.0, 10.0, 9.0)).unwrap();
    let (doc, model, b) = placed_body(less(cone_solid(4.0, 1.0, 6.0), cutter), crate::IDENTITY);
    let refused: Vec<(usize, String)> =
        (0..b.body.edge_count()).filter_map(|e| line_of(&doc, &model, e).err().map(|why| (e, why.to_string()))).collect();
    assert_eq!(refused.len(), 2, "{refused:?}");
    for (e, why) in refused {
        assert!(why.contains("isn't straight or circular"), "{why}");
        assert_eq!(straight_ends(&b, e, &crate::IDENTITY), None, "edge {e}");
        let mut ends = b.body.topology().edge_vertices(e).unwrap().map(|v| b.body.vertex_point(v as usize).unwrap());
        ends.sort_by(|p, q| p.z.total_cmp(&q.z));
        let [foot, top] = ends;
        assert!((foot.x - 2.0).abs() < 1e-6 && foot.z.abs() < 1e-6 && top.dist(Vec3::new(2.0, 0.0, 4.0)) < 1e-6, "edge {e}: {ends:?}");
    }

    let shown = b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let mesh = solidcraft_kernel::mesh_body(&shown.positions, &shown.triangles).unwrap();
    assert!(mesh.is_mesh());
    let (doc, model, b) = placed_body(mesh, crate::IDENTITY);
    assert_eq!(straight_ends(&b, 0, &crate::IDENTITY), None);
    let why = line_of(&doc, &model, 0).unwrap_err().to_string();
    assert!(why.contains("is a mesh body"), "{why}");
}

/// A second unit (#22084) writes a length again from its unrounded value: in brackets after the
/// number (a text of the dimension's own carries both where it shows the number), or on a line under
/// the whole text. Never the first unit again; the drawing's decimal mark; a length before its
/// origin that reads as zero reads 0; nothing for a value no unit writes.
#[test]
fn a_second_unit_writes_the_length_again_after_or_under_it() {
    use crate::display_units::DecimalMarker;
    use AlternatePlacement::{Below, Brackets};
    let inch = |place| AlternateUnit { unit: "in".into(), decimals: 3, place };
    let point = NumberFormat::default();
    let second = |mm, units, unit: &AlternateUnit, rules: &NumberFormat| second_value(mm, units, unit, rules).map(|s| s.number.text);
    let after = second_value(25.0, "mm", &inch(Brackets), &point).unwrap();
    assert_eq!((after.number.text.as_str(), after.unit), ("0.984", "in"));
    assert_eq!(with_second_value(Some("25".into()), "25", None, &after).as_deref(), Some("25 [0.984 in]"));
    assert_eq!(with_second_value(Some("⌀25".into()), "⌀25", None, &after).as_deref(), Some("⌀25 [0.984 in]"), "the sign stays on the first");
    let template = Some("4X {value} THRU");
    assert_eq!(with_second_value(Some("4X 25 THRU".into()), "25", template, &after).as_deref(), Some("4X 25 [0.984 in] THRU"));
    let below = second_value(25.0, "mm", &inch(Below), &point).unwrap();
    assert_eq!(with_second_value(Some("4X 25 THRU".into()), "25", template, &below).as_deref(), Some("4X 25 THRU\n0.984 in"));
    assert_eq!(with_second_value(None, "25", None, &below), None, "no text, no line under it");
    // From the unrounded length: 25.4 mm reads 25 at no decimals, but its inch is exactly 1.
    assert_eq!(second(25.4, "mm", &inch(Brackets), &point).as_deref(), Some("1.000"));
    let mm = AlternateUnit { unit: "mm".into(), decimals: 1, place: Brackets };
    assert_eq!(second(25.4, "in", &mm, &point).as_deref(), Some("25.4"), "millimetres under inches");
    for (first, unit) in [("mm", &mm), ("in", &inch(Brackets)), ("inch", &inch(Brackets))] {
        assert_eq!(second(25.4, first, unit, &point), None, "{first}: never the first unit again");
    }
    let comma = NumberFormat { marker: DecimalMarker::Comma, ..point };
    assert_eq!(second(25.0, "mm", &inch(Brackets), &comma).as_deref(), Some("0,984"), "the drawing's decimal mark");
    assert_eq!(second(-0.0001, "mm", &inch(Brackets), &point).as_deref(), Some("0.000"), "at the origin, not -0");
    assert_eq!(second(0.0, "mm", &inch(Brackets), &point).as_deref(), Some("0.000"), "at the origin");
    assert_eq!(second(0.01, "mm", &inch(Brackets), &point).as_deref(), Some("0.0004"), "a small one shows its first digit (#43636)");
    assert_eq!(second(-0.01, "mm", &inch(Brackets), &point).as_deref(), Some("\u{2212}0.0004"), "before it");
    assert!(second(-25.4, "mm", &inch(Brackets), &point).is_some_and(|text| text.ends_with("1.000") && text != "1.000"), "before it");
    for value in [f64::NAN, f64::INFINITY] {
        assert_eq!(second(value, "mm", &inch(Brackets), &point), None, "{value}");
    }
}

/// A drawing's second unit and a dimension's own choice (#22084) are saved only when set and read
/// back: the dimension's is none or a unit of its own, and without one it takes the drawing's. A
/// unit that isn't a length, too many decimals or an unknown place is refused.
#[test]
fn a_second_unit_is_saved_only_when_set() {
    let (d, added) = measured();
    let id = ids::encode(added[0]);
    let mut v = file(&d);
    assert!(v.get("alternate_unit").is_none() && dim(&mut v, &id).get("alternate_unit").is_none(), "none, unsaved");
    let inch = AlternateUnit { unit: "in".into(), decimals: 3, place: AlternatePlacement::Brackets };
    let mut set = d.clone();
    set.alternate_unit = Some(inch.clone());
    let v = file(&set);
    assert_eq!(v["alternate_unit"], json!({"unit": "in", "decimals": 3, "place": "brackets"}));
    let read = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(read, set);
    assert_eq!(read.dimension(added[0]).and_then(|own| own.second_unit(&read)), Some(&inch), "the drawing's");
    let millimetres = AlternateUnit { unit: "mm".into(), decimals: 1, place: AlternatePlacement::Below };
    for (choice, saved, shown) in [
        (SecondUnit::None, json!("none"), None),
        (SecondUnit::Unit(millimetres.clone()), json!({"unit": {"unit": "mm", "decimals": 1, "place": "below"}}), Some(&millimetres)),
    ] {
        let mut own = set.clone();
        let at = own.dimension_index(added[0]).unwrap();
        Arc::make_mut(&mut own.dimensions[at]).alternate_unit = Some(choice.clone());
        let mut v = file(&own);
        assert_eq!(dim(&mut v, &id)["alternate_unit"], saved);
        let read = Drawing::from_json(&v.to_string()).unwrap();
        let read_one = read.dimension(added[0]).unwrap();
        assert_eq!((read_one.alternate_unit.as_ref(), read_one.second_unit(&read)), (Some(&choice), shown));
    }
    let why = refused(&d, |v| v["alternate_unit"] = json!({"unit": "kg", "decimals": 2, "place": "brackets"}));
    assert!(why.contains("second unit"), "{why}");
    let why = refused(&d, |v| dim(v, &id)["alternate_unit"] = json!({"unit": {"unit": "in", "decimals": 9, "place": "below"}}));
    assert!(why.contains("second unit"), "{why}");
    for hostile in [
        json!({"unit": " in", "decimals": 2, "place": "brackets"}),
        json!({"unit": "in", "decimals": 2, "place": "left"}),
        json!({"unit": "in", "decimals": 2}),
        json!({"unit": "in", "decimals": 2, "place": "below", "colour": 1}),
        json!("in"),
    ] {
        assert_ne!(refused(&d, |v| v["alternate_unit"] = hostile.clone()), "read", "{hostile}");
    }
    for hostile in [json!("drawing"), json!({"unit": "in"}), json!({"inch": {"unit": "in", "decimals": 2, "place": "below"}}), json!(3)] {
        assert_ne!(refused(&d, |v| dim(v, &id)["alternate_unit"] = hostile.clone()), "read", "{hostile}");
    }
}

/// A tolerance's limits in the second unit (#22084) are rounded inward at its decimals, so they never
/// reach past the first unit's: the upper limit down, the lower up, and a limit already on a step
/// stays there. Too few decimals to show any of the range show none.
#[test]
fn a_second_unit_rounds_a_tolerance_inward() {
    let unit = |name: &str, decimals| AlternateUnit { unit: name.into(), decimals, place: AlternatePlacement::Brackets };
    let point = NumberFormat::default();
    let limits = |lower, upper, units, alternate: &AlternateUnit| second_limits(lower, upper, units, alternate, &point).map(|s| s.number.text);
    // 25 ±0.1 mm is 0.98031 to 0.98819 in: inward, 0.981 to 0.988.
    assert_eq!(limits(24.9, 25.1, "mm", &unit("in", 3)).as_deref(), Some("0.988/0.981"));
    assert_eq!(limits(25.4, 25.654, "mm", &unit("in", 3)).as_deref(), Some("1.010/1.000"), "on a step, kept");
    assert_eq!(limits(25.0, 25.01, "mm", &unit("in", 2)), None, "0.98425 to 0.98465 shows nothing at 2 decimals");
    assert_eq!(limits(25.0, 25.0, "mm", &unit("in", 2)), None, "a zero range off a step");
    assert_eq!(limits(25.4, 25.4, "mm", &unit("in", 2)).as_deref(), Some("1.00/1.00"), "a zero range on one");
    assert_eq!(limits(24.9, 25.1, "mm", &unit("mm", 2)), None, "never the first unit");
    assert_eq!(limits(f64::NAN, 25.1, "mm", &unit("in", 3)), None);
    // A long length at many decimals: on a step still, and never a step further out.
    assert_eq!(limits(1000.0, 1000.1, "mm", &unit("cm", 8)).as_deref(), Some("100.01000000/100.00000000"));
    assert_eq!(limits(1000.0 + 1e-7, 1000.1 - 1e-7, "mm", &unit("cm", 7)).as_deref(), Some("100.0099999/100.0000001"));
    // The limits are the printed length's: 25.44 mm ±0.1 at one decimal prints 25.4 ±0.1, so 25.5 mm is the most,
    // 1.0039 in, not the 25.54 mm of the length measured.
    let (drawing, added) = measured();
    let mut d = drawing.dimension(added[0]).unwrap().clone();
    let mut printed = |mm, units, decimals, by, format, other: &AlternateUnit| {
        d.decimals = decimals;
        d.tolerance = Some(DimensionTolerance::PlusMinus { plus: by, minus: by });
        let (lower, upper) = limits_shown_mm(&d, d.tolerance.as_ref(), mm, units, format, &point).unwrap();
        limits(lower, upper, units, other)
    };
    assert_eq!(printed(25.44, "mm", 1, 0.1, LengthFormat::Decimal, &unit("in", 3)).as_deref(), Some("1.003/0.997"));
    // A fraction of an inch as it prints too: 25.9 mm is 1 in to the sixteenth, so 1 1/16 in, 26.9875 mm, is the most.
    let sixteenths = LengthFormat::FractionalInch { denominator: 16 };
    assert_eq!(printed(25.9, "in", 3, 25.4 / 16.0, sixteenths, &unit("mm", 1)).as_deref(), Some("26.9/23.9"));
    let shown = second_limits(24.9, 25.1, "mm", &unit("in", 3), &point).unwrap();
    let mut text = "25 ±0.1".to_owned();
    shown.push_to(&mut text);
    assert_eq!(text, "25 ±0.1 [0.988/0.981 in]");
}

/// A printed length is read back as it was rounded, to a decimal or a fraction of an inch: a tolerance's
/// second unit limits are the printed number's (#22084).
#[test]
fn a_printed_length_reads_back_as_it_was_rounded() {
    let point = NumberFormat::default();
    let decimal = |mm, units, decimals| length_shown_mm(mm, units, decimals, LengthFormat::Decimal, &point);
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a}, not {b}");
    near(decimal(25.44, "mm", 1), 25.4);
    near(decimal(25.44, "mm", 2), 25.44);
    near(decimal(25.44, "in", 2), 25.4);
    near(decimal(-0.00004, "mm", 1), 0.0);
    near(decimal(-0.04, "mm", 1), -0.04);
    near(length_shown_mm(25.9, "in", 3, LengthFormat::FractionalInch { denominator: 16 }, &point), 25.4);
    assert!(decimal(f64::NAN, "mm", 1).is_nan());
}

/// The second unit's limits never allow more than the printed text does (#22084), and are the widest that
/// do at their decimals. Read off the paper: every number is parsed from the text as it prints, and compared as
/// whole numbers, with no floating point between them. Lengths of either sign, millimetres to inches and back,
/// decimals and fractions, tolerances of both forms with deviations of either sign.
#[test]
fn a_second_units_limits_stay_inside_the_printed_ones() {
    // A text's number in 1e-12ths, `-3 15/16` too.
    let read = |text: &str| -> i128 {
        let one = 1_000_000_000_000i128;
        let text = text.trim().trim_start_matches('+').replace('\u{2212}', "-");
        let (sign, text) = text.strip_prefix('-').map_or((1, text.as_str()), |rest| (-1, rest));
        let decimal = |text: &str| -> i128 {
            let (whole, places) = text.split_once('.').unwrap_or((text, ""));
            whole.parse::<i128>().unwrap() * one + format!("{places:0<12}").parse::<i128>().unwrap()
        };
        let part = |text: &str| -> i128 {
            let Some((up, down)) = text.split_once('/') else { return decimal(text) };
            let (up, down) = (up.parse::<i128>().unwrap() * one, down.parse::<i128>().unwrap());
            assert_eq!(up % down, 0, "{text}");
            up / down
        };
        sign * text.split(' ').map(part).sum::<i128>()
    };
    let mut seed = 0x2208_4a11_0fe5_0001u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (drawing, added) = measured();
    let mut d = drawing.dimension(added[0]).unwrap().clone();
    let point = NumberFormat::default();
    // The most steps to a limit that its own floating point surely tells apart.
    const COUNTED: i128 = 1_000_000_000_000;
    let (mut compared, mut empty) = (0, 0);
    for case in 0..20_000 {
        // A number up to `most`, with up to `places` decimals, so that many land on a step.
        let mut number = |most: u64, places: u32| {
            let scale = 10u64.pow(next() as u32 % (places + 1));
            let sign = if next() % 2 == 0 { 1.0 } else { -1.0 };
            sign * (next() % (most * scale + 1)) as f64 / scale as f64
        };
        // Typed in millimetres or in inches, whichever the drawing is in.
        let typed_in = [1.0, 25.4][case % 2];
        let value = number([1, 40, 3000][case % 3], 9) * typed_in;
        let [plus, minus] = [number(1, 5), number(1, 5)].map(|by| by * typed_in);
        let (plus, minus) = match case % 5 {
            0 => (plus.abs(), plus.abs()),
            1 | 2 => (plus.abs(), minus.abs()),
            _ => (plus.max(-minus), minus.max(-plus)),
        };
        d.decimals = (next() % 7) as u8;
        let limits = case % 7 == 0;
        d.tolerance = Some(if limits {
            DimensionTolerance::Limits { upper: value + plus, lower: value - minus }
        } else {
            DimensionTolerance::PlusMinus { plus, minus }
        });
        // No drawing holds a tolerance with nothing between its limits.
        if d.tolerance.as_ref().unwrap().validate(false).is_err() {
            continue;
        }
        let units = ["mm", "in"][(case / 2) % 2];
        let format = if units == "in" && case % 11 == 0 { LengthFormat::FractionalInch { denominator: 64 } } else { LengthFormat::Decimal };
        let other = AlternateUnit { unit: ["in", "mm"][(case / 2) % 2].into(), decimals: (next() % 9) as u8, place: AlternatePlacement::Brackets };

        let shown = profiled_label(LabelKind::Length, value, units, d.decimals, format, point);
        let measured = Measured { value, foreshortened: false };
        let (text, ..) = resolve_display(&d, d.tolerance.as_ref(), Some(measured), Some(LabelKind::Length), Some(&shown), "", units, format, point);
        let text = text.unwrap();
        // What the paper allows, the lower limit first.
        let (low, high) = if limits {
            let (upper, lower) = text.split_once('/').unwrap();
            (read(lower), read(upper))
        } else {
            let by = text.strip_prefix(shown.as_str()).unwrap();
            let (upper, lower) = match by.split_once('\u{b1}') {
                Some((_, both)) => (read(both), -read(both)),
                None => by.split_once('/').map(|(upper, lower)| (read(upper), read(lower))).unwrap(),
            };
            (read(&shown) + lower, read(&shown) + upper)
        };
        // 25.4 mm is one inch exactly: both sides as whole numbers of the same thing.
        let (first, second) = if units == "mm" { (10, 254) } else { (254, 10) };
        let (lower, upper) = limits_shown_mm(&d, d.tolerance.as_ref(), value, units, format, &point).unwrap();
        let step = 10i128.pow(12 - u32::from(other.decimals));
        let Some(limits) = second_limits(lower, upper, units, &other, &point) else {
            // Nothing prints only when no step is inside.
            let steps_up_to = |limit: i128| (limit * first).div_euclid(second * step);
            let told = |limit: i128| (limit * first).abs() < second * step * COUNTED;
            assert!(
                steps_up_to(high) * second * step < low * first || !(told(low) && told(high)),
                "case {case}: {text} has a step at {} decimals",
                other.decimals
            );
            empty += 1;
            continue;
        };
        let (upper, lower) = limits.number.text.split_once('/').unwrap();
        let (upper, lower) = (read(upper) * second, read(lower) * second);
        let (low, high, step) = (low * first, high * first, step * second);
        let said = || format!("case {case}: {text} {units} [{} {}]", limits.number.text, limits.unit);
        assert!(low <= lower && lower <= upper && upper <= high, "{} reaches outside", said());
        // The widest, but where the steps are more than a number here can tell apart: a step tighter there.
        let told = lower.abs().max(upper.abs()) < step * COUNTED;
        assert!((lower - step < low && upper + step > high) || !told, "{} leaves out a step", said());
        compared += 1;
    }
    assert!(compared > 10_000 && empty > 500, "{compared} compared, {empty} with nothing to show");
}

/// A pitch circle dimension saves its circle by id, and `diameter` only when true, and reads back as
/// saved; a drawing without one saves byte for byte as before. Its circle deleted, it still reads
/// (lost, not damaged); its circle on another view is refused. The drawing's text for new ones is
/// saved only when it isn't the default `{value} PCD`, goes into a template, and keeps the rules of
/// a dimension's own text; a dimension placed before keeps its own copy.
#[test]
fn a_pitch_dimension_saves_its_circle_by_id_and_whether_it_is_a_diameter() {
    use crate::drawing::centre_circle::{CentreCircle, DEFAULT_PITCH_TEXT};
    use crate::drawing::template;
    use crate::{Document, Model};

    let (mut d, _) = measured();
    let before = d.to_json().unwrap();
    assert!(!before.contains("pitch"), "{before}");
    assert_eq!(Drawing::from_json(&before).unwrap().to_json().unwrap(), before, "an older drawing saves as it was");

    let mut id_source = IdSource::seeded(SEED + 2);
    let view = d.views[0].id;
    let circle = d.allocate_id(&mut id_source).unwrap();
    let holes = ["F4:hole|F1:front", "F5:hole|F1:front", "F6:hole|F1:front"].map(edge).to_vec();
    d.add_centre_circles([Arc::new(CentreCircle { id: circle, view, holes, overshoot_mm: 2.0, from_centre: false })]);
    let id = d.allocate_id(&mut id_source).unwrap();
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind: DimensionKind::Pitch { circle, diameter: true },
        offset_mm: 5.0,
        text: TextPlace::Centred,
        decimals: 2,
        override_text: Some(d.pitch_text().into()),
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        text_direction: None,
        extension_beside_round: false,
    })]);
    d.validate().unwrap();
    let (circle_id, pitch_id) = (ids::encode(circle), ids::encode(id));
    let mut v = file(&d);
    assert_eq!(dim(&mut v, &pitch_id)["kind"], json!({"pitch": {"circle": circle_id, "diameter": true}}));
    assert_eq!(dim(&mut v, &pitch_id)["override_text"], "{value} PCD");
    assert_eq!(v.get("pitch_text"), None, "the default text is saved as nothing");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    dim(&mut v, &pitch_id)["kind"]["pitch"].as_object_mut().unwrap().remove("diameter");
    let radius = Drawing::from_json(&v.to_string()).unwrap();
    assert_eq!(radius.dimension(id).map(|r| &r.kind), Some(&DimensionKind::Pitch { circle, diameter: false }));
    assert_eq!(dim(&mut file(&radius), &pitch_id)["kind"]["pitch"].get("diameter"), None, "a radius, not written");

    let mut deleted = d.clone();
    deleted.centre_circles.retain(|c| c.id != circle);
    deleted.validate().unwrap();
    assert_eq!(Drawing::from_json(&deleted.to_json().unwrap()).unwrap(), deleted, "a deleted circle leaves it lost, not damaged");
    let lost = Document::default().resolve_dimensions(&Model::default(), &deleted, &[id]).unwrap();
    assert_eq!(lost[0].status, Status::lost(format!("pitch circle `{circle_id}` no longer exists")));
    assert_eq!((lost[0].number.as_deref(), lost[0].label), (None, None), "nothing measured to show");

    let other = d.allocate_id(&mut id_source).unwrap();
    d.add_views([Arc::new(View { id: other, place: ViewPlace::At([300.0, 150.0]), ..(*d.views[0]).clone() })]);
    d.validate().unwrap();
    let elsewhere = format!("damaged drawing: dimension {pitch_id}: pitch circle {circle_id} is on another view");
    let circle_record = |v: &mut Value| v["centre_circles"].as_array_mut().unwrap()[0]["view"] = json!(ids::encode(other));
    assert_eq!(refused(&d, circle_record), elsewhere);
    assert!(refused(&d, |v| dim(v, &pitch_id)["kind"]["pitch"]["circle"] = json!("view")).starts_with("damaged drawing: "));

    d.set_pitch_text("{value} B.C.");
    let mut v = file(&d);
    assert_eq!(v["pitch_text"], "{value} B.C.");
    assert_eq!(dim(&mut v, &pitch_id)["override_text"], "{value} PCD", "a dimension placed before keeps its own text");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap().pitch_text(), "{value} B.C.");
    assert_eq!(template::from_drawing(&d).unwrap().pitch_text(), "{value} B.C.", "the template keeps it");
    let sized = "damaged drawing: the text of a new pitch circle dimension is 1 to 1024 bytes";
    assert_eq!(refused(&d, |v| v["pitch_text"] = json!("")), sized);
    assert_eq!(refused(&d, |v| v["pitch_text"] = json!("x".repeat(MAX_TEXT_BYTES + 1))), sized);
    assert!(refused(&d, |v| v["pitch_text"] = json!("{count} PCD")).contains("`{count}` is not something a dimension's text can show"));
    d.set_pitch_text(DEFAULT_PITCH_TEXT);
    assert_eq!(d.pitch_text, None, "back to the default: saved as nothing");
}

/// A dimension between centres saves each end by what it is, centre annotations by id, and reads
/// back as saved; an older drawing saves as before. An end deleted since leaves it lost, by the end's
/// id; an end on another view, a line end that is neither `a` nor `b`, one end named twice, or a
/// direction other than square to a line is refused.
#[test]
fn a_centres_dimension_saves_its_ends_by_id_and_refuses_a_slanted_line() {
    use crate::drawing::centre_line::{CentreLine, LineEnds};
    use crate::drawing::centre_mark::CentreMark;
    use crate::{Document, Model};

    let (mut d, _) = measured();
    let before = d.to_json().unwrap();
    assert!(!before.contains("centres"), "{before}");

    let mut id_source = IdSource::seeded(SEED + 3);
    let view = d.views[0].id;
    let mark = d.allocate_id(&mut id_source).unwrap();
    d.add_centre_marks([Arc::new(CentreMark {
        id: mark,
        view,
        edge: edge("F4:hole|F1:front"),
        overshoot_mm: 2.0,
        end_overshoot_mm: None,
        along: None,
    })]);
    let line = d.allocate_id(&mut id_source).unwrap();
    let hole = |name: &str| ModelPoint::Body(BodyPoint { centre: true, ..body_corner(&[name]) });
    let runs = LineEnds::Points { a: hole("F5:hole|F1:front"), b: hole("F6:hole|F1:front") };
    d.add_centre_lines([Arc::new(CentreLine { id: line, view, runs, overshoot_mm: 2.0, end_overshoot_mm: None })]);
    let id = d.allocate_id(&mut id_source).unwrap();
    let kind = DimensionKind::Centres {
        a: CentreEnd::Mark(mark),
        b: CentreEnd::Line(line),
        direction: LinearDirection::Aligned,
        reading: Reading::Projected,
    };
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 5.0,
        text: TextPlace::Centred,
        decimals: 2,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        text_direction: None,
        extension_beside_round: false,
    })]);
    d.validate().unwrap();
    let (mark_id, line_id, centres_id) = (ids::encode(mark), ids::encode(line), ids::encode(id));
    let mut v = file(&d);
    let saved = json!({"centres": {"a": {"mark": mark_id}, "b": {"line": line_id}, "direction": "aligned", "reading": "projected"}});
    assert_eq!(dim(&mut v, &centres_id)["kind"], saved);
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    dim(&mut v, &centres_id)["kind"]["centres"]["b"] = json!({"line_end": {"line": line_id, "end": 1}});
    let to_end = Drawing::from_json(&v.to_string()).unwrap();
    let DimensionKind::Centres { b, .. } = &to_end.dimension(id).unwrap().kind else { panic!("a dimension between centres") };
    assert_eq!(b, &CentreEnd::LineEnd { line, end: 1 });
    assert!(b.references().is_empty(), "an annotation's references are its own");
    assert_eq!(CentreEnd::Point(hole("F5:hole|F1:front")).references().len(), 1);

    let mut deleted = d.clone();
    deleted.centre_marks.retain(|m| m.id != mark);
    deleted.validate().unwrap();
    let lost = Document::default().resolve_dimensions(&Model::default(), &deleted, &[id]).unwrap();
    assert_eq!(lost[0].status, Status::lost(format!("centre mark `{mark_id}` no longer exists")));

    let damaged = |why: &str| format!("damaged drawing: dimension {centres_id}: {why}");
    let slanted = "a distance to a line is measured square to it as the view shows it: `aligned` and `projected`";
    assert_eq!(refused(&d, |v| dim(v, &centres_id)["kind"]["centres"]["direction"] = json!("horizontal")), damaged(slanted));
    assert_eq!(refused(&d, |v| dim(v, &centres_id)["kind"]["centres"]["reading"] = json!("true")), damaged(slanted));
    let twice = |v: &mut Value| dim(v, &centres_id)["kind"]["centres"]["b"] = json!({"mark": mark_id});
    assert_eq!(refused(&d, twice), damaged("it names one end twice"));
    let third = |v: &mut Value| dim(v, &centres_id)["kind"]["centres"]["b"] = json!({"line_end": {"line": line_id, "end": 2}});
    assert_eq!(refused(&d, third), damaged("a centre line's end is 0 (`a`) or 1 (`b`)"));
    let other = d.allocate_id(&mut id_source).unwrap();
    d.add_views([Arc::new(View { id: other, place: ViewPlace::At([300.0, 150.0]), ..(*d.views[0]).clone() })]);
    d.validate().unwrap();
    let moved = |v: &mut Value| v["centre_marks"].as_array_mut().unwrap()[0]["view"] = json!(ids::encode(other));
    assert_eq!(refused(&d, moved), damaged(&format!("centre mark {mark_id} is on another view")));
    assert!(check_centres(&CentreEnd::Mark(mark), &CentreEnd::Circle(line), LinearDirection::Horizontal, Reading::Projected).is_ok());
}
/// A chain's point can be a centre annotation (#32487), saved by id as a distance between centres
/// saves the same end, and read back as saved; the chain measures that annotation. As a linear
/// dimension's corner, or with its mark on another view, the drawing refuses it.
#[test]
fn a_chain_saves_a_centre_point_by_id_and_a_linear_corner_refuses_one() {
    use crate::drawing::centre_mark::CentreMark;
    use crate::model_ref::CentrePoint;

    let (mut d, _) = measured();
    let mut id_source = IdSource::seeded(SEED + 4);
    let view = d.views[0].id;
    let mark = d.allocate_id(&mut id_source).unwrap();
    let edge = edge("F4:hole|F1:front");
    d.add_centre_marks([Arc::new(CentreMark { id: mark, view, edge, overshoot_mm: 2.0, end_overshoot_mm: None, along: None })]);
    let hole = |name: &str| ModelPoint::Body(BodyPoint { centre: true, ..body_corner(&[name]) });
    let points = vec![ModelPoint::Centre(CentrePoint::Mark(mark)), hole("F5:hole|F1:front"), hole("F6:hole|F1:front")];
    let kind = DimensionKind::Chain { points, direction: LinearDirection::Horizontal };
    assert_eq!(kind.centre_annotations(), [mark], "the chain measures the mark");
    let id = d.allocate_id(&mut id_source).unwrap();
    let record = Dimension {
        id,
        view,
        kind,
        offset_mm: 5.0,
        text: TextPlace::Centred,
        decimals: 2,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        text_direction: None,
        extension_beside_round: false,
    };
    d.add_dimensions([Arc::new(record)]);
    d.validate().unwrap();
    let (mark_id, chain_id) = (ids::encode(mark), ids::encode(id));
    let mut v = file(&d);
    let saved = dim(&mut v, &chain_id)["kind"]["chain"]["points"].clone();
    assert_eq!(saved[0], json!({"mark": mark_id}), "{saved}");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);

    let damaged = |why: &str| format!("damaged drawing: dimension {chain_id}: {why}");
    let linear = json!({"linear": {"a": {"mark": mark_id}, "b": saved[1], "direction": "aligned", "reading": "projected"}});
    let as_corner = |v: &mut Value| dim(v, &chain_id)["kind"] = linear.clone();
    let why = "a centre annotation is a point of a chain or a set only: between two centres, use a `centres` dimension";
    assert_eq!(refused(&d, as_corner), damaged(why));
    let other = d.allocate_id(&mut id_source).unwrap();
    d.add_views([Arc::new(View { id: other, place: ViewPlace::At([300.0, 150.0]), ..(*d.views[0]).clone() })]);
    let moved = |v: &mut Value| v["centre_marks"].as_array_mut().unwrap()[0]["view"] = json!(ids::encode(other));
    assert_eq!(refused(&d, moved), damaged(&format!("centre mark {mark_id} is on another view")));
}

/// An angle between centre lines saves each line by what it is, a radius by its circle's id and its
/// hole, and reads back as saved. A radius whose circle no longer goes through its hole is lost,
/// naming the hole. Round the other side of two radii it saves as the reflex angle; radii of two
/// circles and one line twice are refused.
#[test]
fn a_centre_angle_saves_its_radii_by_circle_and_hole() {
    use crate::drawing::centre_circle::CentreCircle;
    use crate::{Document, Model};

    let (mut d, _) = measured();
    let mut id_source = IdSource::seeded(SEED + 4);
    let view = d.views[0].id;
    let holes = ["F4:hole|F1:front", "F5:hole|F1:front", "F6:hole|F1:front", "F7:hole|F1:front"].map(edge).to_vec();
    let circle = d.allocate_id(&mut id_source).unwrap();
    d.add_centre_circles([Arc::new(CentreCircle { id: circle, view, holes: holes.clone(), overshoot_mm: 2.0, from_centre: false })]);
    let id = d.allocate_id(&mut id_source).unwrap();
    let radius = |hole: usize| AngleLine::Radius { circle, hole: holes[hole].clone() };
    let kind = DimensionKind::CentreAngle { a: radius(0), b: radius(1), reading: Reading::Projected, other_side: false };
    d.add_dimensions([Arc::new(Dimension {
        id,
        view,
        kind,
        offset_mm: 10.0,
        text: TextPlace::Centred,
        decimals: 1,
        override_text: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        tolerance_from: None,
        text_height: None,
        length_format: None,
        alternate_unit: None,
        first_end: None,
        second_end: None,
        jogged: false,
        extension_from_point: false,
        text_direction: None,
        extension_beside_round: false,
    })]);
    d.validate().unwrap();
    let (circle_id, angle_id) = (ids::encode(circle), ids::encode(id));
    let mut v = file(&d);
    let saved = dim(&mut v, &angle_id)["kind"]["centre_angle"].clone();
    assert_eq!(saved["a"]["radius"]["circle"], json!(circle_id), "{saved}");
    assert_eq!(saved["b"]["radius"]["hole"], file(&d)["centre_circles"][0]["holes"][1], "{saved}");
    assert_eq!(saved.get("other_side"), None, "written only when true");
    assert_eq!(Drawing::from_json(&v.to_string()).unwrap(), d);
    assert!(d.dimension(id).unwrap().kind.is_angle(), "it reads in degrees");
    assert!(at_pitch_centre(&radius(0), &radius(1)) && !at_pitch_centre(&radius(0), &AngleLine::Edge(holes[2].clone())));

    let mut fewer = d.clone();
    let mut through = (*fewer.centre_circles[0]).clone();
    through.holes.remove(0);
    fewer.centre_circles.retain(|c| c.id != circle);
    fewer.add_centre_circles([Arc::new(through)]);
    fewer.validate().unwrap();
    let lost = Document::default().resolve_dimensions(&Model::default(), &fewer, &[id]).unwrap();
    assert_eq!(lost[0].status, Status::lost(format!("pitch circle `{circle_id}` no longer goes through hole `F4:hole|F1:front`")));

    let damaged = |why: &str| format!("damaged drawing: dimension {angle_id}: {why}");
    let mut reflex = file(&d);
    dim(&mut reflex, &angle_id)["kind"]["centre_angle"]["other_side"] = json!(true);
    assert!(Drawing::from_json(&reflex.to_string()).is_ok(), "round the other side of the centre: the reflex angle");
    let twice = |v: &mut Value| {
        let a = dim(v, &angle_id)["kind"]["centre_angle"]["a"].clone();
        dim(v, &angle_id)["kind"]["centre_angle"]["b"] = a;
    };
    assert_eq!(refused(&d, twice), damaged("it names one line twice"));
    let second = d.allocate_id(&mut id_source).unwrap();
    d.add_centre_circles([Arc::new(CentreCircle { id: second, view, holes: holes.clone(), overshoot_mm: 2.0, from_centre: false })]);
    d.validate().unwrap();
    let apart = |v: &mut Value| dim(v, &angle_id)["kind"]["centre_angle"]["b"]["radius"]["circle"] = json!(ids::encode(second));
    assert_eq!(refused(&d, apart), damaged("an angle between radii is at the centre of one pitch circle"));
}

/// Regression for #34767: a slot-shaped plate (280 x 35 x 4) chamfered through its full 4 mm
/// thickness turns both round ends into cones whose bottom circular edges bound the 280 mm overall
/// width. `overall_kind` must measure 280 mm on both the top and front views, as well as when one
/// end is flat and the other is a full-depth chamfered cone.
#[test]
fn overall_dimension_measures_full_depth_chamfered_cone_ends() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let slot = cad_values::Loop2 {
        segs: vec![
            cad_values::Seg2::Line { a: Vec2::new(17.5, 0.0), b: Vec2::new(262.5, 0.0) },
            cad_values::Seg2::Arc { center: Vec2::new(262.5, 17.5), radius: 17.5, start: -FRAC_PI_2, sweep: PI },
            cad_values::Seg2::Line { a: Vec2::new(262.5, 35.0), b: Vec2::new(17.5, 35.0) },
            cad_values::Seg2::Arc { center: Vec2::new(17.5, 17.5), radius: 17.5, start: FRAC_PI_2, sweep: PI },
        ],
    };
    let region = cad_values::Region2 { outer: slot, holes: vec![] };
    let plate = solidcraft_kernel::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, 4.0).unwrap().pop().unwrap();
    let picks = [Vec3::new(140.0, 0.0, 4.0), Vec3::new(140.0, 35.0, 4.0), Vec3::new(0.0, 17.5, 4.0), Vec3::new(280.0, 17.5, 4.0)];
    let chamfered = solidcraft_kernel::chamfer(&plate, &picks, 4.0).unwrap();

    for frame in dimension_frames() {
        let mut doc = Document::new("test");
        let feature = doc
            .add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "17.5".into(),
                    height: "4".into(),
                    operation: crate::Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut b = ModelBody::new(BODY.into(), chamfered.clone(), feature);
        b.names = crate::naming::NameCell::known(Arc::new((0..b.body.face_count()).map(|i| format!("F{feature}:face:{i}")).collect()));
        doc.body_offsets.insert(BODY.into(), frame);
        let state = crate::ModelState::default().with_bodies(vec![b]);
        let model = Model::showing(&doc, Arc::new(state));

        let top = Plane::new(Vec3::ZERO, apply_vector(&frame, Vec3::X), apply_vector(&frame, Vec3::Y)).unwrap();
        let front = Plane::new(Vec3::ZERO, apply_vector(&frame, Vec3::X), apply_vector(&frame, Vec3::Z)).unwrap();
        for (name, basis) in [("top", top), ("front", front)] {
            let DimensionKind::Faces { a, b, direction } =
                doc.overall_kind(&model, BODY, &[], &basis, false).unwrap_or_else(|e| panic!("{name}: {e}"))
            else {
                panic!("{name}: expected a face-to-face overall dimension");
            };
            let got = Lookup::new(&doc, &model).faces(&a, &b, direction, &basis).unwrap();
            assert!((got.measured.value - 280.0).abs() < 1e-6, "{name}: measured {:?}", got.measured);
        }
    }

    // One flat end at x = 0 and one full-depth chamfered cone end reaching x = 280.
    let d_shape = cad_values::Loop2 {
        segs: vec![
            cad_values::Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(262.5, 0.0) },
            cad_values::Seg2::Arc { center: Vec2::new(262.5, 17.5), radius: 17.5, start: -FRAC_PI_2, sweep: PI },
            cad_values::Seg2::Line { a: Vec2::new(262.5, 35.0), b: Vec2::new(0.0, 35.0) },
            cad_values::Seg2::Line { a: Vec2::new(0.0, 35.0), b: Vec2::new(0.0, 0.0) },
        ],
    };
    let d_plate = solidcraft_kernel::extrude(&Plane::XY, &[cad_values::Region2 { outer: d_shape, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
    let d_chamfered = solidcraft_kernel::chamfer(&d_plate, &[Vec3::new(280.0, 17.5, 4.0)], 4.0).unwrap();
    {
        let mut doc = Document::new("d_shape");
        let feature = doc
            .add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "17.5".into(),
                    height: "4".into(),
                    operation: crate::Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut b = ModelBody::new(BODY.into(), d_chamfered, feature);
        b.names = crate::naming::NameCell::known(Arc::new((0..b.body.face_count()).map(|i| format!("F{feature}:face:{i}")).collect()));
        let state = crate::ModelState::default().with_bodies(vec![b]);
        let model = Model::showing(&doc, Arc::new(state));
        for (name, basis) in [("top", Plane::XY), ("front", Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap())] {
            let DimensionKind::Faces { a, b, direction } =
                doc.overall_kind(&model, BODY, &[], &basis, false).unwrap_or_else(|e| panic!("d_shape {name}: {e}"))
            else {
                panic!("d_shape {name}: expected Faces");
            };
            let got = Lookup::new(&doc, &model).faces(&a, &b, direction, &basis).unwrap();
            assert!((got.measured.value - 280.0).abs() < 1e-6, "d_shape {name}: {:?}", got.measured);
        }
    }

    // Kinked right end arc through (262.5, 0), (280.178, 17.5), (262.5, 35) meeting the straight
    // sides at a slight kink.
    let kink_r = (17.5 * 17.5 + 17.678 * 17.678) / (2.0 * 17.678);
    let kink_cx = 280.178 - kink_r;
    let kink_start = (-17.5_f64).det_atan2(262.5 - kink_cx);
    let kink_end = 17.5_f64.det_atan2(262.5 - kink_cx);
    let kink_slot = cad_values::Loop2 {
        segs: vec![
            cad_values::Seg2::Line { a: Vec2::new(17.5, 0.0), b: Vec2::new(262.5, 0.0) },
            cad_values::Seg2::Arc { center: Vec2::new(kink_cx, 17.5), radius: kink_r, start: kink_start, sweep: kink_end - kink_start },
            cad_values::Seg2::Line { a: Vec2::new(262.5, 35.0), b: Vec2::new(17.5, 35.0) },
            cad_values::Seg2::Arc { center: Vec2::new(17.5, 17.5), radius: 17.5, start: FRAC_PI_2, sweep: PI },
        ],
    };
    let kink_plate =
        solidcraft_kernel::extrude(&Plane::XY, &[cad_values::Region2 { outer: kink_slot, holes: vec![] }], 0.0, 4.0).unwrap().pop().unwrap();
    let kink_chamfered = solidcraft_kernel::chamfer(
        &kink_plate,
        &[Vec3::new(140.0, 0.0, 4.0), Vec3::new(140.0, 35.0, 4.0), Vec3::new(0.0, 17.5, 4.0), Vec3::new(280.178, 17.5, 4.0)],
        4.0,
    )
    .unwrap();
    {
        let mut doc = Document::new("kink");
        let feature = doc
            .add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "17.5".into(),
                    height: "4".into(),
                    operation: crate::Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut b = ModelBody::new(BODY.into(), kink_chamfered, feature);
        b.names = crate::naming::NameCell::known(Arc::new((0..b.body.face_count()).map(|i| format!("F{feature}:face:{i}")).collect()));
        let state = crate::ModelState::default().with_bodies(vec![b]);
        let model = Model::showing(&doc, Arc::new(state));
        for (name, basis) in [("top", Plane::XY), ("front", Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap())] {
            let DimensionKind::Faces { a, b, direction } =
                doc.overall_kind(&model, BODY, &[], &basis, false).unwrap_or_else(|e| panic!("kink {name}: {e}"))
            else {
                panic!("kink {name}: expected Faces");
            };
            let got = Lookup::new(&doc, &model).faces(&a, &b, direction, &basis).unwrap();
            assert!((got.measured.value - 280.178).abs() < 1e-6, "kink {name}: {:?}", got.measured);
        }
    }

    // An internal countersink cone (cavity) must be refused as a face bound.
    let block = solidcraft_kernel::box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
    let countersink = less(block, cone_solid(2.0, 8.0, 10.0));
    {
        let mut doc = Document::new("cavity");
        let feature = doc
            .add_feature(
                crate::FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::ZERO),
                    axis: crate::dir_expr(Vec3::Z),
                    radius: "8".into(),
                    height: "10".into(),
                    operation: crate::Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut b = ModelBody::new(BODY.into(), countersink, feature);
        b.names = crate::naming::NameCell::known(Arc::new((0..b.body.face_count()).map(|i| format!("F{feature}:face:{i}")).collect()));
        let cone_idx = curved_of(&b).iter().position(|c| matches!(c, Some(Curved::Cone(_)))).unwrap();
        let cone_face = dimension_face(&b, cone_idx);
        let state = crate::ModelState::default().with_bodies(vec![b]);
        let model = Model::showing(&doc, Arc::new(state));
        assert!(matches!(Lookup::new(&doc, &model).bound(&cone_face), Err(Status::Unmeasurable(_))));
    }
}

/// An angle's line (#33251) is saved as an angle's edge always was, bare, or as `{"axis": face}`
/// for a cylinder's or cone's axis, and reads back as it was saved. An axis with another field, and
/// an edge wrapped as `{"edge": …}`, are not an angle's line; a face's name past a reference's
/// limit is refused as an edge's is.
#[test]
fn an_angles_line_saves_an_edge_bare_and_an_axis_by_its_face() {
    let edge = json!({"body": "B", "origin_feature": 1, "name": "F1:front|F1:top"});
    let axis = json!({"axis": {"body": "B", "origin_feature": 1, "name": "F2:side"}});
    let read: AngleArm = serde_json::from_value(edge.clone()).unwrap();
    assert!(matches!(read, AngleArm::Edge(_)), "{read:?}");
    assert_eq!(serde_json::to_value(&read).unwrap(), edge);
    let read: AngleArm = serde_json::from_value(axis.clone()).unwrap();
    assert!(matches!(&read, AngleArm::Axis(line) if line.axis.name == "F2:side"), "{read:?}");
    assert_eq!(serde_json::to_value(&read).unwrap(), axis);
    let mut extra = axis.clone();
    extra["side"] = json!("near");
    assert!(serde_json::from_value::<AngleArm>(extra).is_err());
    assert!(serde_json::from_value::<AngleArm>(json!({"edge": edge})).is_err());
    let long = ModelFace { body: "B".into(), origin_feature: 1, name: "F".repeat(MAX_REFERENCE_NAME_BYTES + 1), path: Vec::new() };
    assert!(check_arm(&AngleArm::axis(long)).is_err());
}
