//! `surface.edit_face`: control points of one spline face moved and kept as an offset field.
//! The field is made at the face's own degrees and knots, so the edited net is the old net with
//! each moved point displaced exactly: every expectation here is that sum, read off the nets.

use super::*;
use crate::Session;
use serde_json::json;

fn run(s: &mut Session, c: &str, p: Value) -> Value {
    s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("surface.edit_face", &p) {
        Ok(r) => panic!("surface.edit_face {p} was not refused: {r}"),
        Err(e) => e.to_string(),
    }
}

/// A control-point cubic through (0,0), (10,10), (20,-10), (30,0) in a sketch on `plane`.
fn cubic(s: &mut Session, plane: &str, name: &str) -> Value {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    let r = run(s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}));
    run(s, "sketch.finish", json!({}));
    r["curves"][0].clone()
}

/// The panel: the cubic at z = 0, 10 and 20 lofted into one open sheet, `Panel`, whose net has
/// a point inside it each way (four points along the cubic, three sections across).
fn panel(s: &mut Session) {
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}));
    run(s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    let a = cubic(s, "XY", "S0");
    let b = cubic(s, "Mid", "S1");
    let c = cubic(s, "Upper", "S2");
    run(
        s,
        "surface.loft",
        json!({"sections": [{"sketch": "S0", "curves": [a]}, {"sketch": "S1", "curves": [b]}, {"sketch": "S2", "curves": [c]}], "body_name": "Panel"}),
    );
}

/// A point on the panel: where the cubic starts, on the lowest section.
const ON_PANEL: [f64; 3] = [0.0, 0.0, 0.0];

/// The panel's net: its counts and its points, row i holding u index i, read with the loft's
/// sections along v. The body a feature makes can come back with its face's u and v the other
/// way round (the kernel's body is rebuilt from its record), so a net read with the sections
/// along u is turned over: the net is the same points either way.
fn net(s: &mut Session) -> ((usize, usize), Vec<Vec<[f64; 3]>>) {
    let r = run(s, "model.control_net", json!({"body": "Panel", "face": {"index": 0}}));
    let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(r["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {r}"));
    // the sections lie at z = 0, 10 and 20: along v, the first column is all at z = 0
    let along_v = rows.iter().all(|row| row.first().is_some_and(|p| p[2].abs() < 1e-9));
    let rows = if along_v {
        rows
    } else {
        let cols = rows.first().map_or(0, Vec::len);
        (0..cols).map(|j| rows.iter().map(|row| row[j]).collect()).collect()
    };
    ((rows.len(), rows.first().map_or(0, Vec::len)), rows)
}

fn moved(by: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    [p[0] + by[0], p[1] + by[1], p[2] + by[2]]
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// An inner point moved: the edited net is the old one with that point displaced and every other
/// point (each side's row with it) where it was, one face as before, and undo takes it back.
#[test]
fn an_inner_point_moves_by_exactly_its_move_and_the_sides_stay() {
    let mut s = Session::default();
    panel(&mut s);
    let (counts, before) = net(&mut s);
    assert!(counts.0 >= 3 && counts.1 >= 3, "a point inside the net each way: {counts:?}");
    let by = [0.0, 4.0, 3.0];
    let r = run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": by}]}));
    assert_eq!(r["body"], json!("Panel"), "{r}");
    // the field is the face's own net, read the face's way round
    let field = (r["count"]["u"].as_u64(), r["count"]["v"].as_u64());
    let (a, b) = (u64::try_from(counts.0).unwrap_or(0), u64::try_from(counts.1).unwrap_or(0));
    assert!(field == (Some(a), Some(b)) || field == (Some(b), Some(a)), "{r}");
    assert!((r["largest_move_mm"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() <= 1e-12, "|(0, 4, 3)| = 5: {r}");
    let (after_counts, after) = net(&mut s);
    assert_eq!(after_counts, counts, "the same net");
    for (i, row) in before.iter().enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let want = if (i, j) == (1, 1) { moved(by, p) } else { p };
            assert!(near(after[i][j], want), "point ({i}, {j}): {:?}, want {want:?}", after[i][j]);
        }
    }
    assert_eq!(s.world_state().unwrap().body("Panel").unwrap().body.face_count(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(net(&mut s).1, before, "undo takes the edit back");
}

/// The edit is live: the top section moved up after the edit, the panel is lofted again and the
/// same displacement is added to the new net, as it is to the panel built that way from the start.
#[test]
fn the_edit_follows_its_face_through_an_upstream_change() {
    let by = [0.0, -6.0, 0.0];
    let mut plain = Session::default();
    panel(&mut plain);
    run(&mut plain, "timeline.edit", json!({"feature": "Upper", "set": {"plane.distance": "35"}}));
    let (counts, base) = net(&mut plain);

    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": by}]}));
    run(&mut s, "timeline.edit", json!({"feature": "Upper", "set": {"plane.distance": "35"}}));
    let (now_counts, now) = net(&mut s);
    assert_eq!(now_counts, counts);
    for (i, row) in base.iter().enumerate() {
        for (j, &p) in row.iter().enumerate() {
            let want = if (i, j) == (1, 1) { moved(by, p) } else { p };
            assert!(near(now[i][j], want), "point ({i}, {j}) after the change: {:?}, want {want:?}", now[i][j]);
        }
    }
}

/// The panel's world net, read off the placed body (in a component, in the world's frame).
fn world_net(s: &Session) -> Vec<[f64; 3]> {
    let world = s.world_state().unwrap();
    let panel = world.bodies.iter().find(|b| b.name == "Panel").expect("the panel");
    crate::kernel::nets::face_net(&panel.body, 0, usize::MAX).unwrap().points
}

/// The panel and its Edit Face moved into a component turned a quarter turn about X keep their
/// place in the world: the edited net is where it was, so the edit's displacements turned with
/// the frame (moved unturned, (0, 4, 3) would be added along the component's own axes).
#[test]
fn an_edit_moved_into_a_turned_component_keeps_its_shape() {
    let mut s = Session::default();
    panel(&mut s);
    run(&mut s, "surface.edit_face", json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
    let before = world_net(&s);
    let features: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let part = run(&mut s, "component.create", json!({"name": "Part", "activate": false}))["component"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(part).map(|o| o.id).unwrap();
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": placed, "translate": [0, 50, 0], "axis": [1, 0, 0], "angle": "90 deg", "capture": true, "move_grounded": true}),
    );
    run(&mut s, "component.move_features", json!({"features": features, "component": part}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "every feature still builds");
    let after = world_net(&s);
    assert_eq!(after.len(), before.len());
    for (k, (a, b)) in after.iter().zip(&before).enumerate() {
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9), "net point {k}: {a:?}, was {b:?}");
    }
}

/// Two placements of the panel, the copy 10 mm lower: both have a face through (0, 0, 5). Named,
/// the copy is the one picked, so the edit is made at the copy's point in the panel's own frame
/// (0, 0, 15), never at the first placement's (0, 0, 5).
#[test]
fn a_named_occurrence_keeps_the_pick_where_another_occurrence_coincides() {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "Part"}))["occurrence"].as_u64().unwrap();
    panel(&mut s);
    run(&mut s, "component.activate", json!({"component": 0}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [0, 0, -10]}))["occurrence"].as_u64().unwrap();
    let copy = s.occurrence_placement(&[second]).unwrap().bodies[0].world.clone();
    run(&mut s, "surface.edit_face", json!({"face": [0, 0, 5], "body": copy, "moves": [{"at": [1, 1], "by": [0.0, 4.0, 3.0]}]}));
    let pick = s.doc.features.iter().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::EditFace { face, .. } => Some(face.0),
        _ => None,
    });
    let pick = pick.expect("the Edit Face");
    assert!(pick.x.abs() < 1e-9 && pick.y.abs() < 1e-9 && (pick.z - 15.0).abs() < 1e-9, "picked on the copy: {pick:?}");
}

/// An analytic face is refused in its own words (not supported yet); so are a point a lock holds, a
/// point past the net, moves that move nothing, and hostile parameters. Nothing is changed.
#[test]
fn analytic_faces_locked_points_and_hostile_moves_are_refused() {
    let mut boxed = Session::default();
    run(&mut boxed, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}));
    let plane = refused(&mut boxed, json!({"face": [5, 5, 10], "moves": [{"at": [0, 0], "by": [0, 0, 1]}]}));
    assert!(plane.contains("not_spline") && plane.contains("plane"), "{plane}");

    let mut s = Session::default();
    panel(&mut s);
    let (_, before) = net(&mut s);
    let held = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"v_min": "g1", "u_min": "g1"}}));
    assert!(held.contains("lock"), "{held}");
    let past = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [40, 1], "by": [0, 1, 0]}]}));
    assert!(past.contains("outside the net"), "{past}");
    let still = refused(&mut s, json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 0, 0]}]}));
    assert!(still.contains("move nothing"), "{still}");
    for p in [
        json!({"face": ON_PANEL}),
        json!({"face": ON_PANEL, "moves": []}),
        json!({"face": ON_PANEL, "moves": [{"at": [1], "by": [0, 1, 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, "x", 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [-1, 1], "by": [0, 1, 0]}]}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"w_min": "g0"}}),
        json!({"face": ON_PANEL, "moves": [{"at": [1, 1], "by": [0, 1, 0]}], "locks": {"u_min": "g3"}}),
        json!({"face": "top", "moves": [{"at": [1, 1], "by": [0, 1, 0]}]}),
        json!({"moves": [{"at": [1, 1], "by": [0, 1, 0]}]}),
    ] {
        let _ = refused(&mut s, p);
    }
    assert_eq!(net(&mut s).1, before, "nothing changed");
}
