use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;

/// The volume of the design's one body.
#[track_caller]
fn volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// The fixture `name` opened and settled: shown and kept with the volume `saved`, and what is said.
#[track_caller]
fn opened_as_saved(name: &str, saved: f64) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    (s, said)
}

/// #40078: `chamfer-wider-than-its-end-round-0.72.0.sc`, saved by the 0.72.0 release CLI, is a bar
/// with square walls and an end that leans 30 degrees, its top edge rounded by 1, and a chamfer of 0.8
/// at 60 degrees along the side, wider than that round. 0.72.0 made the chamfer a fifth of its size
/// along the whole side. It cannot be built round the arc at its size, so it is refused now: the
/// design opens as saved, and the note says that the step cannot be rebuilt and the body is kept.
#[test]
fn a_chamfer_0_72_0_made_too_small_beside_a_narrow_round_opens_as_saved() {
    let (_, said) = opened_as_saved("chamfer-wider-than-its-end-round-0.72.0.sc", 17_754.737_534_098_59);
    assert!(said.contains("can't be rebuilt in this version") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(!said.contains("that fits"), "no size is searched for: {said}");
}

/// #40078's bar, 16 by 8 with a spline top, its end leaning so that it is `x` further out at one
/// side of the bar than at its middle, and the end's top edge, picked at `pick`, rounded by `radius`.
#[track_caller]
fn bar_with_a_round_end(x: f64, pick: [f64; 3], radius: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-140, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S0"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[-8, 8], [-3.686, 8], [5.271, 8], [8, 7.5]], "degree": 2}));
    run(&mut s, "sketch.line", json!({"points": [[8, 7.5], [8, 0], [-8, 0], [-8, 8]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 280, "operation": "new", "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "E"}));
    run(&mut s, "sketch.line", json!({"points": [[x, -30], [500, -30], [500, 30], [-x, 30], [x, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "E", "distance": 40, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [pick], "radius": radius}));
    s
}

/// #40078: the same chamfer asked for now, by two distances, by an angle and by one distance, is
/// refused without a size that fits: none was searched for, as each size tried beside the round takes
/// long. The bar is left as it was. The same chamfer on the bar's other side edge, which ends at a
/// corner without a round, still names the largest that fits where it is too large.
#[test]
fn a_chamfer_wider_than_its_end_round_is_refused_without_a_search() {
    let mut s = bar_with_a_round_end(17.320_508_075_688_77, [2.104_369_562_412_537, -3.644_875, 8.0], 1.0);
    let before = volume(&mut s);
    for size in [json!({"distance": 1.2, "distance2": 1.4}), json!({"distance": 0.8, "angle": "60 deg"}), json!({"distance": 1.4})] {
        let mut asked = size.clone();
        asked["edges"] = json!([[-100, -8, 8]]);
        let why = s.execute("solid.chamfer", &asked).unwrap_err().to_string();
        assert!(!why.contains("that fits"), "{size}: {why}");
        assert!(why.contains("SolidCraft can't build a chamfer of this size here") || why.contains("allow, at the edge"), "{size}: {why}");
        assert!(rel(volume(&mut s), before) < 1e-12, "{size}: the bar is as it was");
    }
    let why = s.execute("solid.chamfer", &json!({"edges": [[-100, -8, 0]], "distance": 40})).unwrap_err().to_string();
    assert!(why.contains("that fits"), "{why}");
}

/// #40078: beside a round of 2.18 on an end that leans 27 degrees the kernel fails on the chamfer
/// without calling it too large. The refusal says so in plain words, not with the kernel's status.
#[test]
fn a_chamfer_that_fails_beside_its_end_round_says_so_plainly() {
    let mut s = bar_with_a_round_end(15.252_801_458_285_406, [1.853_151_823_842_267_3, -3.644_875, 8.0], 2.18);
    let asked = json!({"edges": [[-100, -8, 8]], "distance": 1.183, "angle": "63.6 deg"});
    let why = s.execute("solid.chamfer", &asked).unwrap_err().to_string();
    assert!(why.contains("can't build a chamfer of this size here, beside the round its edge runs on into"), "{why}");
    assert!(!why.contains("status"), "{why}");
}

/// #40078: `chamfer-into-a-round-on-an-arched-bar-0.72.0.sc`, saved by the 0.72.0 release CLI: a bar
/// 16 wide with sides 8 high and a top that is an arc through 9.831936 over its middle, an end that
/// leans 13.4 degrees with a round of 3, and a chamfer of 0.4 along the top and 0.2 down the side,
/// which 0.72.0 made another size. The design opens as saved, and Undo shows it at its size.
///
/// Over 10 of the bar, away from its ends, the section is `16 * 8` and the piece under the arc,
/// `r^2 (2 f - sin 2 f) / 2` with `r = (64 + s^2) / 2 s`, `s = 1.831936` and `sin f = 8 / r`. The
/// chamfer takes the triangle of its two setbacks, which meet at `90 + f - d` degrees with
/// `sin d = 0.4 / 2 r`, and the piece between the chord 0.4 and the arc, `r^2 (2 d - sin 2 d) / 2`:
/// 0.036491 mm2. It is held to that within a fiftieth, as the wedge is read at the chamfer's feet.
#[test]
fn a_chamfer_0_72_0_made_another_size_on_an_arched_bar_gets_its_size() {
    let (mut s, said) = opened_as_saved("chamfer-into-a-round-on-an-arched-bar-0.72.0.sc", 20_647.751_632_011_586);
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let slab = json!({"corner": [-105, -20, -20], "length": 10, "width": 40, "height": 60, "operation": "intersect", "targets": ["B"]});
    run(&mut s, "solid.box", slab);
    let rise = 9.831_936_207_386_782_f64 - 8.0;
    let r = (64.0 + rise * rise) / (2.0 * rise);
    let (f, d) = ((8.0 / r).det_asin(), (0.2 / r).det_asin());
    let under = |a: f64| r * r / 2.0 * (2.0 * a - (2.0 * a).det_sin());
    let taken = 16.0 * 8.0 + under(f) - volume(&mut s) / 10.0;
    let want = 0.4 * 0.2 / 2.0 * (f - d).det_cos() + under(d);
    assert!(taken < want * 1.0001 && taken > want * 0.98, "{taken} against {want}");
}

/// A bar 16 wide with sides 8 high and an arched top, 9.496 at its middle (an arc of radius 22.1), its
/// end turned `turn` degrees about the vertical through (0, 0), with a round of 2 on its top edge.
fn arched_bar(turn: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [-140, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "S0"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [8, 8], "end": [-8, 8], "through": [0, 9.496]}));
    run(&mut s, "sketch.line", json!({"points": [[-8, 8], [-8, 0], [8, 0], [8, 8]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S0", "distance": 280, "operation": "new", "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "E"}));
    let x = 30.0 * turn.to_radians().det_tan();
    run(&mut s, "sketch.line", json!({"points": [[-x, -30], [500, -30], [500, 30], [x, 30], [-x, -30]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "E", "distance": 40, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 9.496]], "radius": 2}));
    s
}

/// #40078: a thin chamfer beside an arched top, 1 along it and 0.1 or 0.2 down the side, would come
/// out 22% or 11% under its size all along the bar. It is refused, and the refusal says so; 1 by 0.5
/// on the same bar is built. So too where the end is turned so that its corner is within a tenth of
/// a degree of the angle between the top and the side (111.18 degrees), where the chain's one offset
/// was tried next: 1 by 0.2 came out 14% over its size there, with no message.
#[test]
fn a_thin_chamfer_beside_an_arched_top_is_refused_as_smaller_than_asked() {
    for (turn, thin, under) in [(0.0, 0.1, "21."), (21.21, 0.2, "10."), (21.21, 0.1, "21.")] {
        let mut s = arched_bar(turn);
        let before = volume(&mut s);
        let thin = json!({"edges": [[-100, -8, 8]], "distance": 1, "distance2": thin});
        let why = s.execute("solid.chamfer", &thin).unwrap_err().to_string();
        let says = format!("the chamfer comes out smaller than asked here, by {under}");
        assert!(why.contains(&says), "{turn}, {thin}: {why}");
        assert!(!why.contains("too large") && !why.contains("larger"), "{why}");
        assert!(rel(volume(&mut s), before) < 1e-12, "the bar is as it was");
        run(&mut s, "solid.chamfer", json!({"edges": [[-100, -8, 8]], "distance": 1, "distance2": 0.5}));
        assert!(volume(&mut s) < before);
    }
}
