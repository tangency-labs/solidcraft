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
