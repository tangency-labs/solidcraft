//! A join leaves the pieces that touch only along an edge as bodies of their own. A piece counts as
//! made by the feature that made the body it was split off, but the join makes it: a copy of the join
//! makes and names the copy's own piece, and what is done to the piece is done to that one.

use super::*;

/// A bar 20 x 10 x 10 mm, and a block 8 x 10 x 10 joined to it that touches it along one edge.
fn bar_and_block(s: &mut Session, block: bool) {
    if !block {
        run(s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Body1", "name": "Bar"}));
        return;
    }
    let block = json!({"length": 8, "width": 10, "height": 10, "corner": [20, 10, 0], "operation": "join", "targets": ["Body1"], "name": "Block"});
    run(s, "solid.box", block);
}

/// A slot 1 mm wide along x through `block` alone: 8 x 7 x 10 and 8 x 2 x 10 are left of it.
fn slot(s: &mut Session, block: &str) {
    let slot = json!({"length": 400, "width": 1, "height": 30, "corner": [-5, 12, -10], "operation": "cut", "targets": [block], "name": "Slot"});
    run(s, "solid.box", slot);
}

const PIECES: [f64; 3] = [160.0, 560.0, 2000.0];

/// Each body's name, volume and centroid as the design shows it.
fn shown(s: &Session) -> Vec<(String, f64, [f64; 3])> {
    let world = s.world_state().unwrap();
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        (b.name.clone(), m.volume, [m.centroid.x, m.centroid.y, m.centroid.z])
    };
    world.bodies.iter().map(of).collect()
}

/// The design holds the pieces `want` and then, piece by piece, a copy of them moved by each of `moves`.
fn check(s: &Session, want: &[f64], moves: &[[f64; 3]], what: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results.iter().find_map(|r| r.error.clone()));
    let bodies = shown(s);
    assert_eq!(bodies.len(), want.len() * (moves.len() + 1), "{what}: {bodies:?}");
    let (original, copies) = bodies.split_at(want.len());
    let mut volumes: Vec<f64> = original.iter().map(|(_, v, _)| *v).collect();
    volumes.sort_by(f64::total_cmp);
    assert!(volumes.iter().zip(want).all(|(v, w)| (v - w).abs() < 1e-5), "{what}: the original has {volumes:?}, not {want:?}");
    for (copy, by) in copies.chunks(want.len()).zip(moves) {
        let same = copy
            .iter()
            .zip(original)
            .all(|((_, v, p), (_, w, q))| (v - w).abs() < 1e-5 * w.max(1.0) && (0..3).all(|k| (p[k] - q[k] - by[k]).abs() < 1e-5));
        assert!(same, "{what}: the copy has {copy:?}, the original {original:?}");
    }
}

/// The design with component `Part`, which joins the block, called `block` and slotted, to a bar it
/// made or was given.
fn component(from_outside: bool, block: &str) -> (Session, u64) {
    let mut s = Session::default();
    if from_outside {
        bar_and_block(&mut s, false);
    }
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    if from_outside {
        run(&mut s, "component.move_bodies", json!({"bodies": ["Body1"], "component": "Part"}));
        run(&mut s, "component.activate", json!({"component": "Part"}));
    } else {
        bar_and_block(&mut s, false);
    }
    bar_and_block(&mut s, true);
    if block != "Body1 (1)" {
        run(&mut s, "body.rename", json!({"body": "Body1 (1)", "name": block}));
    }
    slot(&mut s, block);
    run(&mut s, "component.activate", json!({"component": 0}));
    (s, part)
}

fn paste_new(s: &mut Session, part: u64, y: f64) -> u64 {
    run(s, "component.paste_new", json!({"component": part, "translate": [0, y, 0]}))["component"].as_u64().unwrap()
}

/// Paste New, twice, and a copy of the copy; reopened too.
#[test]
fn a_component_is_copied_with_a_piece_its_join_left_apart() {
    for from_outside in [false, true] {
        let what = format!("from outside: {from_outside}");
        let (mut s, part) = component(from_outside, "Body1 (1)");
        let first = paste_new(&mut s, part, -90.0);
        paste_new(&mut s, part, -180.0);
        paste_new(&mut s, first, -180.0);
        check(&s, &PIECES, &[[0.0, -90.0, 0.0], [0.0, -180.0, 0.0], [0.0, -270.0, 0.0]], &what);
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert_eq!(shown(&reopened).iter().map(|b| &b.0).collect::<Vec<_>>(), shown(&s).iter().map(|b| &b.0).collect::<Vec<_>>(), "{what}");
    }
}

/// Into another design the pieces keep their names, a renamed one too.
#[test]
fn a_piece_a_join_left_apart_keeps_its_name_in_another_design() {
    for from_outside in [false, true] {
        let (s, part) = component(from_outside, "Stopper");
        let occurrence = s.doc.occurrence_of(part).unwrap().id;
        let copy = crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap();
        let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Session::default() };
        run(&mut target, "component.paste_from_design", json!({}));
        assert_eq!(shown(&target).iter().map(|b| &b.0).collect::<Vec<_>>(), shown(&s).iter().map(|b| &b.0).collect::<Vec<_>>());
        run(&mut target, "component.paste_from_design", json!({}));
        check(&target, &PIECES, &[[0.0; 3]], &format!("from outside: {from_outside}"));
    }
}

/// Copy and Paste Features, twice, and a copy of the copy: a cut or a move of the block is one of the
/// copied block, and the original block stays as it was.
#[test]
fn a_feature_on_a_piece_a_join_left_apart_is_pasted_onto_the_copied_piece() {
    for lift in [false, true] {
        let mut s = Session::default();
        bar_and_block(&mut s, false);
        bar_and_block(&mut s, true);
        if lift {
            run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, 50], "name": "Lift"}));
        } else {
            slot(&mut s, "Body1 (1)");
        }
        let before = shown(&s);
        let all: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        run(&mut s, "timeline.copy", json!({"features": all}));
        let pasted = run(&mut s, "timeline.paste", json!({"translate": [0, 90, 0]}));
        let copy: Vec<&str> = pasted["pasted"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
        run(&mut s, "timeline.paste", json!({"translate": [0, 180, 0]}));
        run(&mut s, "timeline.copy", json!({"features": copy}));
        run(&mut s, "timeline.paste", json!({"translate": [0, 180, 0]}));
        let want: &[f64] = if lift { &[800.0, 2000.0] } else { &PIECES };
        check(&s, want, &[[0.0, 90.0, 0.0], [0.0, 180.0, 0.0], [0.0, 270.0, 0.0]], &format!("lift: {lift}"));
        assert_eq!(shown(&s)[..want.len()], before, "lift: {lift}");
    }
}

/// A wheel whose spokes, patterned, touch its hub only along lines, copied with its component.
#[test]
fn a_component_is_copied_with_a_wheel_and_the_hub_its_joins_left_apart() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    spoked_wheel(&mut s, 4);
    run(&mut s, "component.activate", json!({"component": 0}));
    let mut want: Vec<f64> = shown(&s).iter().map(|b| b.1).collect();
    want.sort_by(f64::total_cmp);
    let first = paste_new(&mut s, part, 40.0);
    paste_new(&mut s, first, 40.0);
    check(&s, &want, &[[0.0, 40.0, 0.0], [0.0, 80.0, 0.0]], "wheel");
}

/// SolidCraft 0.72.0 saved `join-touching-piece-cut-0.72.0.sc`: `Part` with the bar, the block and
/// the slot.
#[test]
fn a_component_saved_by_0_72_0_is_copied_with_a_piece_its_join_left_apart() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-touching-piece-cut-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let before = s.doc.clone();
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && s.doc.features == before.features, "{said}");
    run(&mut s, "component.activate", json!({"component": 0}));
    let part = s.doc.components.iter().find(|c| c.name == "Part").unwrap().id;
    paste_new(&mut s, part, 90.0);
    check(&s, &PIECES, &[[0.0, 90.0, 0.0]], "saved by 0.72.0");
}
