use super::*;

/// The design of `cut-round-press-pull-0.70.0.sc` up to its Press Pull: a parameter `T` of
/// 2.001, a 69.058 x 53.94 x 8.838 box, its top split by a closed spline, and the inner face
/// pulled up by `T`.
fn pressed(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "T", "expression": "2.001 mm"}));
    run(s, "solid.box", json!({"corner": [0, -26.97, 0], "length": 69.058, "width": 53.94, "height": 8.838, "body_name": "B"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "K"}));
    let points = json!([[48.306, 0.0], [34.529, 12.2659], [20.5984, 0.0], [34.529, -10.9206]]);
    run(s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.split_face", json!({"faces": [[34.529, -25.6215, 8.838]], "body": "B", "sketch": "K"}));
    run(s, "solid.press_pull", json!({"face": [34.529, 0, 8.838], "distance": "T", "body": "B"}));
}

/// SolidCraft 0.70.0 saved `cut-round-press-pull-0.70.0.sc` from the design above with a 0.4
/// round on the pulled face's four top edges, one for each span of the spline. A split saved
/// then cuts span by span still, so the round finds its edges when `T` changes. The pulled part
/// is a prism of the split face's area `A` on the box, and the round goes up with its top, so a
/// change of `T` from 2.001 to 2.6 adds `A` x 0.599. `A` is taken from the design built here
/// before its round: (volume - box) / 2.001.
#[test]
fn a_round_on_a_spline_cut_saved_by_0_70_0_follows_its_parameter() {
    let mut fresh = Session::default();
    pressed(&mut fresh);
    let area = (volume(&mut fresh) - 69.058 * 53.94 * 8.838) / 2.001;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-round-press-pull-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "2.6 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let now = volume(&mut s);
    assert!(rel(now, saved + area * 0.599) < 1e-6, "{saved} {area} {now}");
}
