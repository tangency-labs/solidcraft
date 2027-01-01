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

/// A nut M8 of DIN 929 (6.5 high, its pilot 0.9 of that) clicked on the rim of a hole of 11 at x = 20: it stands in the hole's
/// middle, from -0.9 to 5.6, by one joint. The hole moved to x = 40 takes the nut along: the joint is on the hole.
#[test]
fn weld_on_a_nut_follows_its_hole_w911b() {
    let mut s = plate();
    run(&mut s, "parameters.add", json!({"name": "x", "expression": "20 mm", "unit": "mm"}));
    run(&mut s, "solid.hole", json!({"position": ["x", "0", "0"], "diameter": 11}));
    let made = run(&mut s, "weld.part.place", json!({"kind": "nut_hexagon", "size": "M8", "at": [[25.5, 0, 0]]}));
    assert_eq!((made["joints"].as_array().map(Vec::len), made["left_out"].as_array().map(Vec::len)), (Some(1), Some(0)), "{made}");
    let at = |s: &Session| standing(s, &made);
    assert!(same(&at(&s), &[[20.0, 0.0, -0.9, 5.6]]), "{:?}", at(&s));
    run(&mut s, "parameters.change", json!({"name": "x", "expression": "40 mm"}));
    assert!(same(&at(&s), &[[40.0, 0.0, -0.9, 5.6]]), "{:?}", at(&s));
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

/// Weld nut M8 on an oval flange of 26 by 18, 10 high, in the middle of the plate: one weld, nothing left out, held by a straight side
/// of its foot, whose middle lies 9 out. 90 along the plate its round end would reach 13, past the plate's end 10 away: refused.
#[test]
fn weld_on_a_nut_with_an_oval_flange_is_welded_and_kept_off_the_edge() {
    let mut s = plate();
    let nut = |x: f64| json!({"kind": "nut_flange_oval", "size": "M8", "at": [[x, 0, 0]]});
    let made = run(&mut s, "weld.part.place", nut(0.0));
    assert_eq!((s.doc.welds.len(), &made["left_out"]), (1, &json!([])), "{made}");
    assert!(all(&reach(&s, &[[0.0, 0.0]]), 1, 9.0), "{:?}", reach(&s, &[[0.0, 0.0]]));
    let r = room(&s, &made);
    let (x, y) = (r[1] - r[0], r[3] - r[2]);
    let off = [x.max(y) - 26.0, x.min(y) - 18.0, r[4], r[5] - 10.0];
    assert!(off.iter().all(|d| d.abs() < 1e-5), "{r:?}");
    let undo = s.undo.len();
    let why = s.execute("weld.part.place", &nut(90.0)).unwrap_err().to_string();
    assert!(why.contains("edge of the face") && s.undo.len() == undo && s.doc.welds.len() == 1, "{why}");
}

/// Each in the middle of the plate, welded there: the arc welded ones with a fillet's sign all round and its leg, 0.15 x 25 = 3.75, 3 on the
/// bar of 8.
#[test]
fn weld_on_bosses_and_nuts_are_welded() {
    for (kind, size, leg) in [
        ("boss_blind", "M8 25x25", Some("3.75")),
        ("boss_thread", "M8 17x12", Some("3.0")),
        ("stud_weld_end", "M8", Some("3.0")),
        ("nut_barrel_round", "M8", None),
        ("nut_angle", "M8", None),
        ("nut_closed", "M8", None),
        ("nut_round_collar", "M8", None),
        ("stud_collar_plain", "8x30", None),
        ("earth_base", "M8x16", None),
    ] {
        let mut s = plate();
        let made = run(&mut s, "weld.part.place", json!({"kind": kind, "size": size, "at": [[0, 0, 0]]}));
        assert_eq!((s.doc.welds.len(), &made["left_out"]), (1, &json!([])), "{kind}: {made}");
        assert!(!s.weld_beads().is_empty(), "{kind}");
        let symbol = format!("{:?}", s.doc.welds[0].symbol);
        match leg {
            Some(leg) => {
                assert!(symbol.contains(&format!("Fillet, size: Some(Leg({leg}))")) && symbol.contains("all_round: true"), "{kind}: {symbol}")
            }
            None => assert!(!symbol.contains("Fillet"), "{kind}: {symbol}"),
        }
        assert_eq!(symbol.contains("Nominal"), matches!(kind, "stud_collar_plain" | "earth_base"), "{kind}: {symbol}");
    }
}

/// The thread is cut only when asked for: a stud, a screw, a flanged, a closed and a hexagon nut lose or gain material by it, keep their weld,
/// and have it cosmetic again when edited so. A size changed later keeps it cut.
#[test]
fn weld_on_a_thread_is_cut_only_when_asked_for() {
    // (with the plate, which stays as it is)
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for (kind, size) in
        [("stud_fd", "M8"), ("stud_pt", "M8"), ("earth_base", "M8x16"), ("nut_flanged", "M8"), ("nut_closed", "M8"), ("nut_square", "M8")]
    {
        let mut s = plate();
        let plain = run(&mut s, "weld.part.place", json!({"kind": kind, "size": size, "at": [[0, 0, 0]]}));
        let comp = plain["component"].as_u64().unwrap();
        assert_eq!(s.doc.parts[&comp].thread, None, "{kind}");
        let was = volume(&mut s);
        run(&mut s, "weld.part.edit", json!({"component": comp, "thread": "modeled"}));
        assert_eq!(s.doc.parts[&comp].thread.as_deref(), Some("modeled"), "{kind}");
        let cut = volume(&mut s);
        assert!((cut - was).abs() > 5.0, "{kind}: {was} mm3, cut {cut}");
        assert!(s.doc.welds.len() == 1 && !s.weld_beads().is_empty(), "{kind} lost its weld");
        run(&mut s, "weld.part.edit", json!({"component": comp, "thread": "cosmetic"}));
        assert!((volume(&mut s) - was).abs() < 1.0, "{kind}");
    }
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "thread": "modeled", "at": [[0, 0, 0]]}));
    let comp = made["component"].as_u64().unwrap();
    run(&mut s, "weld.part.edit", json!({"component": comp, "length": 25}));
    assert_eq!(s.doc.parts[&comp].thread.as_deref(), Some("modeled"));
}

/// What was added to a part with a cut thread, or to one of typed dimensions, is named before the part is built again. Its own
/// features are not taken for that.
#[test]
fn weld_on_a_change_names_only_what_was_added() {
    for (part, change) in [
        (json!({"kind": "nut_square", "size": "M8", "thread": "modeled", "at": [[0, 0, 0]]}), json!({"thread": "cosmetic"})),
        (json!({"kind": "stud_pt", "size": "M8", "thread": "modeled", "at": [[0, 0, 0]]}), json!({"thread": "cosmetic"})),
        (json!({"kind": "stud_pt", "size": "M8", "typed": {"d": 10.0, "pitch": 1.5}, "at": [[0, 0, 0]]}), json!({"length": 30})),
    ] {
        let mut s = plate();
        let comp = run(&mut s, "weld.part.place", part)["component"].as_u64().unwrap();
        let mut edit = change;
        edit["component"] = json!(comp);
        let mut drilled = s.scratch();
        run(&mut drilled, "component.activate", json!({"component": comp}));
        run(
            &mut drilled,
            "solid.cylinder",
            json!({"radius": 1, "height": 60, "base": [0, -30, 3], "axis": [0, 1, 0], "operation": "cut", "name": "WireHole"}),
        );
        let error = drilled.execute("weld.part.edit", &edit).unwrap_err().to_string();
        assert!(error.contains("added to it: `WireHole`."), "{error}");
        run(&mut s, "weld.part.edit", edit);
    }
}

/// Nuts of plate and a locking one, each on its hole: one weld of resistance spots, held by a straight side of the foot. The one projection
/// of a nut with one tab lies in that tab, for M8 halfway from the pilot, 4.6 out, to the far end, 25 - 7.14 = 17.86 out: 11.23 from the
/// hole, also where the hole takes the plate's middle (M10: (5.9 + 19.76) / 2 = 12.83).
#[test]
fn weld_on_nuts_of_plate_are_welded_on_their_holes() {
    for (kind, size, hole, spot) in [
        ("nut_tab_double", "M8", 9.6, None),
        ("nut_rect", "M12", 14.0, None),
        ("nut_hexagon_lock", "M8", 10.9, None),
        ("nut_tab_single", "M8", 9.6, Some(11.23)),
        ("nut_tab_single", "M10", 12.2, Some(12.83)),
    ] {
        let mut s = plate();
        run(&mut s, "solid.hole", json!({"position": [0, 0, 0], "diameter": hole}));
        let made = run(&mut s, "weld.part.place", json!({"kind": kind, "size": size, "at": [[hole / 2.0, 0, 0]]}));
        assert_eq!((s.doc.welds.len(), &made["left_out"]), (1, &json!([])), "{kind} {size}: {made}");
        assert!(format!("{:?}", s.doc.welds[0].symbol).contains("ResistanceSpot"), "{kind} {size}");
        let beads = s.weld_beads();
        assert_eq!(beads.len(), 1, "{kind} {size}");
        if let Some(out) = spot {
            let b = beads[0].body.exact_bounds().unwrap();
            let far = cad_geom::det::hypot((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0);
            assert!((far - out).abs() < 1e-3, "{kind} {size}: {far}, by hand {out}");
        }
    }
}

/// The groups in the order of the panel, each with a kind in it.
#[test]
fn weld_on_every_group_has_a_kind() {
    let mut s = Session::default();
    let library = run(&mut s, "weld.part.library", json!({}));
    assert_eq!(library["groups"], json!(["stud", "nut", "earthing", "pin"]));
    let kinds = library["kinds"].as_array().unwrap();
    for group in library["groups"].as_array().unwrap() {
        assert!(kinds.iter().any(|kind| kind["group"] == *group), "{group}");
    }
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

/// What the body of `made`'s part is made of.
fn made_of(s: &Session, made: &Value) -> String {
    let comp = made["component"].as_u64().unwrap();
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| s.doc.model_body_component(b) == comp).unwrap();
    s.doc.body_material(&body.name)
}

fn stud(kind: &str, more: Value) -> Value {
    let mut p = json!({"kind": kind, "size": "M8", "length": 20, "at": [[0, 0, 0]]});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

/// Each kind names its metals, the usual one first: drawn arc studs steel, tip ignition ones copper plated steel, and these alone come
/// in brass.
#[test]
fn weld_on_every_kind_names_its_metals() {
    let mut s = Session::default();
    let library = run(&mut s, "weld.part.library", json!({}));
    let of = |id: &str| library["kinds"].as_array().unwrap().iter().find(|k| k["id"] == id).unwrap()["materials"].clone();
    assert_eq!(of("stud_fd"), json!(["Steel", "Stainless Steel"]));
    assert_eq!(of("stud_ps"), json!(["Copper-plated Steel", "Steel", "Stainless Steel"]));
    assert_eq!(of("stud_pt"), json!(["Copper-plated Steel", "Steel", "Stainless Steel", "Aluminum", "Brass"]));
    assert_eq!(of("earth_tab"), json!(["Copper-plated Steel", "Stainless Steel", "Aluminum", "Brass", "Steel"]));
}

/// Left out, a stud PT is copper plated: the density of steel, 7.85, and the look of copper; one undo takes the part and that material
/// away. Oak and Glass, and brass on a drawn arc stud, are refused by both commands with what the kind comes in, and change nothing.
#[test]
fn weld_on_a_part_comes_in_its_metals_only() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", stud("stud_pt", json!({})));
    assert_eq!(made_of(&s, &made), "Copper-plated Steel");
    let look = |s: &Session, name: &str| s.doc.material_look(name).map(|look| look.color);
    assert_eq!((s.doc.material_density("Copper-plated Steel"), look(&s, "Copper-plated Steel")), (Some(7.85), look(&s, "Copper")));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.user_materials.is_empty() && s.doc.parts.is_empty());

    let made = run(&mut s, "weld.part.place", stud("stud_fd", json!({"material": "stainless steel"})));
    assert_eq!(made_of(&s, &made), "Stainless Steel");
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    for name in ["Oak", "Glass", "Brass"] {
        let place = s.execute("weld.part.place", &stud("stud_fd", json!({"material": name, "at": [[40, 0, 0]]})));
        let edit = s.execute("weld.part.edit", &json!({"component": made["component"], "material": name}));
        for why in [place.unwrap_err().to_string(), edit.unwrap_err().to_string()] {
            assert!(why.contains(&format!("not made of {name}")) && why.contains("Steel, Stainless Steel"), "{why}");
        }
    }
    assert!(*s.doc == *doc && s.undo.len() == undo);
}

/// A name the design does not know becomes a material as dense as the listed metal it is like, brass 8.5, and is told; the first metal,
/// steel 7.85, where none is said. The design's own metal is taken as it is, its wood is refused.
#[test]
fn weld_on_a_new_metal_weighs_as_the_listed_one() {
    let mut s = plate();
    let undo = s.undo.len();
    let made = run(&mut s, "weld.part.place", stud("stud_pt", json!({"material": "CuZn37", "material_like": "Brass"})));
    assert_eq!((made_of(&s, &made).as_str(), s.doc.material_density("CuZn37"), s.undo.len()), ("CuZn37", Some(8.5), undo + 1));
    assert!(made["notes"].to_string().contains("density and look of Brass"), "{made}");
    assert!(s.execute("weld.part.edit", &json!({"component": made["component"], "material": "X", "material_like": "Oak"})).is_err());
    let edit = |s: &mut Session, name: &str| s.execute("weld.part.edit", &json!({"component": made["component"], "material": name}));
    edit(&mut s, "S235").unwrap();
    assert_eq!((made_of(&s, &made).as_str(), s.doc.material_density("S235")), ("S235", Some(7.85)));

    run(&mut s, "material.create", json!({"name": "Monel", "density_g_cm3": 8.8}));
    assert!(!edit(&mut s, "Monel").unwrap()["notes"].to_string().contains("Monel"));
    assert_eq!((made_of(&s, &made).as_str(), s.doc.material_density("Monel")), ("Monel", Some(8.8)));
    let source = json!({"id": "a", "title": "A", "kind": "user_supplied", "license": null, "reference": null});
    let card = json!({"schema_version": 1, "designation": "Ash", "family": "wood", "sources": [source],
        "properties": [{"data": {"kind": "density", "kg_m3": 700.0}, "source_id": "a"}]});
    run(&mut s, "material.create", json!({"name": "Ash", "density_g_cm3": 0.7, "physical_card": card}));
    assert!(edit(&mut s, "Ash").unwrap_err().to_string().contains("not made of Ash"));
}

/// A stud saved in Oak, as the panel once let it: its length still changes, it stays Oak and is told so, also when Oak is sent along.
#[test]
fn weld_on_a_part_saved_in_oak_can_still_be_changed() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", stud("stud_pt", json!({})));
    let body = s.model.state().bodies.iter().find(|b| Some(s.doc.model_body_component(b)) == made["component"].as_u64()).unwrap().name.clone();
    run(&mut s, "material.assign", json!({"bodies": [body], "material": "Oak"}));
    for (length, more) in [(25, json!({})), (30, json!({"material": "Oak"}))] {
        let mut p = json!({"component": made["component"], "length": length});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let now = run(&mut s, "weld.part.edit", p);
        assert_eq!(made_of(&s, &made), "Oak");
        assert!(same(&standing(&s, &made), &[[0.0, 0.0, 0.0, f64::from(length) - 0.3]]), "{:?}", standing(&s, &made));
        assert!(now["notes"].to_string().contains("made of Oak"), "{now}");
    }
}

/// Placed without its symbol, in one step: the weld is there and its symbol is not. A new size leaves it so, `symbol: true` shows it, and
/// `false` takes it away again. Left out at first it shows.
#[test]
fn weld_on_a_part_is_welded_without_its_symbol() {
    let mut s = plate();
    let undo = s.undo.len();
    let made = run(&mut s, "weld.part.place", stud("stud_pt", json!({"symbol": false})));
    assert_eq!((s.doc.welds.len(), s.doc.welds[0].symbol_deleted, s.undo.len()), (1, true, undo + 1));
    let steps = [("size", json!("M6"), true), ("symbol", json!(true), false), ("size", json!("M8"), false), ("symbol", json!(false), true)];
    for (key, value, gone) in steps {
        run(&mut s, "weld.part.edit", json!({"component": made["component"], key: value}));
        assert_eq!((s.doc.welds.len(), s.doc.welds[0].symbol_deleted), (1, gone), "{key} {value}");
    }
    run(&mut s, "weld.part.place", stud("stud_pt", json!({"at": [[40, 0, 0]]})));
    assert!(!s.doc.welds[1].symbol_deleted);
}

/// The same stud in steel, 7.85, and in stainless steel, 8.0: two rows of one part number, each with its metal and its mass. The second
/// made steel by the ordinary command joins the first; made brass, 8.5, it has a row of its own again.
#[test]
fn weld_on_a_stud_in_two_metals_is_two_rows_of_the_bill() {
    let mut s = plate();
    run(&mut s, "weld.part.place", stud("stud_pt", json!({"material": "Steel"})));
    let second = run(&mut s, "weld.part.place", stud("stud_pt", json!({"material": "Stainless Steel", "at": [[40, 0, 0]]})));
    let comp = second["component"].as_u64().unwrap();
    let body = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == comp).unwrap().name.clone();
    let rows = |s: &mut Session| -> Vec<(String, u64, f64)> {
        let bill = run(s, "assembly.bom", json!({"mass": true}));
        let studs = bill["rows"].as_array().unwrap().iter().filter(|r| r["part_number"] == "ISO 13918 PT M8x20");
        studs.map(|r| (r["material"].as_str().unwrap().to_owned(), r["count"].as_u64().unwrap(), r["mass_g"].as_f64().unwrap())).collect()
    };
    let two = |found: &[(String, u64, f64)], metal: &str, density: f64| {
        let [steel, other] = found else { panic!("two rows: {found:?}") };
        assert_eq!((steel.0.as_str(), steel.1, other.0.as_str(), other.1), ("Steel", 1, metal, 1));
        assert!(steel.2 > 0.0 && (other.2 / steel.2 - density / 7.85).abs() < 1e-3, "{found:?}");
    };
    two(&rows(&mut s), "Stainless Steel", 8.0);
    run(&mut s, "material.assign", json!({"bodies": [&body], "material": "Steel"}));
    let one = rows(&mut s);
    assert!(one.len() == 1 && (one[0].0.as_str(), one[0].1) == ("Steel", 2), "{one:?}");
    run(&mut s, "material.assign", json!({"bodies": [&body], "material": "Brass"}));
    two(&rows(&mut s), "Brass", 8.5);
}

/// The box round the one placement of `made`'s part, as [low x, high x, low y, high y, low z, high z].
fn room(s: &Session, made: &Value) -> [f64; 6] {
    let comp = made["component"].as_u64().unwrap();
    let own = s.model.state();
    let names = s.placed_document().body_frames_with_source(&own);
    let name = names.iter().find(|(_, _, owner, ..)| *owner == comp).unwrap().0.clone();
    let b = s.world_state().unwrap().body(&name).unwrap().body.exact_bounds().unwrap();
    [b.min.x, b.max.x, b.min.y, b.max.y, b.min.z, b.max.z]
}

/// Each earth tab is placed with its weld: 8 wide, as high as its size says over its disc of 0.3, and as long: 9.3; 10.1; 8.4 + 1.3 x 0.707107 + 10.540916 x
/// 0.707107 = 16.772793 for the leaning one, 27.845584 for the double leaning one. The symbol says no diameter.
#[test]
fn weld_on_each_earth_tab_is_welded_and_has_no_diameter() {
    for (kind, long, high) in
        [("earth_tab", 9.3, 11.3), ("earth_tab_double", 10.1, 11.3), ("earth_tab_135", 16.772_793, 8.4), ("earth_tab_double_135", 27.845_584, 9.05)]
    {
        let mut s = plate();
        let made = run(&mut s, "weld.part.place", json!({"kind": kind, "size": "6.3", "at": [[0, 0, 0]]}));
        assert_eq!((s.doc.welds.len(), &made["left_out"]), (1, &json!([])), "{kind}: {made}");
        let r = room(&s, &made);
        let off = [r[1] - r[0] - long, r[3] - r[2] - 8.0, r[4], r[5] - high - 0.3];
        assert!(off.iter().all(|d| d.abs() < 1e-5), "{kind}: {r:?}");
        let symbol = format!("{:?}", s.doc.welds[0].symbol);
        assert!(symbol.starts_with("Some") && !symbol.contains("Nominal"), "{kind}: {symbol}");
    }
}

/// A tab typed before it had a bend, a corner cut and a place to weld at, with the eight sizes it then had: it takes the listed ones for
/// those, opens, and can be made higher.
#[test]
fn weld_on_a_tab_of_eight_typed_sizes_still_edits() {
    let mut s = plate();
    let typed = json!({"t": 0.8, "foot_w": 8, "foot_l": 9.3, "height": 11.3, "tab_w": 6.3, "tab_l": 8, "hole": 1.65, "hole_at": 4});
    let made = run(&mut s, "weld.part.place", json!({"kind": "earth_tab", "typed": typed, "at": [[0, 0, 0]]}));
    let mut higher = typed.clone();
    higher["height"] = json!(14);
    let now = run(&mut s, "weld.part.edit", json!({"component": made["component"], "typed": higher}));
    assert_eq!((&now["weld"], &now["left_out"]), (&made["weld"], &json!([])));
    assert!((room(&s, &made)[5] - 14.3).abs() < 1e-6);
}

/// The see-through part lies where the part then stands, the same way round: a tab, which is not even, on the top of a plate, on one
/// turned 30 degrees, and on the upright side of a block.
#[test]
fn weld_on_the_see_through_tab_is_turned_as_the_placed_one() {
    use crate::cmd::weld_on::outline::{WeldPartAsked, weld_part_ghosts};
    let asked = WeldPartAsked { kind: "earth_tab".into(), size: Some("6.3".into()), ..Default::default() };
    for (tilt, at) in [(0, [0.0, 0.0, 0.0]), (30, [0.0, 0.0, 0.0]), (0, [100.0, 0.0, -30.0]), (0, [0.0, 30.0, -30.0])] {
        let mut s = Session::default();
        let block = json!({"length": 200, "width": 60, "height": 60, "corner": [-100, -30, -60], "operation": "new", "body_name": "Plate"});
        run(&mut s, "solid.box", block);
        if tilt > 0 {
            run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 1, 0], "angle": tilt, "origin": [0, 0, 0]}));
        }
        let world = s.world_state().unwrap();
        let point = cad_values::Vec3::from(at);
        let (_, face) = world.body("Plate").unwrap().body.nearest_face(point).unwrap();
        let ghosts = weld_part_ghosts(&world, &asked, ("Plate", face), point, &[]).unwrap();
        let points: Vec<cad_values::Vec3> = ghosts.parts[0].pieces.iter().flatten().copied().collect();
        let least = |of: fn(&cad_values::Vec3) -> f64| points.iter().map(of).fold(f64::INFINITY, f64::min);
        let most = |of: fn(&cad_values::Vec3) -> f64| points.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
        let seen = [least(|p| p.x), most(|p| p.x), least(|p| p.y), most(|p| p.y), least(|p| p.z), most(|p| p.z)];
        let made = run(&mut s, "weld.part.place", json!({"kind": "earth_tab", "size": "6.3", "at": [at]}));
        let stands = room(&s, &made);
        // (the bend is drawn in flat pieces)
        assert!(seen.iter().zip(stands).all(|(a, b)| (a - b).abs() < 0.05), "{tilt} {at:?}: {seen:?} {stands:?}");
    }
}

/// A stud on the plate's underside, right under one on its top: neither is held by the other's weld, and each stands on its own side.
#[test]
fn weld_on_a_stud_stands_right_under_another() {
    let mut s = plate();
    let stud = |z: i32| json!({"kind": "stud_pt", "size": "M6", "length": 20, "at": [[10, 0, z]]});
    let above = run(&mut s, "weld.part.place", stud(0));
    let below = run(&mut s, "weld.part.place", stud(-8));
    assert!(same(&standing(&s, &above), &[[10.0, 0.0, 0.0, 19.7]]), "{:?}", standing(&s, &above));
    assert!(same(&standing(&s, &below), &[[10.0, 0.0, -27.7, -8.0]]), "{:?}", standing(&s, &below));
    assert_eq!(s.doc.welds.len(), 2);
}

/// Three studs of a row, 20 apart. The middle one made 30 long is a part of its own with weld W2, without a symbol as the old weld is set:
/// 30 - 0.3 = 29.7 high. The others stand as they did, in the old weld. In the old size it shares the row of the bill. One undo brings all
/// three back.
#[test]
fn weld_on_one_of_three_studs_is_changed_on_its_own() {
    let mut s = plate();
    let row = json!({"row": {"count": 3, "pitch": 20, "along": [1, 0, 0]}});
    let made =
        run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-20, 0, 0]], "layout": row, "symbol": false}));
    let undo = s.undo.len();
    let own = run(&mut s, "weld.part.edit", json!({"component": made["component"], "occurrences": [made["occurrences"][1]], "length": 30}));
    assert_ne!(own["component"], made["component"]);
    assert!(same(&standing(&s, &own), &[[0.0, 0.0, 0.0, 29.7]]), "{:?}", standing(&s, &own));
    assert!(same(&standing(&s, &made), &[[-20.0, 0.0, 0.0, 19.7], [20.0, 0.0, 0.0, 19.7]]), "{:?}", standing(&s, &made));
    assert_eq!((s.doc.welds.len(), &own["number"], s.undo.len()), (2, &json!("W2"), undo + 1));
    assert!(s.doc.welds[0].id == made["weld"].as_u64().unwrap() && s.doc.welds.iter().all(|w| w.symbol_deleted));
    assert!(all(&reach(&s, &[[-20.0, 0.0], [20.0, 0.0]]), 2, 4.5), "the old weld holds the two");
    assert_eq!(s.doc.assembly.joints.len(), 3);
    let left = &s.doc.weld_parts[&made["component"].as_u64().unwrap()];
    assert!(left.layout.is_none() && left.at.len() == 2);
    let part = &s.doc.parts[&own["component"].as_u64().unwrap()];
    assert_eq!((part.size.as_str(), part.length), ("M8", Some(30.0)));
    run(&mut s, "edit.undo", json!({}));
    let three = [-20.0, 0.0, 20.0].map(|x| [x, 0.0, 0.0, 19.7]);
    assert!(same(&standing(&s, &made), &three) && s.doc.welds.len() == 1 && s.doc.weld_parts.len() == 1, "{:?}", standing(&s, &made));

    let own = run(&mut s, "weld.part.edit", json!({"component": made["component"], "occurrences": [made["occurrences"][0]]}));
    assert_ne!(own["component"], made["component"]);
    let bill = run(&mut s, "assembly.bom", json!({}));
    let studs: Vec<&Value> = bill["rows"].as_array().unwrap().iter().filter(|r| r["part_number"] == "ISO 13918 PT M8x20").collect();
    assert!(studs.len() == 1 && studs[0]["count"] == 3, "{bill}");
}

/// All placements named, or the last one there is, is the part itself. A placement of another part, or none, is refused and changes
/// nothing.
#[test]
fn weld_on_all_placements_named_are_the_part_itself() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-20, 0, 0], [20, 0, 0]]}));
    let other = run(&mut s, "weld.part.place", stud("stud_pt", json!({"at": [[60, 0, 0]]})));
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    for wrong in [json!([other["occurrences"][0]]), json!([made["occurrences"][0], 999_999]), json!([])] {
        let p = json!({"component": made["component"], "occurrences": wrong, "length": 30});
        assert!(s.execute("weld.part.edit", &p).is_err(), "{wrong}");
        assert!(*s.doc == *doc && s.undo.len() == undo, "{wrong}");
    }
    let both = run(&mut s, "weld.part.edit", json!({"component": made["component"], "occurrences": made["occurrences"], "length": 30}));
    assert_eq!((&both["component"], &both["weld"], s.doc.welds.len()), (&made["component"], &made["weld"], 2));
    let last = run(&mut s, "weld.part.edit", json!({"component": other["component"], "occurrences": other["occurrences"], "length": 30}));
    assert_eq!((&last["component"], s.doc.welds.len()), (&other["component"], 2));
}

/// Three studs clicked in one go: in the history one sketch, hidden, then one folder named after the part with its features and its three
/// joints. The size changed, the folder keeps its id and holds the new features; one stud made another size gets a folder of its own; one
/// the user has ungrouped stays so.
#[test]
fn weld_on_parts_are_one_step_of_the_history() {
    let mut s = plate();
    let place = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-40, 0, 0], [0, 5, 0], [50, 0, 0]], "sketch": true});
    let made = run(&mut s, "weld.part.place", place);
    let comp = made["component"].as_u64().unwrap();
    let own = |s: &Session, comp: u64| s.doc.features.iter().filter(|f| f.component == comp).map(|f| f.id).collect::<Vec<_>>();
    let at = |s: &Session, id: u64| s.doc.features.iter().position(|f| f.id == id).unwrap();
    let sketch = s.doc.features.iter().find(|f| f.name.starts_with("Weld-on Parts")).unwrap().id;
    assert!(s.visibility.hidden_sketches.contains(&sketch) && at(&s, sketch) + 1 == at(&s, own(&s, comp)[0]));
    let joints: Vec<u64> = s.doc.assembly.joints.iter().map(|j| j.id).collect();
    assert!(joints.len() == 3 && joints.iter().all(|id| s.visibility.hidden_joints.contains(id)), "{:?}", s.visibility.hidden_joints);
    let folder = s.doc.timeline_groups[0].clone();
    let name = |s: &Session, comp: u64| s.doc.components.iter().find(|c| c.id == comp).unwrap().name.clone();
    assert_eq!((s.doc.timeline_groups.len(), &folder.features, folder.joints.len(), &folder.name), (1, &own(&s, comp), 3, &name(&s, comp)));

    run(&mut s, "weld.part.edit", json!({"component": comp, "size": "M6"}));
    let now = &s.doc.timeline_groups;
    assert_eq!((now.len(), now[0].id, &now[0].features, now[0].joints.len()), (1, folder.id, &own(&s, comp), 3));
    assert_eq!(now[0].name, name(&s, comp));

    let one = run(&mut s, "weld.part.edit", json!({"component": comp, "occurrences": [made["occurrences"][1]], "size": "M8"}));
    let new = one["component"].as_u64().unwrap();
    let joints = |s: &Session, comp: u64| s.doc.timeline_groups.iter().find(|g| g.features == own(s, comp)).map(|g| g.joints.len());
    assert_eq!((joints(&s, comp), joints(&s, new), s.doc.timeline_groups.len()), (Some(2), Some(1), 2));

    let id = s.doc.timeline_groups.iter().find(|g| g.features == own(&s, new)).unwrap().id;
    run(&mut s, "timeline.ungroup", json!({"group": id}));
    run(&mut s, "weld.part.edit", json!({"component": new, "size": "M5"}));
    assert_eq!((joints(&s, new), s.doc.timeline_groups.len()), (None, 1));
}

/// Three studs 40 and 50 apart make no even row: their one symbol counts them in its tail. In an even row it has n (e) and no count there.
/// One alone has neither.
#[test]
fn weld_on_several_parts_are_counted_in_their_symbol() {
    let tail = |at: Value| {
        let mut s = plate();
        let made = run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": at}));
        let weld = s.doc.welds.iter().find(|w| Some(w.id) == made["weld"].as_u64()).unwrap();
        let notices = s.weld_notices(weld.id);
        let told: &[_] = notices.as_deref().map_or(&[], |told| told);
        let symbol = weld.settings.symbol_as_built(weld.symbol.as_ref(), told, 1.0).unwrap();
        (symbol.tail.unwrap(), symbol.arrow_side.unwrap().intermittent.is_some())
    };
    let (text, row) = tail(json!([[-40, 0, 0], [0, 0, 0], [50, 0, 0]]));
    assert!(text.contains("3\u{d7} M8x20 ISO 13918 PT") && !row, "{text}");
    let (text, row) = tail(json!([[-40, 0, 0], [0, 0, 0], [40, 0, 0]]));
    assert!(!text.contains('\u{d7}') && row, "{text}");
    assert!(!tail(json!([[0, 0, 0]])).0.contains('\u{d7}'));
}

/// The arrow of a weld-on nut's symbol lands on the nut's own foot, within its reach of 14.25 from its middle, not on the plate beside it.
#[test]
fn weld_on_the_symbol_points_at_the_part() {
    let mut s = plate();
    run(&mut s, "weld.part.place", json!({"kind": "nut_tab_double", "size": "M6", "at": [[0, 0, 0]]}));
    let world = s.world_state().unwrap();
    let parts: Vec<_> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let settings = &s.doc.welds[0].settings;
    let tie = solidcraft_doc::weld_symbol_place::weld_tie(settings, &parts).unwrap().unwrap();
    assert_eq!(Some(tie.run[0]), settings.picks["ring"][0].edge);
    assert!(cad_geom::det::hypot(tie.run[0][0], tie.run[0][1]) < 14.25 + 1e-6, "{:?}", tie.run);
}

/// An insulation pin and a collar stud are welded without a ceramic ring or with one, as asked; a changed one follows.
#[test]
fn weld_on_a_pin_is_welded_with_or_without_the_ring() {
    let mut s = plate();
    let made = run(&mut s, "weld.part.place", json!({"kind": "pin_insulation", "size": "3", "length": 25, "at": [[0, 0, 0]]}));
    assert_eq!(s.doc.welds[0].settings.process.as_deref(), Some("784"));
    run(&mut s, "weld.part.edit", json!({"component": made["component"], "process": "783"}));
    assert_eq!(s.doc.welds[0].settings.process.as_deref(), Some("783"));
}

/// The point of an insulation pin is drawn clean, near the origin and 13 m from it: a cone 1.5 wide and 2.1 high, so its normal leans out with
/// 2.1 across to 1.5 up. Each triangle of it faces that way, and so do the normals it is shaded by, but at the tip itself.
#[test]
fn weld_on_a_pins_point_is_meshed_clean() {
    for [x, y] in [[0.0, 0.0], [1882.55, -13447.6]] {
        let mut s = Session::default();
        let plate = json!({"length": 60, "width": 60, "height": 3, "corner": [x - 30.0, y - 30.0, 37], "operation": "new", "body_name": "Plate"});
        run(&mut s, "solid.box", plate);
        let made = run(&mut s, "weld.part.place", json!({"kind": "pin_insulation", "size": "3", "length": 25, "at": [[x, y, 40]]}));
        let comp = made["component"].as_u64().unwrap();
        let world = s.world_state().unwrap();
        let mesh = world.bodies.iter().find(|b| s.doc.model_body_component(b) == comp).unwrap().mesh();
        let long = cad_geom::det::hypot(2.1, 1.5);
        let (mut seen, mut wrong) = (0, Vec::new());
        for t in &mesh.triangles {
            let p = t.map(|k| mesh.positions[k as usize]);
            if p.iter().any(|p| p.z < 62.9 - 1e-6) {
                continue;
            }
            seen += 1;
            let leans = |n: [f64; 3], at: [f64; 2]| {
                let r = cad_geom::det::hypot(at[0], at[1]);
                (2.1 * (n[0] * at[0] + n[1] * at[1]) / r + 1.5 * n[2]) / long
            };
            let [u, v] = [1, 2].map(|k| [p[k].x - p[0].x, p[k].y - p[0].y, p[k].z - p[0].z]);
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let size = cad_geom::vector::length(n);
            let middle = [(p[0].x + p[1].x + p[2].x) / 3.0 - x, (p[0].y + p[1].y + p[2].y) / 3.0 - y];
            let faces = leans(n.map(|c| c / size), middle);
            let shaded = t.iter().zip(&p).filter(|(_, p)| p.z < 65.0 - 1e-3).map(|(k, p)| {
                let n = mesh.normals[*k as usize];
                leans([n.x, n.y, n.z], [p.x - x, p.y - y])
            });
            let shaded = shaded.fold(1.0, f64::min);
            // (not finite: a triangle without an area)
            if !(faces > 0.95 && shaded > 0.99) {
                wrong.push((p, faces, shaded));
            }
        }
        assert!(seen > 8 && wrong.is_empty(), "at {x}, {y}: {} of {seen} wrong: {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    }
}
