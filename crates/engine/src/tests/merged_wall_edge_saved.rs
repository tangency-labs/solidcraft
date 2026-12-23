use super::*;

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect()
}

/// The slotted ring as `saved_by` saved it, computed again by this build: its volume and faces.
fn rebuilt(saved_by: &str) -> (f64, u64) {
    let file = format!("src/tests/fixtures/slotted-ring-slab-fillet-{saved_by}.sc");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(errors(&s), Vec::<String>::new(), "saved by {saved_by}");
    let faces = run(&mut s, "inspect.measure", json!({}))["total"]["faces"].as_u64().unwrap();
    (volume(&mut s), faces)
}

/// #37119: a ring (radii 40 and 35) of two joined extrudes, slotted through one side, with a slab
/// joined on top, and a round of 1 on the slot's four upright edges, each picked below and above
/// the slab's joint. 0.18.2 named the outer wall after the second extrude or the slab
/// (`F4:side:a1`, `F8:side:a5`); it is named after the first now, and the round failed on open
/// with "no longer exists as it was picked".
///
/// 0.70.0 saved the same ring with today's names. Both build the same part: the ring's 8 faces and
/// 4 rounds.
#[test]
fn a_round_beside_a_wall_that_took_an_earlier_name_is_found_in_a_0_18_2_design() {
    let (new, new_faces) = rebuilt("0.70.0");
    let (old, old_faces) = rebuilt("0.18.2");
    assert_eq!((new_faces, old_faces), (12, 12));
    assert!((old - new).abs() < 1e-6 * new, "{old} against {new}");
}

/// A disc of radius 40, 25 high, of two joined extrudes (its wall is `F2:side:c1`, once
/// `F4:side:c1` too), cut off at x = 10 from y = `from` up, with a round on the edge at
/// (10, sqrt(40^2 - 10^2)). Then the round's edge is stored as an old build named it.
fn cut_disc_with_an_old_name(from: f64) -> (Session, f64) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 40}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": 1, "distance": 5, "operation": "new"}));
    run(&mut s, "solid.extrude", json!({"face": [0, 0, 5], "distance": 20, "operation": "join"}));
    let cut = json!({"corner": [10, from, -1], "length": 40, "width": 60.0 - from, "height": 40, "operation": "cut", "name": "Cut"});
    run(&mut s, "solid.box", cut);
    run(&mut s, "solid.fillet", json!({"edges": [[10, 1500f64.sqrt(), 12.5]], "radius": 1}));
    s.refresh();
    assert_eq!(errors(&s), Vec::<String>::new());
    let picked = volume(&mut s);
    let round = std::sync::Arc::make_mut(&mut s.doc).features.last_mut().unwrap();
    assert!(round.edge_names[0].starts_with("F2:side:c1|F5:-x"), "{:?}", round.edge_names);
    round.edge_names = vec!["F4:side:c1|F5:-x".into()];
    s.refresh();
    (s, picked)
}

/// The old name finds the edge when it is the only one between the wall and the cut, and only
/// where it was picked. Cut right across, the disc has two such edges: the name says nothing about
/// which one it was, so the round asks for it again and never lands on one of them.
#[test]
fn an_old_wall_name_finds_the_one_edge_it_can_mean_and_no_other() {
    let lost = "the reference `F4:side:c1|F5:-x` no longer exists as it was picked; reselect it";
    let (mut one, picked) = cut_disc_with_an_old_name(0.0);
    assert_eq!(errors(&one), Vec::<String>::new());
    let found = volume(&mut one);
    assert!((found - picked).abs() < 1e-9 * picked, "{found} against {picked}");
    run(&mut one, "timeline.edit", json!({"feature": "Cut", "set": {"corner": [15, 0, -1]}}));
    one.refresh();
    let moved = errors(&one);
    assert!(moved.len() == 1 && moved[0].contains(lost), "the edge moved off the pick: {moved:?}");

    let (two, _) = cut_disc_with_an_old_name(-60.0);
    let refused = errors(&two);
    assert!(refused.len() == 1 && refused[0].contains(lost), "two edges fit: {refused:?}");
}
