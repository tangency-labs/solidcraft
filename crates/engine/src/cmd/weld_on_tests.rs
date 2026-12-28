//! Weld-on parts from end to end: placed and changed by their commands.

use serde_json::{Value, json};
use solidcraft_doc::weld_on::Layout;
use solidcraft_geom::Vec3Geom;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A plate 200 x 60 x 8, its top at z = 0.
fn plate() -> Session {
    let mut s = Session::default();
    let plate = json!({"length": 200, "width": 60, "height": 8, "corner": [-100, -30, -8], "operation": "new", "body_name": "Plate"});
    run(&mut s, "solid.box", plate);
    s
}

/// The box round each placement of `made`'s part, as [x of the middle, y of the middle, lowest z, highest z], by x, then y.
fn standing(s: &Session, made: &Value) -> Vec<[f64; 4]> {
    let comp = made["component"].as_u64().unwrap();
    let world = s.world_state().unwrap();
    let own = s.model.state();
    let names = s.placed_document().body_frames_with_source(&own);
    let mut out: Vec<[f64; 4]> = names
        .iter()
        .filter(|(_, _, owner, ..)| *owner == comp)
        .map(|(name, ..)| {
            let b = world.body(name).unwrap().body.exact_bounds().unwrap();
            [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0, b.min.z, b.max.z]
        })
        .collect();
    out.sort_by(|a, b| (a[0].round(), a[1]).partial_cmp(&(b[0].round(), b[1])).unwrap());
    out
}

fn same(found: &[[f64; 4]], want: &[[f64; 4]]) -> bool {
    found.len() == want.len() && found.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// How far the edge the weld holds of each foot lies from the nearest of `middles`.
fn reach(s: &Session, middles: &[[f64; 2]]) -> Vec<f64> {
    let (now, gone) = s.weld_to_edit(s.doc.welds[0].id).unwrap();
    assert!(gone.is_empty());
    let off = |p: [f64; 3]| middles.iter().map(|m| cad_geom::det::hypot(p[0] - m[0], p[1] - m[1])).fold(f64::INFINITY, f64::min);
    now.picks["ring"].iter().map(|p| off(p.edge.unwrap())).collect()
}

fn all(found: &[f64], count: usize, want: f64) -> bool {
    found.len() == count && found.iter().all(|r| (r - want).abs() < 1e-6)
}

/// A stud at x = -80 patterned to four, 30 apart, and all four welded by welding the part again. The pattern made two by
/// its parameter: the weld keeps its id and holds the feet at -80 and -50, none lost. One undo brings all four back.
#[test]
fn weld_on_a_smaller_pattern_leaves_the_weld_w911b() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-80, 0, 0]]}));
    let comp = made["component"].as_u64().unwrap();
    let name = s.doc.components.iter().find(|c| c.id == comp).unwrap().name.clone();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "4", "unit": ""}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": [name], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30}));
    run(&mut s, "weld.delete", json!({"id": made["weld"]}));
    let weld = run(&mut s, "weld.part.edit", json!({"component": comp}))["weld"].as_u64().unwrap();
    let four = [[-80.0, 0.0], [-50.0, 0.0], [-20.0, 0.0], [10.0, 0.0]];
    assert!(all(&reach(&s, &four), 4, 4.5));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert_eq!(s.doc.welds.iter().map(|w| w.id).collect::<Vec<_>>(), [weld]);
    assert!(all(&reach(&s, &four[..2]), 2, 4.5));
    run(&mut s, "edit.undo", json!({}));
    assert!(all(&reach(&s, &four), 4, 4.5));
}

/// A nut M8 of DIN 929 (6.5 high, its pilot 0.5 long) clicked on the rim of a hole of 11 at x = 20: it stands in the hole's
/// middle, from -0.5 to 6.5, by one joint. The hole moved to x = 40 takes the nut along: the joint is on the hole.
#[test]
fn weld_on_a_nut_follows_its_hole_w911b() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "20 mm", "unit": "mm"}));
    run(&mut s, "solid.hole", json!({"position": ["x", "0", "0"], "diameter": 11}));
    let made = run(&mut s, "weld.part.place", json!({"kind": "nut_hexagon", "size": "M8", "at": [[25.5, 0, 0]]}));
    assert_eq!((made["joints"].as_array().map(Vec::len), made["left_out"].as_array().map(Vec::len)), (Some(1), Some(0)), "{made}");
    let at = |s: &Session| standing(s, &made);
    assert!(same(&at(&s), &[[20.0, 0.0, -0.5, 6.5]]), "{:?}", at(&s));
    run(&mut s, "parameters.change", json!({"name": "x", "expression": "40 mm"}));
    assert!(same(&at(&s), &[[40.0, 0.0, -0.5, 6.5]]), "{:?}", at(&s));
}

/// ISO 13918 PT M8x20 loses 0.3 of its length to the tip: it stands 20 - 0.3 = 19.7 high on a foot of 9, its edge 4.5
/// from the middle. One undo takes the part, its joints, its weld and its record away.
#[test]
fn weld_on_studs_are_placed_with_their_weld_in_one_step_w910() {
    let mut s = plate();
    let (undo, joints) = (s.undo.len(), s.doc.assembly.joints.len());
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-20, 0, 0], [20, 5, 0]]}));
    assert!(same(&standing(&s, &made), &[[-20.0, 0.0, 0.0, 19.7], [20.0, 5.0, 0.0, 19.7]]), "{:?}", standing(&s, &made));
    assert!(all(&reach(&s, &[[-20.0, 0.0], [20.0, 5.0]]), 2, 4.5));
    assert_eq!((&made["number"], &made["left_out"]), (&json!("W1"), &json!([])));
    assert_eq!((made["occurrences"].as_array().unwrap().len(), made["joints"].as_array().unwrap().len()), (2, 2));
    let record = &s.doc.weld_parts[&made["component"].as_u64().unwrap()];
    assert_eq!((record.weld, record.process.as_str(), record.at.len()), (made["weld"].as_u64(), "786", 2));
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.weld_parts.is_empty() && s.doc.welds.is_empty() && s.doc.parts.is_empty());
    assert_eq!((s.doc.assembly.joints.len(), s.doc.occurrences.len()), (joints, 0));
}

/// An unknown kind, a place off the plate, a layout with two places, a thread name with a size: refused, and the design
/// and its undo steps are as they were.
#[test]
fn weld_on_a_refusal_leaves_the_design_alone_w910() {
    let mut s = plate();
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let row = json!({"row": {"count": 3, "pitch": 20}});
    for p in [
        json!({"kind": "stud_xy", "size": "M8", "at": [[0, 0, 0]]}),
        json!({"kind": "stud_pt", "size": "M8", "at": [[0, 0, 50]]}),
        json!({"kind": "stud_pt", "size": "M8", "at": [[0, 0, 0], [40, 0, 0]], "layout": row}),
        json!({"kind": "stud_pt", "size": "M8", "thread_name": "5/16-18 UNC", "at": [[0, 0, 0]]}),
    ] {
        assert!(s.execute("weld.part.place", &p).is_err(), "{p}");
        assert!(*s.doc == *doc && s.undo.len() == undo, "{p}");
    }
}

/// M8 to M6: a foot of 7.5, its edge 3.75 from the middle, 20 - 0.3 = 19.7 high as before; the same placements, joints,
/// weld id and number. `parts.resize` back to M8 (20 long,
/// the listed length nearest 2.5 x 8) does the same.
#[test]
fn weld_on_a_new_size_keeps_the_weld_w910() {
    let mut s = plate();
    let middles = [[-20.0, 0.0], [20.0, 0.0]];
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-20, 0, 0], [20, 0, 0]]}));
    let now = run(&mut s, "weld.part.edit", json!({"component": made["component"], "size": "M6", "length": 20}));
    for key in ["component", "occurrences", "joints", "weld", "number"] {
        assert_eq!(now[key], made[key], "{key}");
    }
    assert!(all(&reach(&s, &middles), 2, 3.75));
    assert!(same(&standing(&s, &made), &[[-20.0, 0.0, 0.0, 19.7], [20.0, 0.0, 0.0, 19.7]]));
    run(&mut s, "parts.resize", json!({"component": made["component"], "size": "M8"}));
    assert_eq!((s.doc.welds.len(), Some(s.doc.welds[0].id)), (1, made["weld"].as_u64()));
    assert!(all(&reach(&s, &middles), 2, 4.5));
}

/// The bill of materials counts by part number: 5 and 7 studs placed in two goes are one row of 12.
#[test]
fn weld_on_two_goes_are_one_row_of_the_bill_w910() {
    let mut s = plate();
    for (y, count) in [(-10, 5), (10, 7)] {
        let row = json!({"row": {"count": count, "pitch": 20, "along": [1, 0, 0]}});
        run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-60, y, 0]], "layout": row}));
    }
    let bill = run(&mut s, "assembly.bom", json!({}));
    let counts: Vec<&Value> =
        bill["rows"].as_array().unwrap().iter().filter(|r| r["part_number"] == "ISO 13918 PT M8x20").map(|r| &r["count"]).collect();
    assert_eq!(counts, [&json!(12)], "{bill}");
}

/// Three studs 20 apart from x = -40, then five 30 apart (-40, -10, 20, 50, 80), then two, then a single one: the first
/// one never moves, the weld keeps its id, and no joint is left over.
#[test]
fn weld_on_a_row_is_set_out_anew_w910() {
    let mut s = plate();
    let row = |count: u32, pitch: f64| json!({"row": {"count": count, "pitch": pitch, "along": [1, 0, 0]}});
    let place = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-40, 0, 0]], "layout": row(3, 20.0)});
    let made = run(&mut s, "weld.part.place", place);
    let at = |xs: &[f64]| xs.iter().map(|x| [*x, 0.0, 0.0, 19.7]).collect::<Vec<_>>();
    assert!(same(&standing(&s, &made), &at(&[-40.0, -20.0, 0.0])), "{:?}", standing(&s, &made));
    for (layout, xs) in [(row(5, 30.0), vec![-40.0, -10.0, 20.0, 50.0, 80.0]), (row(2, 30.0), vec![-40.0, -10.0]), (json!("single"), vec![-40.0])] {
        let now = run(&mut s, "weld.part.edit", json!({"component": made["component"], "layout": layout}));
        assert!(same(&standing(&s, &made), &at(&xs)), "{layout}: {:?}", standing(&s, &made));
        assert_eq!((&now["weld"], &now["occurrences"][0]), (&made["weld"], &made["occurrences"][0]));
        let middles: Vec<[f64; 2]> = xs.iter().map(|x| [*x, 0.0]).collect();
        assert!(all(&reach(&s, &middles), xs.len(), 4.5));
        assert_eq!(s.doc.assembly.joints.len(), xs.len());
    }
}

/// The plate moved 50 up with its row of two: a third stud goes where the plate is now, not where it was.
#[test]
fn weld_on_a_layout_follows_a_moved_plate_w910() {
    let old = solidcraft_doc::weld_on::WeldPart {
        weld: None,
        typed: super::Dims::new(),
        process: "786".into(),
        at: vec![[0.0, 0.0, 0.0]],
        layout: serde_json::from_value::<Layout>(json!({"row": {"count": 2, "pitch": 20}})).ok(),
    };
    let points = |points: &[[f64; 3]]| points.iter().copied().map(cad_values::Vec3::from).collect::<Vec<_>>();
    let start = |old: &_, at: &[[f64; 3]]| super::place::start(old, &points(at)).map(<[f64; 3]>::from).unwrap();
    assert_eq!(start(&old, &[[0.0, 0.0, 50.0], [20.0, 0.0, 50.0]]), [0.0, 0.0, 50.0]);
    // (one was left out or deleted: which place is empty is not known, so the place asked for)
    assert_eq!(start(&old, &[[20.0, 0.0, 50.0]]), [0.0, 0.0, 0.0]);
    // a circle of 40 about [0, 0]: four stand on it, their mean is the middle
    let circle = serde_json::from_value(json!({"circle": {"count": 4, "diameter": 40}})).ok();
    let old = solidcraft_doc::weld_on::WeldPart { layout: circle, ..old };
    let four = [[20.0, 0.0, 50.0], [0.0, 20.0, 50.0], [-20.0, 0.0, 50.0], [0.0, -20.0, 50.0]];
    assert_eq!(start(&old, &four), [0.0, 0.0, 50.0]);
}

/// L2 (w910): three along x, 20 apart, whose plate was turned a quarter: a fourth goes on along y, where they stand now. A direction
/// picked anew counts, one part alone tells no way, and neither does a row with one left out.
#[test]
fn weld_on_a_row_goes_on_along_its_turned_plate_w979q() {
    use solidcraft_doc::weld_on::Row;
    let row = |count: u32, along: [f64; 3]| Layout::Row(Row { count, pitch: 20.0, along: Some(along) });
    let old = |count: u32| solidcraft_doc::weld_on::WeldPart {
        weld: None,
        typed: super::Dims::new(),
        process: "786".into(),
        at: vec![[0.0, 0.0, 0.0]],
        layout: Some(row(count, [1.0, 0.0, 0.0])),
    };
    let stand: Vec<cad_values::Vec3> = [[0.0, 0.0, 0.0], [0.0, 20.0, 0.0], [0.0, 40.0, 0.0]].map(cad_values::Vec3::from).to_vec();
    let along = |asked: Layout, count: u32, stand: &[cad_values::Vec3]| match super::place::turned(asked, &old(count), stand) {
        Layout::Row(row) => row.along,
        _ => None,
    };
    let x = [1.0, 0.0, 0.0];
    assert_eq!(along(row(4, x), 3, &stand), Some([0.0, 20.0, 0.0]));
    assert_eq!(along(row(4, [0.0, 0.0, 1.0]), 3, &stand), Some([0.0, 0.0, 1.0]));
    assert_eq!(along(row(4, x), 1, &stand[..1]), Some(x));
    assert_eq!(along(row(4, x), 3, &stand[..2]), Some(x));
}

/// L2 (w907): a stud on the upright side of a block, clicked at z = -30: it stands out from y = 30 to 49.7, its middle at 39.85, its
/// foot of 9 from z = -34.5 to -25.5, with its weld.
#[test]
fn weld_on_a_stud_stands_out_from_an_upright_face_w979q() {
    let mut s = Session::default();
    let block = json!({"length": 200, "width": 60, "height": 60, "corner": [-100, -30, -60], "operation": "new", "body_name": "Block"});
    run(&mut s, "solid.box", block);
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[10, 30, -30]]}));
    assert!(same(&standing(&s, &made), &[[10.0, 39.85, -34.5, -25.5]]), "{:?}", standing(&s, &made));
    assert_eq!((s.doc.welds.len(), &made["left_out"]), (1, &json!([])));
}

/// H119 (w907): the plate turned 30 degrees about y: its top looks along [sin 30, 0, cos 30]. The stud clicked on its middle has its foot
/// of 9 in that face, down to z = -4.5 sin 30 = -2.25, stands up past 19.7 cos 30 = 17.0607, and its weld is on the foot's own edge.
#[test]
fn weld_on_a_stud_stands_square_on_a_slanted_plate_w979zr() {
    let mut s = plate();
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 1, 0], "angle": 30, "origin": [0, 0, 0]}));
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[0, 0, 0]]}));
    let stands = standing(&s, &made);
    let [[_, y, low, high]] = stands[..] else { panic!("one stud: {stands:?}") };
    assert!(y.abs() < 1e-6 && (low + 2.25).abs() < 1e-6 && high > 17.0607, "{stands:?}");
    assert_eq!((&made["left_out"], made["joints"].as_array().map(Vec::len)), (&json!([]), Some(1)));
    let (now, _) = s.weld_to_edit(s.doc.welds[0].id).unwrap();
    let [x, y, z] = now.picks["ring"][0].edge.unwrap();
    // (in the face: z = -x tan 30)
    assert!((cad_geom::det::hypot(cad_geom::det::hypot(x, y), z) - 4.5).abs() < 1e-6 && (z * 3.0_f64.sqrt() + x).abs() < 1e-6, "{x} {y} {z}");
}

/// H130: studs PT M8 on a tube of 100 along x, a row of two round it, a quarter turn = 25 pi apart on its face: one stands on its
/// crown from z = 50 to 69.7, one on its side from y = 50 to 69.7, its middle at 59.85, its foot of 9 from z = -4.5 to 4.5. Both
/// are welded, the edge of each foot 4.5 from its middle. Set out as a row of three along the tube, 30 apart, the first stays.
#[test]
fn weld_on_studs_stand_on_a_tube_w979zzk() {
    let mut s = Session::default();
    let tube = json!({"base": [-100, 0, 0], "axis": "X", "radius": 50, "height": 200, "operation": "new", "body_name": "Tube"});
    run(&mut s, "solid.cylinder", tube);
    run(&mut s, "solid.cylinder", json!({"base": [-100, 0, 0], "axis": "X", "radius": 45, "height": 200, "operation": "cut"}));
    let round = json!({"row": {"count": 2, "pitch": 25.0 * std::f64::consts::PI, "along": [0, 1, 0]}});
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[0, 0, 50]], "layout": round}));
    assert!(same(&standing(&s, &made), &[[0.0, 0.0, 50.0, 69.7], [0.0, 59.85, -4.5, 4.5]]), "{:?}", standing(&s, &made));
    assert_eq!((s.doc.welds.len(), &made["left_out"]), (1, &json!([])), "{made}");
    let (now, _) = s.weld_to_edit(s.doc.welds[0].id).unwrap();
    let middles = [[0.0, 0.0, 50.0], [0.0, 50.0, 0.0]].map(cad_values::Vec3::from);
    let off = |p: [f64; 3]| middles.iter().map(|m| m.dist(p.into())).fold(f64::INFINITY, f64::min);
    assert!(all(&now.picks["ring"].iter().map(|p| off(p.edge.unwrap())).collect::<Vec<_>>(), 2, 4.5));
    let along = json!({"row": {"count": 3, "pitch": 30}});
    let now = run(&mut s, "weld.part.edit", json!({"component": made["component"], "layout": along}));
    let want: Vec<[f64; 4]> = [0.0, 30.0, 60.0].iter().map(|x| [*x, 0.0, 50.0, 69.7]).collect();
    assert!(same(&standing(&s, &made), &want), "{:?}", standing(&s, &made));
    assert_eq!((&now["weld"], &now["left_out"]), (&made["weld"], &json!([])));
}

/// H119 (w907): a plate in a frame that is placed twice, 200 apart along y, a stud clicked on each: each stands on its own placement,
/// 19.7 high, and the second frame moved 50 up takes its stud and the weld round it along, not the other.
#[test]
fn weld_on_studs_follow_their_plate_in_a_sub_assembly_w979zr() {
    let mut s = Session::default();
    let frame = run(&mut s, "component.create", json!({"name": "Frame"}));
    run(&mut s, "component.create", json!({"name": "Plate", "parent": frame["component"]}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 60, "height": 8, "corner": [-100, -30, -8], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": frame["occurrence"], "translate": [0, 200, 0]}))["occurrence"].clone();
    for occurrence in [&frame["occurrence"], &second] {
        run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": true}));
    }
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[20, 0, 0], [20, 200, 0]]}));
    let middles = [[20.0, 0.0], [20.0, 200.0]];
    assert!(same(&standing(&s, &made), &[[20.0, 0.0, 0.0, 19.7], [20.0, 200.0, 0.0, 19.7]]), "{:?}", standing(&s, &made));
    assert!(all(&reach(&s, &middles), 2, 4.5));
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [0, 0, 50], "move_grounded": true}));
    assert!(same(&standing(&s, &made), &[[20.0, 0.0, 0.0, 19.7], [20.0, 200.0, 50.0, 69.7]]), "{:?}", standing(&s, &made));
    assert!(all(&reach(&s, &middles), 2, 4.5));
}

/// L2 (w909): square nuts `af` wide, all looking the same way, 1.2 `af` apart: along their sides they stand clear, along their
/// diagonal each is only 0.85 `af` on both ways, so those two stand in each other: one pair of the two, and it is told.
#[test]
fn weld_on_nuts_that_meet_at_their_corners_are_told_w979q() {
    let mut s = plate();
    let k = super::kind("nut_square").unwrap();
    let af = super::dims(k, Some("M8"), &super::Dims::new(), None).unwrap()["af"];
    let (side, slant) = (1.2 * af, 1.2 * af * std::f64::consts::FRAC_1_SQRT_2);
    let at = json!([[-60, 0, 0], [-60.0 + side, 0, 0], [40, 0, 0], [40.0 + slant, slant, 0]]);
    let made = run(&mut s, "weld.part.place", json!({"kind": "nut_square", "size": "M8", "at": at}));
    let told = |made: &Value| -> Vec<Value> {
        let notes = made["notes"].as_array().unwrap().iter();
        notes.filter(|note| note.as_str().unwrap().contains("in each other")).cloned().collect()
    };
    assert_eq!(told(&made), [json!("Two of the parts stand in each other: set them farther apart.")]);
    let clear = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[0, -20, 0], [9.5, -20, 0]]}));
    assert!(told(&clear).is_empty(), "{clear}");
}

/// H119: a stud at [-40, 0] copied by hand to [-40, 20]: the copy is told to have no weld, and the part edited with nothing changed
/// welds both, in the same weld. Set out as a row of three, 20 apart, and as a single one again: the copy stays with its foot in the
/// weld, and only the parts of the row have joints.
#[test]
fn weld_on_a_copy_by_hand_is_told_welded_and_left_alone_w979zb() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-40, 0, 0]]}));
    let copy = run(&mut s, "occurrence.copy", json!({"component": made["component"], "translate": [0, 20, 0]}));
    assert!(copy["warning"].as_str().is_some_and(|told| told.contains("has no weld")), "{copy}");
    let again = run(&mut s, "weld.part.edit", json!({"component": made["component"]}));
    assert_eq!((&again["weld"], &again["left_out"]), (&made["weld"], &json!([])));
    assert!(all(&reach(&s, &[[-40.0, 0.0], [-40.0, 20.0]]), 2, 4.5));
    let row = json!({"row": {"count": 3, "pitch": 20, "along": [1, 0, 0]}});
    for (layout, middles) in
        [(row, vec![[-40.0, 0.0], [-40.0, 20.0], [-20.0, 0.0], [0.0, 0.0]]), (json!("single"), vec![[-40.0, 0.0], [-40.0, 20.0]])]
    {
        let now = run(&mut s, "weld.part.edit", json!({"component": made["component"], "layout": layout}));
        let want: Vec<[f64; 4]> = middles.iter().map(|[x, y]| [*x, *y, 0.0, 19.7]).collect();
        assert!(same(&standing(&s, &made), &want), "{layout}: {:?}", standing(&s, &made));
        assert_eq!(now["weld"], made["weld"]);
        assert!(all(&reach(&s, &middles), middles.len(), 4.5), "{layout}");
        assert_eq!(s.doc.assembly.joints.len(), middles.len() - 1, "{layout}");
    }
}

/// H130: a stud on a plate drawn from x = -100, clicked 20 from that end. The plate drawn from x = -60, 200 long as before, takes it to
/// -60 + 20 = -40; the plate 13 high instead of 8, its foot still at z = -8, to z = 13 - 8 = 5. The weld goes along, one undo a step.
#[test]
fn weld_on_a_stud_goes_with_its_plate_drawn_elsewhere_w979zzl() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "-100 mm", "unit": "mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "8 mm", "unit": "mm"}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 60, "height": "h", "corner": ["x", -30, -8], "operation": "new", "body_name": "Plate"}));
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-80, 0, 0]]}));
    let undo = s.undo.len();
    for (name, value, x, z) in [("x", "-60 mm", -40.0, 0.0), ("h", "13 mm", -40.0, 5.0)] {
        run(&mut s, "parameters.change", json!({"name": name, "expression": value}));
        assert!(same(&standing(&s, &made), &[[x, 0.0, z, z + 19.7]]), "{name}: {:?}", standing(&s, &made));
        assert!(all(&reach(&s, &[[x, 0.0]]), 1, 4.5), "{name}");
    }
    assert_eq!(s.undo.len(), undo + 2);
    run(&mut s, "edit.undo", json!({}));
    assert!(same(&standing(&s, &made), &[[-40.0, 0.0, 0.0, 19.7]]), "{:?}", standing(&s, &made));
}

/// H130, W89: a stud at a sketch's point, a row of two, 30 apart along y, from another, on a plate at z = 0. The points dragged 30 and
/// 20 along x take them along, the whole row too, with their welds; dragged once more they still do.
#[test]
fn weld_on_studs_go_with_their_sketch_point_w979zzm() {
    let mut s = plate();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [10, 5], "id": "one"}));
    run(&mut s, "sketch.point", json!({"point": [-60, -15], "id": "row"}));
    run(&mut s, "sketch.finish", json!({}));
    let place = |at: [f64; 3], layout: Value| json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [at], "layout": layout});
    let one = run(&mut s, "weld.part.place", place([10.0, 5.0, 0.0], json!("single")));
    let row = run(&mut s, "weld.part.place", place([-60.0, -15.0, 0.0], json!({"row": {"count": 2, "pitch": 30, "along": [0, 1, 0]}})));
    let up = |x: f64, y: f64| [x, y, 0.0, 19.7];
    for (from, to) in [([10, -60], [40, -40]), ([40, -40], [30, -50])] {
        run(&mut s, "sketch.edit", json!({"sketch": sketch}));
        run(&mut s, "sketch.drag", json!({"entity": "one", "from": [from[0], 5], "to": [to[0], 5]}));
        run(&mut s, "sketch.drag", json!({"entity": "row", "from": [from[1], -15], "to": [to[1], -15]}));
        run(&mut s, "sketch.finish", json!({}));
        let (x, r) = (f64::from(to[0]), f64::from(to[1]));
        assert!(same(&standing(&s, &one), &[up(x, 5.0)]), "{:?}", standing(&s, &one));
        assert!(same(&standing(&s, &row), &[up(r, -15.0), up(r, 15.0)]), "{:?}", standing(&s, &row));
        assert!(all(&reach(&s, &[[x, 5.0]]), 1, 4.5));
    }
}

/// Two studs M8, their feet 9 wide, at sketch points 40 apart. One point dragged to 8 from the other: Finish Sketch itself tells that the feet
/// overlap, once. Dragged back, it tells nothing.
#[test]
fn weld_on_studs_dragged_over_one_another_are_told_at_finish_sketch() {
    let mut s = plate();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [-20, 5], "id": "one"}));
    run(&mut s, "sketch.point", json!({"point": [20, 5], "id": "two"}));
    run(&mut s, "sketch.finish", json!({}));
    for x in [-20, 20] {
        run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[x, 5, 0]]}));
    }
    for (from, to, told) in [(-20, 12, 1), (12, -20, 0)] {
        run(&mut s, "sketch.edit", json!({"sketch": sketch}));
        run(&mut s, "sketch.drag", json!({"entity": "one", "from": [from, 5], "to": [to, 5]}));
        let done = run(&mut s, "sketch.finish", json!({}));
        assert_eq!(done["warning"].as_str().unwrap_or_default().matches("stands over").count(), told, "{done}");
    }
}

/// H130: a stud at [-60, 0] patterned to two, 80 apart along x, both welded. Set out as a circle of two, 20 wide, about [-60, 0]: they stand
/// at x = -50 and -70, the one the pattern copies among them, so its copy goes to x = 30 or 10, and all three are welded.
#[test]
fn weld_on_a_pattern_goes_with_the_stud_it_copies_w979zzl() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-60, 0, 0]]}));
    let comp = made["component"].as_u64().unwrap();
    let name = s.doc.components.iter().find(|c| c.id == comp).unwrap().name.clone();
    run(&mut s, "solid.pattern.rectangular", json!({"components": [name], "dir1": [1, 0, 0], "count1": 2, "spacing1": 80}));
    run(&mut s, "weld.part.edit", json!({"component": comp}));
    assert!(all(&reach(&s, &[[-60.0, 0.0], [20.0, 0.0]]), 2, 4.5));
    let circle = json!({"circle": {"count": 2, "diameter": 20}});
    let now = run(&mut s, "weld.part.edit", json!({"component": comp, "layout": circle}));
    let stands: Vec<f64> = standing(&s, &made).iter().map(|at| at[0]).collect();
    let near = |x: f64| stands.iter().any(|at| (at - x).abs() < 1e-6);
    assert!(stands.len() == 3 && near(-50.0) && near(-70.0) && (near(30.0) || near(10.0)), "{stands:?}");
    assert_eq!(now["left_out"], json!([]));
    assert!(all(&reach(&s, &stands.iter().map(|x| [*x, 0.0]).collect::<Vec<_>>()), 3, 4.5));
}

/// H119: two nuts M8 of DIN 929, 14 across flats, on holes of 11 at x = 20 and x = 60, each with a weld of its own. The first hole
/// moved to x = 46.4 takes its nut along, 13.6 from the other: 14 - 13.6 = 0.4 mm over it, told by the command that moved it and by the weld.
/// Moved back, no weld tells of it any more.
#[test]
fn weld_on_nuts_moved_over_one_another_are_told_w979zb() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "20 mm", "unit": "mm"}));
    run(&mut s, "solid.hole", json!({"position": ["x", "0", "0"], "diameter": 11}));
    run(&mut s, "solid.hole", json!({"position": ["60", "0", "0"], "diameter": 11}));
    for x in [25.5, 65.5] {
        run(&mut s, "weld.part.place", json!({"kind": "nut_hexagon", "size": "M8", "at": [[x, 0, 0]]}));
    }
    let told = |s: &Session| {
        let of = |id: u64| s.weld_notices(id).iter().flat_map(|told| told.iter()).filter_map(|n| n.text()).collect::<Vec<_>>();
        s.doc.welds.iter().flat_map(|w| of(w.id)).filter(|text| text.contains("stands over")).count()
    };
    assert_eq!((s.doc.welds.len(), told(&s)), (2, 0));
    let moved = run(&mut s, "parameters.change", json!({"name": "x", "expression": "46.4 mm"}));
    let warning = moved["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("their feet overlap by 0.40 mm") && warning.matches("stands over").count() == 1, "{moved}");
    assert!(told(&s) > 0);
    let back = run(&mut s, "parameters.change", json!({"name": "x", "expression": "20 mm"}));
    assert!(!back["warning"].as_str().unwrap_or_default().contains("stands over") && told(&s) == 0, "{back}");
}

/// A stud M3 on a plate with a bore of 6 across it, 2 mm under the click: `parts.insert` probes that far down and would
/// take the bore for its hole. The stud stands on the face: from z = 0 to 10 - 0.3 = 9.7.
#[test]
fn weld_on_a_small_stud_is_not_drawn_into_a_bore_w910() {
    let mut s = plate();
    // (the bore along y: its axis 2 + 3 = 5 under the top)
    run(&mut s, "solid.cylinder", json!({"base": [0, -30, -5], "axis": "Y", "radius": 3, "height": 60, "operation": "cut"}));
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M3", "length": 10, "at": [[0, 0, 0]]}));
    assert!(same(&standing(&s, &made), &[[0.0, 0.0, 0.0, 9.7]]), "{:?}", standing(&s, &made));
}
