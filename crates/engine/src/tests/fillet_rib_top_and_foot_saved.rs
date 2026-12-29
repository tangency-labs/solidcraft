//! #43194: a 40 x 30 x 8 mm plate with a rib 2.5 mm wide and 3 mm high on it, the rib's top edge on
//! one side and its foot on the other rounded by 3 mm in one Fillet. SolidCraft 0.76.0 built the rib
//! too low, with no message.
use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// The part with a rib `length` long. The top round is wider than the rib and ends on the rib's far
/// top edge, `s` over its own axis, where the foot's round starts.
#[allow(clippy::disallowed_methods)] // the test's closed form
fn right(length: f64) -> f64 {
    let (r, w) = (3.0_f64, 2.5_f64);
    let s = (r * r - (r - w) * (r - w)).sqrt();
    let under_the_arc = 0.5 * (r * r * ((r - w) / r).acos() - (r - w) * s);
    9600.0 + length * (w * (r - s) + under_the_arc + r * r * (1.0 - std::f64::consts::FRAC_PI_4))
}

fn open(file: &str) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// Opens `file`, which 0.76.0 saved with the volume `saved`: it is shown so, and the recheck says
/// that the body came out differently. Undo shows the rebuild, with the volume `want`.
#[track_caller]
fn opens_as_saved_and_rebuilds(file: &str, saved: f64, want: f64) {
    let (mut s, said) = open(file);
    let got = volume(&mut s);
    assert!((got - saved).abs() < 1e-3, "{file} as saved: {got}, want {saved}; said: {said}");
    assert!(said.contains("P came out differently"), "{file}: {said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    let got = volume(&mut s);
    assert!((got - want).abs() < 1e-3, "{file} rebuilt: {got}, want {want}");
}

#[test]
fn a_rib_0_76_0_rounded_too_low_says_so_when_opened_and_rebuilds() {
    opens_as_saved_and_rebuilds("fillet-rib-top-and-foot-0.76.0.sc", 9_750.122_030, right(20.0));
}

/// The same with an Offset Face after the Fillet, which moves the rib's end out by 1 mm. In the
/// rebuilt Fillet it has to find that end again.
#[test]
fn an_offset_face_after_that_fillet_finds_the_ribs_end_again() {
    opens_as_saved_and_rebuilds("fillet-rib-top-and-foot-then-offset-face-0.76.0.sc", 9_757.628_132, right(21.0));
}

/// 0.75.0 built the rib right. Its design keeps the volume, and the right section at other lengths.
#[test]
fn a_rib_0_75_0_rounded_keeps_its_section_at_every_length() {
    let (mut s, said) = open("fillet-rib-top-and-foot-0.75.0.sc");
    assert!(!said.contains("came out differently"), "{said}");
    for (length, text) in [(20.0, None), (30.0, Some("30 mm")), (8.0, Some("8 mm")), (22.05, Some("22.05 mm"))] {
        if let Some(text) = text {
            run(&mut s, "parameters.change", json!({"name": "L", "expression": text}));
        }
        let got = volume(&mut s);
        assert!((got - right(length)).abs() < 1e-3, "{length} long: {got}, want {}", right(length));
    }
}

/// What rounds of `r` on the outer top edges of ribs `w` wide and `h` high, wider than the ribs, and
/// at their inner feet add in one Fillet of several edges, by hand. The top rounds roll past the ribs'
/// far top edges, and the feet's rounds rest on the lower edges they leave. The top edges are `outer`
/// long and the feet `inner`. Where they meet at corners, a strip of either section is shorter by
/// `corners` times its distance from the wall: 2 for an L, 8 for a frame.
fn rolled_past(r: f64, [w, h]: [f64; 2], [outer, inner]: [f64; 2], corners: f64) -> f64 {
    let strips = 20_000_u32;
    let across = |width: f64, strip: &dyn Fn(f64) -> f64| -> f64 {
        let step = width / f64::from(strips);
        (0..strips).map(|i| strip((f64::from(i) + 0.5) * step) * step).sum()
    };
    let taken = |u: f64| r - (r * r - (r - u) * (r - u)).sqrt();
    let wall = h - taken(w);
    assert!(w < r && wall < r, "the closed form is for a wall the top round leaves lower than the radius");
    let out = (r * r - (r - wall) * (r - wall)).sqrt();
    let foot = |v: f64| r - (r * r - (out - v) * (out - v)).sqrt();
    across(out, &|v| foot(v) * (inner - corners * v)) - across(w, &|u| taken(u) * (outer - corners * u))
}

/// A round alone in its Fillet keeps the far edge of a rib narrower than its radius. The outer top
/// edges of a low frame are four, and their rounds roll past the far edges in any Fillet, so the feet
/// start on the lower edges they leave. A bar meant for a straight rib once refused this frame.
///
/// The commands and the order of the picks matter: moved a little, or with the feet picked in another
/// order, the same frame is refused, by 0.76.0 too.
#[test]
fn a_low_frame_is_rounded_past_its_far_edges_in_one_fillet() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 50, "height": 8, "operation": "new", "body_name": "P"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [21.57, 17.15, 8], "length": 16.86, "width": 15.7, "height": 1.28, "operation": "join", "targets": ["P"]}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [22.28, 17.86, 8], "length": 15.44, "width": 14.28, "height": 2.28, "operation": "cut", "targets": ["P"]}),
    );
    let before = volume(&mut s);
    let tops = [[30.0, 17.15, 9.28], [30.0, 32.85, 9.28], [21.57, 25.0, 9.28], [38.43, 25.0, 9.28]];
    let feet = [[30.0, 17.86, 8.0], [30.0, 32.14, 8.0], [22.28, 25.0, 8.0], [37.72, 25.0, 8.0]];
    let edges: Vec<[f64; 3]> = tops.into_iter().chain(feet).collect();
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": edges, "radius": 1.23}));
    let added = volume(&mut s) - before;
    let want = rolled_past(1.23, [0.71, 1.28], [2.0 * (16.86 + 15.7), 2.0 * (15.44 + 14.28)], 8.0);
    assert!((added - want).abs() < 1e-4, "{added}, want {want}");
}

/// The same for an L-shaped rib, whose two outer top edges meet: the part from the review of #43441.
#[test]
fn an_l_shaped_rib_is_rounded_past_its_far_edges_in_one_fillet() {
    let ([x, y], [xi, yi]) = ([-2.306421111028907, -0.24283362559302013], [-0.5285236915464218, 1.535063793889465]);
    let ([xe, ye], h, r) = ([16.828622920236743, 27.684217557495593], 9.135716878101274, 8.50810507390517);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-60, -60, -20], "length": 120, "width": 120, "height": 20, "operation": "new", "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
    run(&mut s, "sketch.line", json!({"points": [[x, y], [xe, y], [xe, yi], [xi, yi], [xi, ye], [x, ye]], "closed": true}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": h, "operation": "join", "targets": ["P"]}));
    let before = volume(&mut s);
    let edges = [[8.15004961434516, y, h], [x, 14.609640675692528, h], [8.15004961434516, yi, 0.0], [xi, 14.609640675692528, 0.0]];
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": r}));
    let added = volume(&mut s) - before;
    let want = rolled_past(r, [xi - x, h], [(xe - x) + (ye - y), (xe - xi) + (ye - yi)], 2.0);
    assert!((want - 101.4362).abs() < 1e-3, "by hand {want}");
    assert!((added - want).abs() < 1e-3, "{added}, want {want}");
}
