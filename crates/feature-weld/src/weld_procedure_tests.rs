//! What a procedure gives a weld, where a weld differs from it, and hostile records refused.

use super::*;

/// The design's copy of `procedure`, as it is first entered.
fn kept(procedure: WeldProcedure) -> KeptProcedure {
    KeptProcedure { procedure, ..Default::default() }
}

/// The docs' made-up example.
fn made_up() -> WeldProcedure {
    WeldProcedure {
        number: "WPS-017".into(),
        cover: Cover { processes: vec!["135".into()], positions: vec!["PB".into()], ..Default::default() },
        filler: Some(Filler { designation: "ISO 14341-A G 3Si1".into(), ..Default::default() }),
        preheat: Some("min 100 °C".into()),
        interpass: Some("max 250 °C".into()),
        quality: Some("ISO 5817-C".into()),
        ..Default::default()
    }
}

#[test]
fn a_weld_takes_what_the_procedure_says_and_keeps_the_rest() {
    made_up().validate().unwrap();
    let procedure = kept(made_up());
    let treatment = WeldTreatment { preheat: None, pwht: Some("580 °C 2 h".into()), low_hydrogen: true };
    let weld = WeldSettings {
        process: Some("111".into()),
        density: Some(7850.0),
        tail_text: Some("site".into()),
        treatment: Some(treatment.clone()),
        ..Default::default()
    };
    assert_eq!(procedure.differs(&weld), ["process", "position", "quality", "filler", "treatment"]);
    let given = procedure.applied(&weld);
    let expected = WeldSettings {
        wps: Some("WPS-017".into()),
        process: Some("135".into()),
        position: Some("PB".into()),
        quality: Some("ISO 5817-C".into()),
        filler: Some("ISO 14341-A G 3Si1".into()),
        treatment: Some(WeldTreatment { preheat: Some("min 100 °C, interpass max 250 °C".into()), ..treatment }),
        ..weld
    };
    assert_eq!(given, expected);
    assert!(procedure.differs(&given).is_empty(), "applied once, it differs in nothing");
}

/// AlexanderMech's "mark them, you apply": what the procedure gave and gives no more marks the welds that
/// still have it, one apply takes it off them, and a value it never gave is never touched.
#[test]
fn a_field_taken_out_marks_the_welds_that_have_it() {
    let with = |pwht: Option<&str>| WeldProcedure { pwht: pwht.map(Into::into), ..made_up() };
    let to = |pwht: &str| {
        let treatment = Some(WeldTreatment { pwht: Some(pwht.into()), ..Default::default() });
        let weld = WeldSettings { treatment, ..Default::default() };
        kept(made_up()).applied(&weld)
    };
    // given 550 first, then 580: one weld applied again since, one not, one with its user's own text, one
    // that names another procedure
    let (applied, older, own) = (to("580 °C 2 h"), to("550 °C 1 h"), to("600 °C"));
    let other = WeldSettings { wps: Some("WPS-1".into()), ..applied.clone() };
    let welds = [&applied, &older, &own, &other];
    let second = kept(with(Some("550 °C 1 h"))).replaced_by(with(Some("580 °C 2 h")), welds.into_iter());
    assert_eq!(second.taken_out["pwht"].iter().collect::<Vec<_>>(), ["550 °C 1 h"]);
    let now = second.replaced_by(with(None), welds.into_iter());
    assert_eq!(now.taken_out["pwht"].iter().collect::<Vec<_>>(), ["550 °C 1 h", "580 °C 2 h"]);
    for weld in [&applied, &older] {
        assert_eq!(now.differs(weld), ["treatment"]);
        let given = now.applied(weld);
        assert_eq!(given.treatment.as_ref().unwrap().pwht, None);
        assert!(now.differs(&given).is_empty());
    }
    assert!(now.differs(&own).is_empty());
    assert_eq!(now.applied(&own), own);
    // where the procedure never said anything, nothing is remembered
    let changed = WeldProcedure { note: Some("changed".into()), ..made_up() };
    assert!(kept(made_up()).replaced_by(changed, [&applied].into_iter()).taken_out.is_empty());
    // the same procedure entered again changes nothing, and what no weld has any more is forgotten
    assert_eq!(now.replaced_by(with(None), std::iter::empty()), now);
    assert!(now.replaced_by(with(Some("580 °C 2 h")), [&applied].into_iter()).taken_out.is_empty());
    // saved and read back
    let text = serde_json::to_string(&[&now]).unwrap();
    assert_eq!(deserialize_procedures(&mut serde_json::Deserializer::from_str(&text)).unwrap(), [now]);
}

/// A weld in 111 by its user's hand, told as different from a procedure in 135 and never applied, keeps
/// its 111 when the procedure stops naming a process; the 135 it gave another weld goes.
#[test]
fn a_process_the_procedure_never_gave_is_never_taken_off() {
    let of = |processes: &[&str], positions: &[&str]| {
        let list = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
        WeldProcedure { cover: Cover { processes: list(processes), positions: list(positions), ..Default::default() }, ..made_up() }
    };
    let weld = |process: &str, position: &str| {
        let own = WeldSettings { process: Some(process.into()), position: Some(position.into()), ..Default::default() };
        kept(of(&[], &[])).applied(&own)
    };
    let (own, given) = (weld("111", "PF"), weld("135", "PB"));
    let first = kept(of(&["135"], &["PB"]));
    let none = first.replaced_by(of(&[], &[]), [&own, &given].into_iter());
    assert_eq!(none.applied(&own), own);
    assert!(none.differs(&own).is_empty());
    assert_eq!(none.differs(&given), ["process", "position"]);
    // of several that it lists now, the weld keeps the one it was given
    let several = first.replaced_by(of(&["141", "135"], &["PA", "PB"]), [&own, &given].into_iter());
    assert!(several.differs(&given).is_empty());
    // of several positions the procedure gives none, so none is its to take off
    let gone = kept(of(&["135"], &["PA", "PF"])).replaced_by(of(&["135"], &[]), [&own].into_iter());
    assert_eq!(gone.applied(&own).position.as_deref(), Some("PF"));
}

/// Of several processes a weld keeps its own, and one in none of them takes the first; of several
/// positions none is chosen.
#[test]
fn several_processes_and_positions() {
    let mut procedure = made_up();
    procedure.cover.processes = vec!["141".into(), "111".into()];
    procedure.cover.positions = vec!["PA".into(), "PB".into()];
    let taken = |own: Option<&str>| procedure.applied(&WeldSettings { process: own.map(Into::into), ..Default::default() });
    assert_eq!(taken(Some("111")).process.as_deref(), Some("111"));
    assert_eq!(taken(Some("135")).process.as_deref(), Some("141"));
    assert_eq!(taken(None).process.as_deref(), Some("141"));
    assert_eq!(taken(None).position, None);
}

#[test]
fn hostile_procedures_are_refused() {
    type Change = fn(&mut WeldProcedure);
    let wrong: [(&str, Change); 14] = [
        ("no number", |p| p.number.clear()),
        ("a space round it", |p| p.number = " WPS-017".into()),
        ("65 bytes", |p| p.number = "x".repeat(65)),
        ("two lines", |p| p.note = Some("a\nb".into())),
        ("no process", |p| p.cover.processes = vec!["MAG".into()]),
        ("a process twice", |p| p.cover.processes = vec!["135".into(), "135".into()]),
        ("no type", |p| p.cover.weld_kinds = vec!["groove".into()]),
        ("no position", |p| p.cover.positions = vec!["PL".into()]),
        ("257 materials", |p| p.cover.materials = (0..257).map(|n| format!("S{n}")).collect()),
        ("min over max", |p| p.cover.thickness_mm = Some(Limits { min: Some(10.0), max: Some(3.0) })),
        ("not a number", |p| p.cover.outside_diameter_mm = Some(Limits { min: Some(f64::NAN), max: None })),
        ("257 runs", |p| p.runs = vec![Run::default(); 257]),
        // 40 + ", interpass " (12) + 40 bytes: each fits its field, together they do not fit a weld's 64
        ("pre-heat too long for a weld", |p| (p.preheat, p.interpass) = (Some("p".repeat(40)), Some("i".repeat(40)))),
        ("no quality", |p| p.quality = Some("ISO 5817-A".into())),
    ];
    for (what, change) in wrong {
        let mut procedure = made_up();
        change(&mut procedure);
        assert!(procedure.validate().is_err(), "{what}");
    }
}

/// A field of a newer build is passed over; a procedure that cannot be read is told, never dropped.
#[test]
fn a_saved_procedure_that_cannot_be_read_is_an_error() {
    let read = |text: &str| deserialize_procedures(&mut serde_json::Deserializer::from_str(text));
    let good = read(r#"[{"number":"A","newer":1},{"number":"C"}]"#).unwrap();
    assert_eq!(good.iter().map(|p| p.procedure.number.as_str()).collect::<Vec<_>>(), ["A", "C"]);
    for wrong in [r#"{"number":"A"}"#, "7", r#"{"number":""}"#, r#"{"number":"B","filler":{"designation":"x","form":"flux"}}"#] {
        assert!(read(&format!(r#"[{{"number":"A"}},{wrong}]"#)).is_err(), "{wrong}");
    }
}
