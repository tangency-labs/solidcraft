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

/// Bars `A` at y = 0 and `B` at y = 100, and one join of a block to each, 800 and 1200 mm³, that
/// touches its bar along one edge. `Lift` moves the block of `A` up by 50.
fn two_bars_joined_at_once(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for (p0, p1) in [([20, 10], [28, 20]), ([20, 110], [28, 125])] {
        run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "join", "targets": ["A", "B"], "name": "Blocks"}));
    run(s, "solid.move", json!({"bodies": ["A (1)"], "translate": [0, 0, 50], "name": "Lift"}));
}

fn bar_at(s: &mut Session, name: &str, y: i32) {
    run(s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, y, 0], "operation": "new", "body_name": name, "name": name}));
}

/// The bodies of volume `volume`, each with its centroid.
fn of_volume(s: &Session, volume: f64) -> Vec<[f64; 3]> {
    shown(s).into_iter().filter(|(_, v, _)| (v - volume).abs() < 1e-5).map(|(_, _, p)| p.map(|x| (x * 1e6).round() / 1e6)).collect()
}

/// A join with two targets, one of them copied with it: each name goes to the piece of the same target,
/// whichever bar was made first.
#[test]
fn a_pasted_joins_pieces_are_named_after_their_own_targets() {
    for order in [["A", "B"], ["B", "A"]] {
        let mut s = Session::default();
        for name in order {
            bar_at(&mut s, name, if name == "A" { 0 } else { 100 });
        }
        two_bars_joined_at_once(&mut s);
        let before = shown(&s);
        assert_eq!((of_volume(&s, 800.0), of_volume(&s, 1200.0)), (vec![[24.0, 15.0, 55.0]], vec![[24.0, 117.5, 5.0]]), "{order:?}");
        run(&mut s, "timeline.copy", json!({"features": ["A", "S", "Blocks", "Lift"]}));
        run(&mut s, "timeline.paste", json!({}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{order:?}: {errors:?}");
        let bodies = shown(&s);
        assert_eq!(
            (of_volume(&s, 800.0), of_volume(&s, 1200.0)),
            (vec![[24.0, 15.0, 55.0]; 2], vec![[24.0, 117.5, 5.0]; 2]),
            "{order:?}: {bodies:?}"
        );
        assert!(before.iter().all(|body| bodies.contains(body)), "{order:?}: {bodies:?} without {before:?}");
    }
}

/// The same for a component that made one bar and was given the other: the bar from outside is an
/// import in the copy, made before the other. Into another design too.
#[test]
fn a_component_is_copied_with_a_join_of_two_bodies_made_in_another_order() {
    for outside in ["A", "B"] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
        let inside = if outside == "A" { "B" } else { "A" };
        bar_at(&mut s, inside, if inside == "A" { 0 } else { 100 });
        run(&mut s, "component.activate", json!({"component": 0}));
        bar_at(&mut s, outside, if outside == "A" { 0 } else { 100 });
        run(&mut s, "component.move_bodies", json!({"bodies": [outside], "component": "Part"}));
        run(&mut s, "component.activate", json!({"component": "Part"}));
        two_bars_joined_at_once(&mut s);
        run(&mut s, "component.activate", json!({"component": 0}));
        let occurrence = s.doc.occurrence_of(part).unwrap().id;
        let copy = crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap();
        let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Session::default() };
        run(&mut target, "component.paste_from_design", json!({}));
        assert_eq!((of_volume(&target, 800.0), of_volume(&target, 1200.0)), (vec![[24.0, 15.0, 55.0]], vec![[24.0, 117.5, 5.0]]), "{outside}");
        paste_new(&mut s, part, 200.0);
        let (small, large) = (vec![[24.0, 15.0, 55.0], [24.0, 215.0, 55.0]], vec![[24.0, 117.5, 5.0], [24.0, 317.5, 5.0]]);
        assert_eq!((of_volume(&s, 800.0), of_volume(&s, 1200.0)), (small, large), "{outside}");
    }
}

/// Pasted with the history rolled back to before an earlier copy, or before a join whose piece was
/// renamed: the new piece takes none of their names, and each keeps its own features.
#[test]
fn a_piece_pasted_before_a_later_join_leaves_that_joins_piece_its_name() {
    for renamed in [false, true] {
        let mut s = Session::default();
        bar_and_block(&mut s, false);
        bar_and_block(&mut s, true);
        run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, 50], "name": "Lift"}));
        run(&mut s, "timeline.copy", json!({"features": ["Bar", "Block", "Lift"]}));
        if renamed {
            run(
                &mut s,
                "solid.box",
                json!({"length": 20, "width": 10, "height": 10, "corner": [0, 90, 0], "operation": "new", "body_name": "Other"}),
            );
            let block = json!({"length": 8, "width": 10, "height": 10, "corner": [20, 100, 0], "operation": "join", "targets": ["Other"]});
            run(&mut s, "solid.box", block);
            run(&mut s, "body.rename", json!({"body": "Other (1)", "name": "Body1 (1)(2)"}));
            run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)(2)"], "translate": [0, 0, 50]}));
        } else {
            run(&mut s, "timeline.paste", json!({"translate": [0, 90, 0]}));
        }
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        run(&mut s, "timeline.paste", json!({"translate": [0, 180, 0]}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "renamed {renamed}: {errors:?}");
        let mut blocks = of_volume(&s, 800.0);
        blocks.sort_by(|a, b| a[1].total_cmp(&b[1]));
        assert_eq!(blocks, [[24.0, 15.0, 55.0], [24.0, 105.0, 55.0], [24.0, 195.0, 55.0]], "renamed {renamed}: {:?}", shown(&s));
        // Nor does a copied body.
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "component.copy_bodies", json!({"bodies": ["Body1 (1)"]}))["bodies"], json!(["Body1 (1)(3)"]));
    }
}

/// Copied, then deleted, then pasted: the piece is found by the name it was copied with.
#[test]
fn a_join_is_pasted_with_its_piece_once_the_original_is_deleted() {
    let mut s = Session::default();
    bar_and_block(&mut s, false);
    bar_and_block(&mut s, true);
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, 50], "name": "Lift"}));
    run(&mut s, "timeline.copy", json!({"features": ["Bar", "Block", "Lift"]}));
    for feature in ["Lift", "Block", "Bar"] {
        run(&mut s, "timeline.delete", json!({"feature": feature}));
    }
    run(&mut s, "timeline.paste", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().find_map(|r| r.error.clone()));
    assert_eq!((of_volume(&s, 2000.0), of_volume(&s, 800.0)), (vec![[10.0, 5.0, 5.0]], vec![[24.0, 15.0, 55.0]]));
}

/// A pasted revolve gets its axis back beside its sketch only once the paste is evaluated (#36963), and has
/// its pieces only then: they are named after their targets after that. Two rolls about Y, 402 and 503 mm³,
/// each touch a bar along a line; one bar is copied with them, 5 mm up. The paste is one undo step.
#[test]
fn a_pasted_revolves_pieces_are_named_once_its_axis_is_in_place() {
    use std::f64::consts::PI;
    for order in [["A", "B"], ["B", "A"]] {
        let mut s = Session::default();
        for name in order {
            let corner = [4, if name == "A" { 0 } else { 20 }, -20];
            let bar = json!({"length": 20, "width": 10, "height": 40, "corner": corner, "operation": "new", "body_name": name, "name": name});
            run(&mut s, "solid.box", bar);
        }
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        for (p0, p1) in [([0, 0], [4, 8]), ([0, 20], [4, 30])] {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Y", "operation": "join", "targets": ["A", "B"], "name": "Rolls"}));
        run(&mut s, "solid.move", json!({"bodies": ["A (1)"], "translate": [0, 0, 50], "name": "Lift"}));
        let (before, features) = (shown(&s), s.doc.features.clone());

        run(&mut s, "timeline.copy", json!({"features": ["A", "S", "Rolls", "Lift"]}));
        run(&mut s, "timeline.paste", json!({"translate": [0, 0, 5]}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{order:?}: {errors:?}");
        let bodies = shown(&s);
        assert!(before.iter().all(|body| bodies.contains(body)), "{order:?}: {bodies:?} without {before:?}");
        for (length, y, z) in [(8.0, 4.0, [50.0, 55.0]), (10.0, 25.0, [0.0, 5.0])] {
            let mut rolls: Vec<[f64; 3]> =
                bodies.iter().filter(|(_, v, _)| (v - 16.0 * PI * length).abs() < 1e-3).map(|(_, _, centroid)| *centroid).collect();
            rolls.sort_by(|a, b| a[2].total_cmp(&b[2]));
            let there = rolls.len() == 2 && rolls.iter().zip(z).all(|(at, z)| at.iter().zip([0.0, y, z]).all(|(a, b)| (a - b).abs() < 1e-5));
            assert!(there, "{order:?}, rolls {length} long: {rolls:?} in {bodies:?}");
        }

        run(&mut s, "edit.undo", json!({}));
        assert!(shown(&s) == before && s.doc.features == features, "{order:?}: undone in one step, {:?}", shown(&s));
    }
}
