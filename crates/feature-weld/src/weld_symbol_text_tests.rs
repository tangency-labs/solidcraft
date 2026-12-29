use crate::symbol_drawing::{Convention, Invalid, Kind, Style, Weld};
use crate::weld::{WeldSettings, WeldSpans};

fn number(v: f64) -> crate::symbol_drawing::Result<(String, f64)> {
    let v = (v * 1e6).round() / 1e6;
    Ok((v.to_string(), v))
}

/// A fillet of leg 6 with both texts typed.
fn gost() -> WeldSettings {
    WeldSettings {
        symbol_standard: "gost_2_312_72".into(),
        size: [("z".to_owned(), 6.0)].into(),
        size_by_leg: true,
        joint_standard: Some("5264-80".into()),
        weld_code: Some("Т1".into()),
        process: Some("135".into()),
        ..Default::default()
    }
}

/// The weld's symbol as a design in units of `unit` mm draws it.
fn written(s: &WeldSettings, unit: f64) -> Result<Weld, Invalid> {
    s.validate().unwrap();
    let symbol = s.symbol_in_view(None, &[], || [None; 2], unit).unwrap();
    s.written(symbol.shown(s.convention()?, unit), &[], unit)
}

fn text(s: &WeldSettings, unit: f64) -> Result<String, Invalid> {
    written(s, unit)?.shelf_text(s.convention()?, number)
}

/// Without the joint standard's number or the weld code there is no symbol, and what is missing is named; blanks
/// are nothing typed. Typed with its letters, the number stays as it is.
#[test]
fn a_text_left_empty_leaves_no_symbol_and_is_named() {
    for (standard, code, want) in [
        (None, None, Err("the joint standard's number and the weld code are not given")),
        (None, Some("Т1"), Err("the joint standard's number is not given")),
        (Some("5264-80"), None, Err("the weld code is not given")),
        (Some("5264-80"), Some("Т1"), Ok("ГОСТ 5264-80-Т1-◺6")),
        (Some(" ГОСТ 5264-80 "), Some(" Т1-Р "), Ok("ГОСТ 5264-80-Т1-Р-◺6")),
        (Some("ОСТ 1"), Some("Т1"), Ok("ОСТ 1-Т1-◺6")),
    ] {
        let s = WeldSettings { joint_standard: standard.map(str::to_owned), weld_code: code.map(str::to_owned), ..gost() };
        assert_eq!(text(&s, 1.0), want.map(str::to_owned).map_err(Invalid));
        // the weld keeps a symbol of its own whatever is typed: a standard that draws signs takes it as it was
        let iso = WeldSettings { symbol_standard: "iso2553_2019_b".into(), ..s };
        assert_eq!(written(&iso, 1.0).unwrap(), iso.symbol().unwrap().shown(Convention::Iso2553_2019B, 1.0));
    }
}

/// The typed text is hostile input: one plain line of at most 64 bytes, or the weld is refused.
#[test]
fn a_typed_text_is_one_plain_line() {
    let long = "Т".repeat(33);
    for bad in ["", " ", "5264\n80", "5264\r80", "a\u{0}", "a\u{202e}b", "a\u{2028}b", long.as_str()] {
        for s in [WeldSettings { joint_standard: Some(bad.into()), ..gost() }, WeldSettings { weld_code: Some(bad.into()), ..gost() }] {
            assert!(s.validate().is_err(), "{bad:?}");
        }
    }
    assert!(WeldSettings { weld_code: Some("Т".repeat(32)), ..gost() }.validate().is_ok(), "64 bytes");
    let plain = serde_json::to_value(WeldSettings::default()).unwrap();
    assert!(plain.get("joint_standard").is_none() && plain.get("weld_code").is_none(), "left out while empty");
}

/// All around stays on a weld laid in lengths (p. 7); a From/To takes it off. Lengths are in mm in an inch design: a leg
/// of 0.25 in is 6.35, lengths of 2 in at 4 in 50.8 and 101.6.
#[test]
fn lengths_keep_the_circle_and_an_inch_design_is_written_in_mm() {
    let spans = Some(WeldSpans { count: 3, length_mm: 50.8, pitch_mm: 101.6 });
    let s = WeldSettings { size: [("z".to_owned(), 6.35)].into(), spans, all_around: true, both_sides: true, ..gost() };
    assert!(written(&s, 25.4).unwrap().all_round);
    assert_eq!(text(&s, 25.4).as_deref(), Ok("ГОСТ 5264-80-Т1-◺6.35-50.8/101.6"));
    assert_eq!(text(&WeldSettings { staggered: true, ..s.clone() }, 1.0).as_deref(), Ok("ГОСТ 5264-80-Т1-◺6.35-50.8Z101.6"));
    let part = WeldSettings { spans: None, extent: Some([5.0, 20.0]), ..s };
    assert!(!written(&part, 1.0).unwrap().all_round);
    assert_eq!(text(&part, 1.0).as_deref(), Ok("ГОСТ 5264-80-Т1-◺6.35"));
    // a throat is written as its leg: 5 x √2 = 7.07, to a tenth
    let throat = WeldSettings { size: [("a".to_owned(), 5.0)].into(), size_by_leg: false, ..gost() };
    assert_eq!(text(&throat, 1.0).as_deref(), Ok("ГОСТ 5264-80-Т1-◺7.1"));
    // in an inch design to a tenth of a mm too, not to a thousandth of an inch (278 x 0.0254 = 7.0612): it is
    // written in mm there as well. The same where the corner says how long the legs are: 5 x 1.2 = 6
    assert_eq!(text(&throat, 25.4).as_deref(), Ok("ГОСТ 5264-80-Т1-◺7.1"));
    let c = throat.convention().unwrap();
    for (per_throat, want) in [(std::f64::consts::SQRT_2, "ГОСТ 5264-80-Т1-◺7.1"), (1.2, "ГОСТ 5264-80-Т1-◺6")] {
        let symbol = throat.symbol_in_view(None, &[], || [Some(per_throat), None], 25.4).unwrap();
        let written = throat.written(symbol.shown(c, 25.4), &[], 25.4).unwrap();
        assert_eq!(written.shelf_text(c, number).as_deref(), Ok(want));
    }
}

/// The sign "take the reinforcement off" is an order: a groove's flat face alone, the default over a command, gives none;
/// with a method of finishing set it is there, a circle and its bar beside the shelf. A flat fillet has no
/// reinforcement, and the smooth transition of blended toes asks for no method.
#[test]
fn a_reinforcement_is_taken_off_only_where_a_method_of_finishing_is_set() {
    let groove = WeldSettings { weld_type: "butt".into(), size: Default::default(), size_by_leg: false, face: "flat".into(), ..gost() };
    let strokes = |s: &WeldSettings| {
        let c = s.convention().unwrap();
        let note = s.written(s.symbol().unwrap().shown(c, 1.0), &[], 1.0).unwrap();
        note.draw(c, Style::default(), number, |text, height| text.chars().count() as f64 * height * 0.6).unwrap().items.len()
    };
    let ground = |s: &WeldSettings| WeldSettings { finishing: Some("grinding".into()), ..s.clone() };
    assert_eq!((strokes(&groove), strokes(&ground(&groove))), (1, 3));
    let both = WeldSettings { both_sides: true, ..groove.clone() };
    assert_eq!((strokes(&both), strokes(&ground(&both))), (1, 5));
    let fillet = WeldSettings { face: "flat".into(), ..gost() };
    assert_eq!((strokes(&fillet), strokes(&ground(&fillet))), (2, 2), "the shelf and the leg's sign");
    let smooth = WeldSettings { blend_toes: true, ..groove };
    assert_eq!((strokes(&smooth), strokes(&ground(&smooth))), (3, 3));
}

/// Stud, surfacing, tack and a hole welded shut have no form in the document: an error that says so, and no text.
#[test]
fn a_weld_with_no_form_says_so() {
    for (weld_type, size) in [("stud", &[("d", 8.0)][..]), ("surfacing", &[("t", 3.0)][..]), ("tack", &[("l", 5.0), ("e", 40.0)][..])] {
        let size = size.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect();
        let s = WeldSettings { weld_type: weld_type.into(), size, size_by_leg: false, ..gost() };
        assert!(written(&s, 1.0).is_err_and(|why| why.0.contains("no form")), "{weld_type}");
    }
    let plug = WeldSettings { weld_type: "plug".into(), size: Default::default(), size_by_leg: false, ..gost() };
    assert_eq!(text(&plug, 1.0).as_deref(), Ok("ГОСТ 5264-80-Т1"));
    let shut = plug.symbol().unwrap().as_hole_shut();
    assert!([&shut.arrow_side, &shut.other_side].iter().all(|side| side.as_ref().is_none_or(|side| side.kind != Kind::Plug)));
    assert!(plug.written(shut.shown(plug.convention().unwrap(), 1.0), &[], 1.0).is_err_and(|why| why.0.contains("no form")));
    // one length alone has no pitch to write
    let one = WeldSettings { spans: Some(WeldSpans { count: 1, length_mm: 20.0, pitch_mm: 40.0 }), ..gost() };
    assert!(written(&one, 1.0).is_err());
}
