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
