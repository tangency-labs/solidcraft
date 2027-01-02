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
    let treatment = WeldTreatment { preheat: None, interpass: None, pwht: Some("580 °C 2 h".into()), low_hydrogen: true };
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
        treatment: Some(WeldTreatment { preheat: Some("min 100 °C".into()), interpass: Some("max 250 °C".into()), ..treatment }),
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
    let wrong: [(&str, Change); 17] = [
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
        ("pre-heat 65 bytes", |p| p.preheat = Some("p".repeat(65))),
        ("interpass 65 bytes", |p| p.interpass = Some("i".repeat(65))),
        ("blank interpass", |p| p.interpass = Some("   ".into())),
        ("interpass control char", |p| p.interpass = Some("max\n250 °C".into())),
        ("no quality", |p| p.quality = Some("ISO 5817-A".into())),
    ];
    for (what, change) in wrong {
        let mut procedure = made_up();
        change(&mut procedure);
        assert!(procedure.validate().is_err(), "{what}");
    }
}

#[test]
fn preheat_and_interpass_stay_separate_up_to_64_bytes_each() {
    // 40 + 40 and 64 + 64 UTF-8 bytes each fit independently
    for (preheat, interpass) in [
        ("p".repeat(40), "i".repeat(40)),
        ("p".repeat(64), "i".repeat(64)),
        // ° is 2 UTF-8 bytes: 62 ASCII + 1 ° = 64 bytes
        (format!("{}°", "p".repeat(62)), format!("{}°", "i".repeat(62))),
    ] {
        let procedure = WeldProcedure { preheat: Some(preheat.clone()), interpass: Some(interpass.clone()), ..made_up() };
        procedure.validate().unwrap();
        let kept = kept(procedure);
        let applied = kept.applied(&WeldSettings::default());
        assert_eq!(applied.treatment, Some(WeldTreatment { preheat: Some(preheat), interpass: Some(interpass), pwht: None, low_hydrogen: false }));
        assert!(kept.differs(&applied).is_empty());
        assert_eq!(kept.applied(&applied), applied, "reapplying is idempotent");
    }
    // 63 ASCII + 2-byte ° = 65 bytes: refused individually
    assert!(WeldProcedure { preheat: Some(format!("{}°", "p".repeat(63))), ..made_up() }.validate().is_err());
    assert!(WeldProcedure { interpass: Some(format!("{}°", "i".repeat(63))), ..made_up() }.validate().is_err());

    // interpass alone at 54, 55 and 64 bytes validates and never overwrites a weld's own preheat
    for len in [54, 55, 64] {
        let interpass = "i".repeat(len);
        let procedure = WeldProcedure { preheat: None, interpass: Some(interpass.clone()), ..made_up() };
        procedure.validate().unwrap();
        let own = WeldSettings { treatment: Some(WeldTreatment { preheat: Some("shop note".into()), ..Default::default() }), ..Default::default() };
        let given = kept(procedure).applied(&own);
        assert_eq!(
            given.treatment,
            Some(WeldTreatment { preheat: Some("shop note".into()), interpass: Some(interpass), pwht: None, low_hydrogen: false })
        );
    }

    // preheat alone preserves a weld's own interpass
    let preheat_only = WeldProcedure { preheat: Some("min 100 °C".into()), interpass: None, ..made_up() };
    let own = WeldSettings { treatment: Some(WeldTreatment { interpass: Some("own limit".into()), ..Default::default() }), ..Default::default() };
    let given = kept(preheat_only).applied(&own);
    assert_eq!(
        given.treatment,
        Some(WeldTreatment { preheat: Some("min 100 °C".into()), interpass: Some("own limit".into()), pwht: None, low_hydrogen: false })
    );
}

#[test]
fn preheat_and_interpass_are_removed_independently() {
    let with = |preheat: Option<&str>, interpass: Option<&str>| WeldProcedure {
        preheat: preheat.map(Into::into),
        interpass: interpass.map(Into::into),
        ..made_up()
    };
    let initial = kept(with(Some("min 100 °C"), Some("max 250 °C")));
    let applied = initial.applied(&WeldSettings::default());
    let custom_interpass = WeldSettings {
        treatment: Some(WeldTreatment { preheat: Some("min 100 °C".into()), interpass: Some("shop max 180 °C".into()), ..Default::default() }),
        ..applied.clone()
    };
    let low_h = WeldSettings { treatment: Some(WeldTreatment { low_hydrogen: true, ..applied.treatment.clone().unwrap() }), ..applied.clone() };

    // removing interpass alone clears only interpass on welds that took it, and leaves manual overrides
    let no_interpass = initial.replaced_by(with(Some("min 100 °C"), None), [&applied, &custom_interpass, &low_h].into_iter());
    assert_eq!(no_interpass.taken_out["interpass"].iter().collect::<Vec<_>>(), ["max 250 °C"]);
    assert!(!no_interpass.taken_out.contains_key("preheat"));
    assert_eq!(no_interpass.differs(&applied), ["treatment"]);
    assert_eq!(no_interpass.applied(&applied).treatment, Some(WeldTreatment { preheat: Some("min 100 °C".into()), ..Default::default() }));
    assert!(no_interpass.differs(&custom_interpass).is_empty());
    assert_eq!(no_interpass.applied(&custom_interpass), custom_interpass);

    // successive revision removing preheat as well keeps both in taken_out for an un-applied weld
    let neither = no_interpass.replaced_by(with(None, None), [&applied, &low_h].into_iter());
    assert_eq!(neither.taken_out["preheat"].iter().collect::<Vec<_>>(), ["min 100 °C"]);
    assert_eq!(neither.taken_out["interpass"].iter().collect::<Vec<_>>(), ["max 250 °C"]);
    assert_eq!(neither.applied(&applied).treatment, None);
    assert_eq!(neither.applied(&low_h).treatment, Some(WeldTreatment { low_hydrogen: true, ..Default::default() }));
}

#[test]
fn legacy_combined_preheat_is_matched_converted_on_apply_and_removed_on_revision() {
    let both = kept(made_up());
    let legacy_both = WeldSettings {
        wps: Some("WPS-017".into()),
        process: Some("135".into()),
        position: Some("PB".into()),
        quality: Some("ISO 5817-C".into()),
        filler: Some("ISO 14341-A G 3Si1".into()),
        treatment: Some(WeldTreatment { preheat: Some("min 100 °C, interpass max 250 °C".into()), low_hydrogen: true, ..Default::default() }),
        ..Default::default()
    };
    // unchanged older weld is not spuriously marked different
    assert!(both.differs(&legacy_both).is_empty());
    // another treatment difference (pwht) is still reported
    let with_pwht = kept(WeldProcedure { pwht: Some("580 °C 2 h".into()), ..made_up() });
    assert_eq!(with_pwht.differs(&legacy_both), ["treatment"]);
    // explicit apply converts cleanly to separate fields and is idempotent
    let converted = both.applied(&legacy_both);
    assert_eq!(
        converted.treatment,
        Some(WeldTreatment { preheat: Some("min 100 °C".into()), interpass: Some("max 250 °C".into()), pwht: None, low_hydrogen: true })
    );
    assert_eq!(both.applied(&converted), converted);

    // interpass-only legacy string does not duplicate on explicit apply
    let interpass_only = kept(WeldProcedure { preheat: None, ..made_up() });
    let legacy_interpass = WeldSettings {
        treatment: Some(WeldTreatment { preheat: Some("interpass max 250 °C".into()), ..Default::default() }),
        ..legacy_both.clone()
    };
    assert!(interpass_only.differs(&legacy_interpass).is_empty());
    let converted_interpass = interpass_only.applied(&legacy_interpass);
    assert_eq!(
        converted_interpass.treatment,
        Some(WeldTreatment { preheat: None, interpass: Some("max 250 °C".into()), pwht: None, low_hydrogen: false })
    );

    // revising only a note leaves legacy match untouched and taken_out empty
    let noted = both.replaced_by(WeldProcedure { note: Some("rev 2".into()), ..made_up() }, [&legacy_both].into_iter());
    assert!(noted.taken_out.is_empty());
    assert!(noted.differs(&legacy_both).is_empty());

    // removing interpass (or both) records the legacy combined preheat in taken_out and cleans it up on apply
    let removed_all = both.replaced_by(WeldProcedure { preheat: None, interpass: None, ..made_up() }, [&legacy_both].into_iter());
    assert_eq!(removed_all.taken_out["preheat"].iter().collect::<Vec<_>>(), ["min 100 °C, interpass max 250 °C"]);
    assert_eq!(removed_all.differs(&legacy_both), ["treatment"]);
    assert_eq!(removed_all.applied(&legacy_both).treatment, Some(WeldTreatment { low_hydrogen: true, ..Default::default() }));

    // revising interpass-only procedure to a new interpass clears the legacy preheat string
    let changed_interpass = interpass_only
        .replaced_by(WeldProcedure { preheat: None, interpass: Some("max 200 °C".into()), ..made_up() }, [&legacy_interpass].into_iter());
    assert_eq!(changed_interpass.taken_out["preheat"].iter().collect::<Vec<_>>(), ["interpass max 250 °C"]);
    assert_eq!(
        changed_interpass.applied(&legacy_interpass).treatment,
        Some(WeldTreatment { preheat: None, interpass: Some("max 200 °C".into()), pwht: None, low_hydrogen: false })
    );

    // a v0.80.0 weld where the user also typed into interpass: differs reports treatment (never hides the user's
    // interpass), while applied and replaced_by still recognize and clear the legacy combined preheat
    let legacy_with_own_interpass = WeldSettings {
        treatment: Some(WeldTreatment { preheat: Some("interpass max 250 °C".into()), interpass: Some("max 180 °C".into()), ..Default::default() }),
        ..legacy_both.clone()
    };
    assert_eq!(interpass_only.differs(&legacy_with_own_interpass), ["treatment"]);
    assert_eq!(
        interpass_only.applied(&legacy_with_own_interpass).treatment,
        Some(WeldTreatment { preheat: None, interpass: Some("max 250 °C".into()), pwht: None, low_hydrogen: false })
    );
    let cleared_with_own =
        interpass_only.replaced_by(WeldProcedure { preheat: None, interpass: None, ..made_up() }, [&legacy_with_own_interpass].into_iter());
    assert_eq!(cleared_with_own.taken_out["preheat"].iter().collect::<Vec<_>>(), ["interpass max 250 °C"]);
    assert_eq!(
        cleared_with_own.applied(&legacy_with_own_interpass).treatment,
        Some(WeldTreatment { preheat: None, interpass: Some("max 180 °C".into()), pwht: None, low_hydrogen: false })
    );

    // split_legacy_preheat_from splits via taken_out even after the procedure was revised or wps was cleared/retyped
    let wps2 = kept(WeldProcedure { number: "WPS-2".into(), preheat: None, interpass: Some("max 200 °C".into()), ..Default::default() });
    let mut after_revision = legacy_both.clone();
    after_revision.wps = Some("WPS-2".into());
    KeptProcedure::split_legacy_preheat_from(std::slice::from_ref(&removed_all), std::iter::empty(), &wps2, &mut after_revision);
    assert_eq!(
        after_revision.treatment,
        Some(WeldTreatment { preheat: Some("min 100 °C".into()), interpass: Some("max 250 °C".into()), pwht: None, low_hydrogen: true })
    );
    let mut after_ip_revision = legacy_interpass.clone();
    after_ip_revision.wps = None;
    KeptProcedure::split_legacy_preheat_from(&[changed_interpass], std::iter::empty(), &wps2, &mut after_ip_revision);
    assert_eq!(
        after_ip_revision.treatment,
        Some(WeldTreatment { preheat: None, interpass: Some("max 250 °C".into()), pwht: None, low_hydrogen: false })
    );

    // Ambiguous historical interpass-only string containing ", interpass " is left intact instead of fabricating preheat
    let ambiguous_wps = kept(WeldProcedure { preheat: None, interpass: Some("250 C, interpass 200 C at root".into()), ..made_up() });
    let ambiguous_weld = WeldSettings {
        wps: Some("WPS-017".into()),
        treatment: Some(WeldTreatment { preheat: Some("interpass 250 C, interpass 200 C at root".into()), ..Default::default() }),
        ..Default::default()
    };
    let revised_ambiguous = ambiguous_wps.replaced_by(WeldProcedure { preheat: None, interpass: None, ..made_up() }, [&ambiguous_weld].into_iter());
    let mut after_ambiguous = ambiguous_weld.clone();
    after_ambiguous.wps = None;
    KeptProcedure::split_legacy_preheat_from(std::slice::from_ref(&revised_ambiguous), std::iter::empty(), &wps2, &mut after_ambiguous);
    assert_eq!(after_ambiguous.treatment, ambiguous_weld.treatment);

    // Case A: when another WPS in the design still has identical temperatures, re-applying a revised WPS that
    // dropped them does NOT split via the sibling WPS — applying clears its own taken_out cleanly
    let sibling = kept(WeldProcedure { number: "WPS-SIB".into(), ..made_up() });
    let mut before_clear = legacy_both.clone();
    KeptProcedure::split_legacy_preheat_from(&[sibling, removed_all.clone()], std::iter::empty(), &removed_all, &mut before_clear);
    assert_eq!(before_clear.treatment, legacy_both.treatment, "not split when applying recognizes taken_out itself");
    assert_eq!(removed_all.applied(&before_clear).treatment, Some(WeldTreatment { low_hydrogen: true, ..Default::default() }));

    // non-matching manual text with ", interpass " is never treated as legacy
    let manual = WeldSettings {
        treatment: Some(WeldTreatment { preheat: Some("shop 120 °C, interpass max 200 °C".into()), ..Default::default() }),
        ..legacy_both.clone()
    };
    let cleared = interpass_only.replaced_by(WeldProcedure { preheat: None, interpass: None, ..made_up() }, [&manual].into_iter());
    assert!(cleared.taken_out.is_empty());
    assert_eq!(cleared.applied(&manual).treatment, manual.treatment);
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
