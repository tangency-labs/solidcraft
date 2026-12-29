//! #43469: a 40 x 30 x 5 mm plate with a rib 2 mm wide and 5 mm high on it, the rib's top edge on one
//! side rounded by 6 mm and then its foot on the other side. At some lengths SolidCraft 0.76.0 built
//! the second round too large, with a ledge beside the rib's top edge and no message.
use super::*;
use solidcraft_derive::json;

/// What the rounded top leaves of the rib's section, and what the round at its foot adds, by hand. The
/// top round ends on the rib's far top edge, and the foot's round rests on that edge.
fn sections() -> (f64, f64) {
    let (r, w, h) = (6.0_f64, 2.0_f64, 5.0_f64);
    let over = (r * r - (r - w) * (r - w)).sqrt();
    let under_the_arc = 0.5 * (r * r * ((r - w) / r).det_acos() - (r - w) * over);
    let out = (r * r - (r - h) * (r - h)).sqrt();
    let turn = PI / 2.0 - ((r - h) / r).det_asin();
    (w * (h - over) + under_the_arc, 0.5 * out * (r + h) - 0.5 * r * r * turn)
}

#[test]
fn the_foot_of_a_rounded_rib_gets_the_same_round_at_every_length() {
    let (rib, foot) = sections();
    for length in [10.0, 15.0, 16.0, 30.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 5, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, 10, 5], "length": length, "width": 2, "height": 5, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[length / 2.0, 10, 10]], "radius": 6}));
        let before = volume(&mut s);
        assert!((before - 6000.0 - length * rib).abs() < 1e-6, "{length} long, the top: {before}");
        run(&mut s, "solid.fillet", json!({"edges": [[length / 2.0, 12, 5]], "radius": 6}));
        let added = volume(&mut s) - before;
        assert!((added - length * foot).abs() < 1e-6, "{length} long: {added}, want {}", length * foot);
    }
}

/// The part 15 mm long, its length the parameter `L`, saved by 0.76.0. It is shown as saved, and the
/// recheck says that the body came out differently. Undo shows the rebuild.
#[test]
fn a_foot_round_0_76_0_built_too_large_says_so_when_opened_and_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-foot-of-a-rounded-rib-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!((volume(&mut s) - 6_224.226_955).abs() < 1e-3, "as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let (rib, foot) = sections();
    for (length, text) in [(15.0, None), (16.0, Some("16 mm")), (30.0, Some("30 mm"))] {
        if let Some(text) = text {
            run(&mut s, "parameters.change", json!({"name": "L", "expression": text}));
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{length} long: {:?}", s.model.results);
        let (got, want) = (volume(&mut s), 6000.0 + length * (rib + foot));
        assert!((got - want).abs() < 1e-3, "{length} long: {got}, want {want}");
    }
}

/// An L-shaped rib and a frame, each with its outer top edges and its inner feet in one Fillet: the
/// top rounds roll past the far top edges, and the feet's rounds rest on the lower edges they leave.
/// 0.76.0 refused most of these, changing with the part's place and the order of the picks. The
/// volumes are integrals over the two sections by hand, with their mitres.
#[test]
fn ribs_that_turn_corners_are_rounded_wherever_they_stand_and_in_any_order_of_the_picks() {
    let (h, r) = (9.135716878101274, 8.50810507390517);
    let picks = [
        [8.15004961434516, -0.24283362559302013, h],
        [-2.306421111028907, 14.609640675692528, h],
        [8.15004961434516, 1.535063793889465, 0.0],
        [-0.5285236915464218, 14.609640675692528, 0.0],
    ];
    for (dx, dy, first) in [(0.0, 0.0, 0), (0.0, 0.0, 3), (0.01, 0.0, 0), (0.0, 0.01, 0), (-0.37, 0.21, 0), (5.5, -7.25, 0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-60, -60, -20], "length": 120, "width": 120, "height": 20, "operation": "new", "body_name": "P"}));
        run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        let ([x, y], [xi, yi], [xe, ye]) = (
            [-2.306421111028907 + dx, -0.24283362559302013 + dy],
            [-0.5285236915464218 + dx, 1.535063793889465 + dy],
            [16.828622920236743 + dx, 27.684217557495593 + dy],
        );
        run(&mut s, "sketch.line", json!({"points": [[x, y], [xe, y], [xe, yi], [xi, yi], [xi, ye], [x, ye]], "closed": true}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": h, "operation": "join", "targets": ["P"]}));
        let before = volume(&mut s);
        let mut edges = picks.map(|[x, y, z]| [x + dx, y + dy, z]);
        edges.rotate_left(first);
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": r}));
        let added = volume(&mut s) - before;
        assert!((added - 101.43624).abs() < 1e-3, "the L moved by {dx}, {dy}, picks from {first}: {added}");
    }
    let picks = [
        [30.0, 17.15, 9.28],
        [30.0, 32.85, 9.28],
        [21.57, 25.0, 9.28],
        [38.43, 25.0, 9.28],
        [30.0, 17.86, 8.0],
        [30.0, 32.14, 8.0],
        [22.28, 25.0, 8.0],
        [37.72, 25.0, 8.0],
    ];
    for (dx, dy, backwards) in [(0.0, 0.0, false), (0.0, 0.0, true), (0.0, 0.01, false), (1.0, 2.0, false), (-3.3, 2.2, false)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 50, "height": 8, "operation": "new", "body_name": "P"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [21.57 + dx, 17.15 + dy, 8], "length": 16.86, "width": 15.7, "height": 1.28, "operation": "join", "targets": ["P"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [22.28 + dx, 17.86 + dy, 8], "length": 15.44, "width": 14.28, "height": 2.28, "operation": "cut", "targets": ["P"]}),
        );
        let before = volume(&mut s);
        let mut edges = picks.map(|[x, y, z]| [x + dx, y + dy, z]);
        if backwards {
            edges.reverse();
        }
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1.23}));
        let added = volume(&mut s) - before;
        assert!((added + 0.81727).abs() < 1e-3, "the frame moved by {dx}, {dy}, backwards {backwards}: {added}");
    }
}
