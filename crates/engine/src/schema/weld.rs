//! Contracts and replies for saved weld graphics.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Session,
        schema::{
            ParamCheck, input_schema_for, output_schema_for,
            tests::{assert_keys, conforms},
        },
    };
    use serde_json::json;
    #[test]
    fn weld_named_settings_spans_and_type_sizes() {
        let mut s = Session::default();
        for typ in solidcraft_doc::weld::TYPES {
            let result = s.execute("weld.create", &json!({"weld_type":typ})).unwrap();
            assert!(result["id"].is_u64());
            s.doc.welds.last().unwrap().settings.validate().unwrap();
        }
        assert_eq!(s.doc.welds.len(), 9);
        for invalid in [
            json!({"weld_type":"groove"}),
            json!({"weld_type":"fillet","process":"MAG"}),
            json!({"weld_type":"fillet","process":"1234"}),
            json!({"weld_type":"fillet","process":"１２"}),
            json!({"weld_type":"fillet","side":"left"}),
            json!({"weld_type":"fillet","ends":"round"}),
            json!({"weld_type":"spot","spot_look":"unknown"}),
            json!({"weld_type":"fillet","reference_plane":"0"}),
            json!({"weld_type":"butt","size":{"a":3}}),
            json!({"weld_type":"fillet","size":{"d":5}}),
            json!({"weld_type":"fillet","spans":{"count":1.5,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":0,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":10001,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":2,"length_mm":0,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":2,"length_mm":10,"pitch_mm":-1}}),
        ] {
            let before = s.doc.clone();
            assert!(matches!(s.execute("weld.create", &invalid), Err(crate::EngineError::BadParams { .. })), "{invalid}");
            assert_eq!(s.doc, before);
        }
        s.execute("weld.create", &json!({"weld_type":"butt","size":{"h":"1 mm"},"process":"135","side":"other","ends":"rounded"})).unwrap();
        let record = s.doc.welds.last().unwrap();
        assert!(record.settings.density.is_none());
        assert_eq!(record.settings.size.len(), 1);
        assert_eq!(record.settings.side, "other");
        s.execute("weld.create", &json!({"weld_type":"fillet","process":"522+15","position":"PB","quality":"ISO 13919-1-C","wps":"WPS-017","ndt":{"methods":{"VT":100,"UT":10},"note":"to ISO 17640"},"tail_text":"see note 4","filler":"ISO 14341-A G 3Si1"})).unwrap();
        let data = &s.doc.welds.last().unwrap().settings;
        assert_eq!(
            (data.position.as_deref(), data.quality.as_deref(), data.ndt.as_ref().map(|n| n.methods["UT"])),
            (Some("PB"), Some("ISO 13919-1-C"), Some(10.))
        );
        for invalid in [
            json!({"weld_type":"fillet","position":"PL"}),
            json!({"weld_type":"fillet","quality":"ISO 5817-A"}),
            json!({"weld_type":"fillet","ndt":{"methods":{"XR":10}}}),
            json!({"weld_type":"fillet","ndt":{"methods":{"UT":0}}}),
            json!({"weld_type":"fillet","wps":"two\nlines"}),
            json!({"weld_type":"fillet","nugget_depth":0.3}),
            json!({"weld_type":"seam","nugget_depth":1}),
            json!({"weld_type":"seam","nugget_depth":0}),
        ] {
            assert!(s.execute("weld.create", &invalid).is_err(), "{invalid}");
        }
        s.execute("weld.create", &json!({"weld_type":"seam","spot_look":"marks_ball","nugget_depth":0.3})).unwrap();
        let seam = &s.doc.welds.last().unwrap().settings;
        assert_eq!((seam.spot_look.as_str(), seam.nugget_depth), ("marks_ball", Some(0.3)));
        s.execute("weld.create", &json!({"weld_type":"fillet","spans":{"count":2,"length_mm":"1 cm","pitch_mm":"40 mm"}})).unwrap();
        let spans = s.doc.welds.last().unwrap().settings.spans.as_ref().unwrap();
        assert_eq!((spans.count, spans.length_mm, spans.pitch_mm), (2, 10., 40.));
    }
    /// A fillet weld's face set on each half (#24180 W23): `face2` and size `h2` are saved.
    #[test]
    fn weld_create_saves_a_face_on_each_half_of_a_fillet() {
        let mut s = Session::default();
        let p = json!({"weld_type":"fillet","different_halves":true,"face":"convex","face2":"flat","size":{"z":6,"h":1,"h2":0.5},"size_by_leg":true});
        s.execute("weld.create", &p).unwrap();
        let saved = &s.doc.welds.last().unwrap().settings;
        assert_eq!((saved.different_halves, saved.face2.as_deref(), saved.size.get("h2")), (true, Some("flat"), Some(&0.5)));
        for invalid in [
            json!({"weld_type":"fillet","different_halves":true,"face2":"unknown"}),
            json!({"weld_type":"butt","face2":"flat"}),
            json!({"weld_type":"butt","size":{"h":1,"h2":1}}),
        ] {
            let before = s.doc.clone();
            assert!(matches!(s.execute("weld.create", &invalid), Err(crate::EngineError::BadParams { .. })), "{invalid}");
            assert_eq!(s.doc, before);
        }
    }
    #[test]
    fn weld_schemas_match_keys_and_replies() {
        crate::schema::tests::assert_strict_keeps_todays_errors(&[
            ("weld.create", json!({"weld_type":"unknown"})),
            ("weld.create", json!({"weld_type":"fillet","size":{"a":-1}})),
            ("weld.create", json!({"weld_type":"fillet","face":"unknown"})),
        ]);
        assert_keys(
            input_schema_for::<WeldCreateParams>(),
            &[
                "add_fillet",
                "all_around",
                "blend_toes",
                "both_sides",
                "density",
                "different_halves",
                "ends",
                "face",
                "face2",
                "field_weld",
                "filler",
                "groove",
                "merge_crossing",
                "ndt",
                "nugget_depth",
                "overlap",
                "passes_shown",
                "penetration",
                "penetration_shown",
                "picks",
                "position",
                "process",
                "quality",
                "reference_plane",
                "root",
                "root_gap",
                "sharp_mitre",
                "sheet_picked",
                "side",
                "size",
                "size_by_leg",
                "spans",
                "spot_look",
                "staggered",
                "symbol",
                "symbol_standard",
                "tack_mode",
                "tail_text",
                "tangent_chain",
                "treatment",
                "weld_type",
                "wps",
                "wrap_corners",
            ],
        );
        let mut s = Session { param_check: ParamCheck::Warn, ..Default::default() };
        let schema = serde_json::to_value(output_schema_for::<WeldCreated>()).unwrap();
        for p in [json!({"weld_type":"fillet"}), json!({"weld_type":"spot","size":{"d":"5 mm"},"picks":{"point":[{"point":{"x":0,"y":0,"z":0}}]}})] {
            let r = s.execute("weld.create", &p).unwrap();
            assert!(r.get("param_warnings").is_none(), "{r}");
            assert!(conforms(&schema, &schema, &r), "{r}");
        }
        let warned = s.execute("weld.create", &json!({"weld_type":"fillet","typo":true}));
        // The handler rejects unknown saved settings even when schema checking only warns.
        assert!(warned.is_err());
        s.param_check = ParamCheck::Strict;
        assert!(s.execute("weld.create", &json!({"weld_type":"fillet","typo":true})).is_err());
        let id = s.doc.welds[0].id;
        let reply = s.execute("weld.delete", &json!({"id":id})).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldDeleted>()).unwrap();
        assert!(conforms(&schema, &schema, &reply));
    }
    /// W42 (#24180): the design's weld standard is set, read, kept when set again (no undo step),
    /// rewrites every existing weld when set or changed, taken by a new weld that names none and
    /// refused for one that names another, cleared only in a design with no welds, saved only when
    /// set, and an unknown standard is refused, or dropped when read from a file.
    #[test]
    fn weld_standard_is_the_design_s_and_new_welds_take_it() {
        let mut s = Session::default();
        let saved = |s: &Session| serde_json::from_str::<serde_json::Value>(&s.doc.to_json()).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldDesignStandard>()).unwrap();
        assert_keys(input_schema_for::<WeldDesignStandardParams>(), &["clear", "standard"]);
        let r = s.execute("weld.standard", &json!({})).unwrap();
        assert_eq!(r["standard"], json!(null), "{r}");
        assert!(conforms(&schema, &schema, &r), "{r}");
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"z":"5 mm"}})).unwrap();
        assert_eq!(s.doc.welds[0].settings.symbol_standard, "iso2553_2019_a", "no design standard: as before");
        let r = s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        assert_eq!(r["standard"], "aws_a2_4_2020", "{r}");
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(saved(&s)["weld_standard"], "aws_a2_4_2020");
        let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(back.weld_standard.as_deref(), Some("aws_a2_4_2020"), "read back");
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"z":"4 mm"}})).unwrap();
        // one standard per design (AlexanderMech's review): a weld naming another is refused
        let mixed = s.execute("weld.create", &json!({"weld_type":"fillet","size":{"z":"4 mm"},"symbol_standard":"iso2553_2019_b"}));
        assert!(mixed.as_ref().is_err_and(|e| e.to_string().contains("every weld follows it")), "{mixed:?}");
        let standards: Vec<&str> = s.doc.welds.iter().map(|w| w.settings.symbol_standard.as_str()).collect();
        assert_eq!(standards, ["aws_a2_4_2020", "aws_a2_4_2020"], "setting aws rewrote the first weld's; the new one took it");
        let undo = s.undo.len();
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        s.execute("weld.standard", &json!({})).unwrap();
        assert_eq!(s.undo.len(), undo, "setting the standard it has, or reading it, adds no undo step");
        for wrong in [json!({"standard":"jis_z_3021"}), json!({"standard":"aws_a2_4_2020","clear":true}), json!({"name":"iso2553_2019_a"})] {
            assert!(s.execute("weld.standard", &wrong).is_err(), "{wrong}");
        }
        // cleared with welds in it, the standards would mix: refused
        let cleared = s.execute("weld.standard", &json!({"clear":true}));
        assert!(cleared.as_ref().is_err_and(|e| e.to_string().contains("no welds")), "{cleared:?}");
        assert_eq!(s.doc.weld_standard.as_deref(), Some("aws_a2_4_2020"));
        let mut v = saved(&s);
        let mut empty = Session::default();
        empty.execute("weld.standard", &json!({"standard":"iso2553_2019_b"})).unwrap();
        let r = empty.execute("weld.standard", &json!({"clear":true})).unwrap();
        assert_eq!(r["standard"], json!(null), "{r}");
        assert!(saved(&empty).get("weld_standard").is_none(), "not saved while unset");
        empty.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(empty.doc.weld_standard.as_deref(), Some("iso2553_2019_b"), "undone");
        v["weld_standard"] = json!("gost_2_312");
        assert_eq!(solidcraft_doc::format::read(&v.to_string()).unwrap().weld_standard, None, "an unknown standard is dropped");
    }
    /// The standard is one per design: setting or changing it rewrites every existing weld's
    /// symbol_standard, in one undo step (ISO 2553:2019 4.7.2.1, Table 5: system A and B mark the
    /// side differently, so a drawing that mixes them misreads). Under AWS a fillet sized by its
    /// throat takes its equal leg and a symbol built from its settings follows; the tolerance family moves with the standard (Family::of_weld), which this pins too.
    #[test]
    fn weld_standard_rewrites_existing_welds_symbol_and_tolerance_family() {
        use solidcraft_doc::weld_tolerance::{Deviation, Joint, Level, Sizes};
        let mut s = Session::default();
        use solidcraft_feature_weld::symbol_drawing::{Convention, Style};
        // a deep penetration throat has no AWS callout: the switch is refused, naming the weld,
        // and nothing changes (AlexanderMech on #29347: every weld updates or none does)
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":"5 mm","s":"7 mm"}})).unwrap();
        let undo = s.undo.len();
        let deep = s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"}));
        assert!(deep.as_ref().is_err_and(|e| e.to_string().contains("W1 has no symbol under aws_a2_4_2020")), "{deep:?}");
        assert_eq!((s.undo.len(), s.doc.weld_standard.clone()), (undo, None), "every weld updates or none does");
        assert_eq!(s.doc.welds[0].settings.symbol_standard, "iso2553_2019_a");
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":"5 mm"}})).unwrap();
        s.execute("weld.create", &json!({"weld_type":"fillet","size":{"z":"6 mm"}})).unwrap();
        let symbol_before: Vec<_> = s.doc.welds.iter().map(|w| w.symbol.clone()).collect();
        let sizes = Sizes { a: Some(5.0), ..Sizes::default() };
        let band_before = s.doc.welds[0].settings.tolerance(Joint::Fillet, Deviation::Gap, sizes, Level::default()).unwrap();
        assert!(band_before.source.contains("ISO 5817"), "{}", band_before.source);
        let undo = s.undo.len();
        s.execute("weld.standard", &json!({"standard":"aws_a2_4_2020"})).unwrap();
        assert_eq!(s.undo.len(), undo + 1, "one undo step for the whole design");
        for weld in &s.doc.welds {
            assert_eq!(weld.settings.symbol_standard, "aws_a2_4_2020", "every weld's standard was rewritten");
        }
        let symbol_after: Vec<_> = s.doc.welds.iter().map(|w| w.symbol.clone()).collect();
        assert_ne!(symbol_after[0], symbol_before[0], "the a5 fillet's symbol, built from its settings, follows its leg");
        assert_eq!(symbol_after[0], s.doc.welds[0].settings.symbol().ok());
        assert_eq!(symbol_after[1], symbol_before[1], "the z6 fillet's symbol is untouched");
        let band_after = s.doc.welds[0].settings.tolerance(Joint::Fillet, Deviation::Gap, sizes, Level::default()).unwrap();
        assert!(band_after.source.contains("AWS"), "{}", band_after.source);
        assert_ne!(band_before.source, band_after.source, "the tolerance family moved with the standard");
        // the a5 fillet takes the equal leg of its throat at 90° (z = a·√2), in the same step, and
        // its symbol calls out 7.1 under AWS; the z6 fillet keeps its leg
        let legs: Vec<_> =
            s.doc.welds.iter().map(|w| (w.settings.size_by_leg, w.settings.size.get("z").copied(), w.settings.size.get("a").copied())).collect();
        assert!(legs[0].0 && legs[0].1.is_some_and(|z| (z - 5.0 * std::f64::consts::SQRT_2).abs() < 1e-9) && legs[0].2.is_none(), "{legs:?}");
        assert_eq!((legs[1].1, legs[1].2), (Some(6.0), None), "the z6 fillet keeps its leg");
        let round = |v: f64| Ok((format!("{v:.1}"), (v * 10.0).round() / 10.0));
        let drawn =
            s.doc.welds[0].symbol.clone().unwrap().draw(Convention::AwsA2_4_2020, Style::default(), round, |t, h| t.len() as f64 * h * 0.6).unwrap();
        assert!(drawn.text.iter().any(|t| t.text == "7.1"), "{:?}", drawn.text.iter().map(|t| &t.text).collect::<Vec<_>>());
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.weld_standard.is_none(), "one undo step back");
        let standards: Vec<&str> = s.doc.welds.iter().map(|w| w.settings.symbol_standard.as_str()).collect();
        assert_eq!(standards, ["iso2553_2019_a", "iso2553_2019_a"], "the undo step restores every weld");
        assert_eq!((s.doc.welds[0].settings.size_by_leg, s.doc.welds[0].settings.size.get("a").copied()), (false, Some(5.0)), "and its throat");
        assert_eq!(s.doc.welds.iter().map(|w| w.symbol.clone()).collect::<Vec<_>>(), symbol_before, "and its symbol");
    }
    /// W55 (#24180): the design's weld sequence is set, read in order, kept when set again (no
    /// undo step), undone, left by a deleted weld, cleared and saved only when set; an unknown or
    /// repeated weld is refused.
    #[test]
    fn weld_sequence_is_set_read_undone_and_left_by_a_deleted_weld() {
        let mut s = Session::default();
        let saved = |s: &Session| serde_json::from_str::<serde_json::Value>(&s.doc.to_json()).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldSequence>()).unwrap();
        assert_keys(input_schema_for::<WeldSequenceParams>(), &["clear", "order"]);
        let ids: Vec<u64> = (0..3).map(|_| s.execute("weld.create", &json!({"weld_type":"fillet"})).unwrap()["id"].as_u64().unwrap()).collect();
        let r = s.execute("weld.sequence", &json!({})).unwrap();
        assert_eq!(r["sequence"], json!([]), "{r}");
        assert!(saved(&s).get("weld_sequence").is_none(), "not saved while unset");
        let r = s.execute("weld.sequence", &json!({"order":[ids[2], ids[0]]})).unwrap();
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(r["sequence"], json!([{"step":1,"id":ids[2],"weld":"W3"},{"step":2,"id":ids[0],"weld":"W1"}]), "{r}");
        assert_eq!(saved(&s)["weld_sequence"], json!([ids[2], ids[0]]));
        let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(back.weld_sequence, [ids[2], ids[0]], "read back");
        let undo = s.undo.len();
        s.execute("weld.sequence", &json!({"order":[ids[2], ids[0]]})).unwrap();
        s.execute("weld.sequence", &json!({})).unwrap();
        assert_eq!(s.undo.len(), undo, "setting the order it has, or reading it, adds no undo step");
        s.execute("weld.sequence", &json!({"order":[ids[1]]})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.weld_sequence, [ids[2], ids[0]], "undone");
        for wrong in
            [json!({"order":[ids[0], ids[0]]}), json!({"order":[999_999]}), json!({"order":[ids[0]],"clear":true}), json!({"welds":[ids[0]]})]
        {
            assert!(s.execute("weld.sequence", &wrong).is_err(), "{wrong}");
        }
        assert_eq!(s.doc.weld_sequence, [ids[2], ids[0]], "a refused order changes nothing");
        // a deleted weld leaves the sequence; the next moves up
        s.execute("weld.delete", &json!({"id":ids[2]})).unwrap();
        let r = s.execute("weld.sequence", &json!({})).unwrap();
        assert_eq!(r["sequence"], json!([{"step":1,"id":ids[0],"weld":"W1"}]), "{r}");
        let r = s.execute("weld.sequence", &json!({"clear":true})).unwrap();
        assert_eq!(r["sequence"], json!([]), "{r}");
        assert!(saved(&s).get("weld_sequence").is_none());
    }
    /// W65 (#24180): weld.edit sets and clears the manufacturing data of several welds in one undo
    /// step; a refused value leaves every weld as it was; a symbol built from the settings follows
    /// them, one a weld was given stays.
    #[test]
    fn weld_edit_sets_the_data_of_several_welds_at_once() {
        let mut s = Session::default();
        let schema = serde_json::to_value(output_schema_for::<WeldEdited>()).unwrap();
        assert_keys(input_schema_for::<WeldEditParams>(), &["clear", "ids", "set"]);
        let mut ids: Vec<u64> =
            (0..2).map(|_| s.execute("weld.create", &json!({"weld_type":"fillet","wps":"WPS-1"})).unwrap()["id"].as_u64().unwrap()).collect();
        let other = s.execute("weld.create", &json!({"weld_type":"fillet"})).unwrap()["id"].as_u64().unwrap();
        let undo = s.undo.len();
        let r = s
            .execute("weld.edit", &json!({"ids": ids, "set": {"process":"135","quality":"ISO 5817-C","tail_text":"site"}, "clear":["wps"]}))
            .unwrap();
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(r["edited"], json!(ids), "{r}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step for all");
        for w in s.doc.welds.iter().filter(|w| ids.contains(&w.id)) {
            let st = &w.settings;
            assert_eq!(
                (st.process.as_deref(), st.quality.as_deref(), st.tail_text.as_deref(), st.wps.as_deref()),
                (Some("135"), Some("ISO 5817-C"), Some("site"), None)
            );
            assert_eq!(w.symbol, st.symbol().ok(), "a built symbol follows the settings");
        }
        let untouched = s.doc.welds.iter().find(|w| w.id == other).unwrap();
        assert_eq!(untouched.settings.process, None, "a weld not named is not edited");
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(
            s.doc.welds.iter().filter(|w| ids.contains(&w.id)).all(|w| w.settings.wps.as_deref() == Some("WPS-1") && w.settings.process.is_none()),
            "undone together"
        );
        // all or none: a bad value, an unknown weld or field, a field set and cleared
        ids.push(other);
        for wrong in [
            json!({"ids": ids, "set": {"quality":"ISO 5817-A"}}),
            json!({"ids": [ids[0], 999_999], "set": {"process":"135"}}),
            json!({"ids": [ids[0], ids[0]], "set": {"process":"135"}}),
            json!({"ids": ids, "set": {"weld_type":"butt"}}),
            json!({"ids": ids, "set": {"wps":"x"}, "clear":["wps"]}),
            json!({"ids": ids}),
            json!({"ids": []}),
        ] {
            assert!(s.execute("weld.edit", &wrong).is_err(), "{wrong}");
        }
        assert!(s.doc.welds.iter().all(|w| w.settings.process.is_none() && w.settings.quality.is_none()), "nothing changed");
        // a null removes a field; setting what a weld has changes nothing
        s.execute("weld.edit", &json!({"ids": [ids[0]], "set": {"wps": null}})).unwrap();
        assert_eq!(s.doc.welds.iter().find(|w| w.id == ids[0]).unwrap().settings.wps, None);
        let undo = s.undo.len();
        s.execute("weld.edit", &json!({"ids": [ids[0]], "clear": ["wps"]})).unwrap();
        assert_eq!(s.undo.len(), undo, "no change, no undo step");
    }
    /// W43 (#24180): the design's execution class is set, read, kept when set again (no undo
    /// step), undone, cleared, saved only when set, and an unknown class is refused.
    #[test]
    fn weld_execution_class_is_set_read_undone_cleared_and_saved() {
        let mut s = Session::default();
        let saved = |s: &Session| serde_json::from_str::<serde_json::Value>(&s.doc.to_json()).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldExecutionClass>()).unwrap();
        assert_keys(input_schema_for::<WeldExecutionClassParams>(), &["class", "clear"]);
        let r = s.execute("weld.execution_class", &json!({})).unwrap();
        assert_eq!(r["execution_class"], json!(null), "{r}");
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert!(saved(&s).get("weld_execution_class").is_none(), "not saved while unset");
        let r = s.execute("weld.execution_class", &json!({"class":"EXC2"})).unwrap();
        assert_eq!(r["execution_class"], "EXC2", "{r}");
        assert!(conforms(&schema, &schema, &r), "{r}");
        assert_eq!(saved(&s)["weld_execution_class"], "EXC2");
        let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(back.weld_execution_class, Some(solidcraft_doc::weld::ExecutionClass::Exc2), "read back");
        let undo = s.undo.len();
        s.execute("weld.execution_class", &json!({"class":"EXC2"})).unwrap();
        assert_eq!(s.execute("weld.execution_class", &json!({})).unwrap()["execution_class"], "EXC2");
        assert_eq!(s.undo.len(), undo, "setting the class it has, or reading it, adds no undo step");
        s.execute("weld.execution_class", &json!({"class":"EXC3"})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.weld_execution_class, Some(solidcraft_doc::weld::ExecutionClass::Exc2), "undone");
        for wrong in [json!({"class":"EXC5"}), json!({"class":"exc2"}), json!({"class":"EXC1","clear":true}), json!({"level":"EXC1"})] {
            assert!(s.execute("weld.execution_class", &wrong).is_err(), "{wrong}");
        }
        let r = s.execute("weld.execution_class", &json!({"clear":true})).unwrap();
        assert_eq!(r["execution_class"], json!(null), "{r}");
        assert!(saved(&s).get("weld_execution_class").is_none());
        // a class this build does not know is dropped on reading, not the design
        let mut v = saved(&s);
        v["weld_execution_class"] = json!("EXC9");
        assert_eq!(solidcraft_doc::format::read(&v.to_string()).unwrap().weld_execution_class, None);
    }
    /// T355: a fillet's leg up to a plate's edge is measured once, as a number; nothing is saved,
    /// and a pick off the joint's faces is refused in words.
    #[test]
    fn weld_size_up_to_measures_once_and_saves_nothing() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([8.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let edge = base
            .edge_faces_and_points()
            .iter()
            .position(|(_, pts)| pts.len() > 1 && pts.iter().all(|q| (q.x - 12.0).abs() < 1e-9 && (q.z - 8.0).abs() < 1e-9))
            .unwrap();
        let weld = json!({"weld_type":"fillet","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let before = s.doc.clone();
        let reply = s.execute("weld.size_up_to", &json!({"weld":weld,"size":"z","target":{"edge":[12,0,8],"body":"Base","index":edge}})).unwrap();
        assert!(reply["value_mm"].as_f64().is_some_and(|v| (v - 8.0).abs() < 1e-9), "{reply}");
        assert_eq!(s.doc, before, "nothing saved");
        let schema = serde_json::to_value(output_schema_for::<WeldSizeMeasured>()).unwrap();
        assert!(conforms(&schema, &schema, &reply));
        // checked strictly: a size half typed in the panel, and a target of a body and an index
        // alone (an edge), still measure
        s.param_check = ParamCheck::Strict;
        let mut half_typed = weld.clone();
        half_typed["size"] = json!({"z":""});
        let reply = s.execute("weld.size_up_to", &json!({"weld":half_typed,"size":"z","target":{"body":"Base","index":edge}})).unwrap();
        assert!(reply["value_mm"].as_f64().is_some_and(|v| (v - 8.0).abs() < 1e-9), "{reply}");
        let refused = s.execute("weld.size_up_to", &json!({"weld":weld,"size":"z","target":{"point":[50,0,50]}}));
        assert!(matches!(&refused, Err(crate::EngineError::BadParams { .. })), "{refused:?}");
        assert!(refused.is_err_and(|e| e.to_string().contains("not on one of the joint's faces")));
    }
    /// The published schema takes what the measure takes: a size half typed in the panel conforms.
    #[test]
    fn weld_size_up_to_schema_takes_a_half_typed_size() {
        let schema = serde_json::to_value(input_schema_for::<WeldSizeUpToParams>()).unwrap();
        let params = json!({"weld":{"weld_type":"fillet","size":{"z":""},"symbol":{"any":1}},"size":"z","target":{"point":[0,0,0]}});
        assert!(conforms(&schema, &schema, &params), "{schema}");
        let typo = json!({"weld":{"weld_type":"fillet","typo":true},"size":"z","target":{"point":[0,0,0]}});
        assert!(!conforms(&schema, &schema, &typo));
    }
    /// T80: weld.status follows each weld onto its parts as they are now and says where it stands,
    /// saving nothing: built on the parts, suppressed with the web's feature, built again when it
    /// comes back; one weld by its identity; an unknown weld and an unknown key are refused.
    #[test]
    fn weld_status_says_where_each_weld_stands_and_saves_nothing() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([8.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        // z:5, not 4: a 4 mm leg's throat (2.83 mm) sits under EN 1993-1-8's 3 mm minimum and the
        // builder now says so in a notice; this test is about where a weld stands, and notices are
        // W83's business in weld_status_tells_a_built_welds_notices.
        let weld = json!({"weld_type":"fillet","size":{"z":5},"picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldStatuses>()).unwrap();
        let status = |s: &mut Session| {
            let before = s.doc.clone();
            let reply = s.execute("weld.status", &json!({})).unwrap();
            assert_eq!(s.doc, before, "nothing saved");
            assert!(conforms(&schema, &schema, &reply), "{reply}");
            reply
        };
        let reply = status(&mut s);
        assert_eq!(reply["welds"], json!([{"id":id,"number":"W1","status":"built"}]), "{reply}");
        let web_feature = s.doc.features[1].id;
        s.execute("timeline.suppress", &json!({"feature":web_feature,"suppressed":true})).unwrap();
        let reply = status(&mut s);
        let entry = &reply["welds"][0];
        assert_eq!(entry["status"], "suppressed", "{reply}");
        assert!(entry["why"].as_str().is_some_and(|why| why.contains("Web") && why.contains("suppressed")), "{reply}");
        s.execute("timeline.suppress", &json!({"feature":web_feature,"suppressed":false})).unwrap();
        assert_eq!(status(&mut s)["welds"][0]["status"], "built");
        let one = s.execute("weld.status", &json!({"id":id})).unwrap();
        assert_eq!(one["welds"].as_array().map(Vec::len), Some(1), "{one}");
        for bad in [json!({"id":id + 1000}), json!({"id":id,"typo":1})] {
            assert!(matches!(s.execute("weld.status", &bad), Err(crate::EngineError::BadParams { .. })), "{bad}");
        }
        // with the schema check off, a misspelt key is still refused, not read as every weld
        s.param_check = ParamCheck::Off;
        assert!(matches!(s.execute("weld.status", &json!({"idd":id})), Err(crate::EngineError::BadParams { .. })));
        assert_eq!(s.execute("weld.status", &json!({})).unwrap()["welds"].as_array().map(Vec::len), Some(1));
    }
    /// W83: a built weld's notices reach weld.status in the builder's words: a spot on two sheets
    /// 0.5 mm apart builds and says the sheet before the lower one ends 0.50 mm short of it.
    #[test]
    fn weld_status_tells_a_built_welds_notices() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":40,"width":40,"height":1.5,"corner":[-20,-20,0],"operation":"new","body_name":"Lower"})).unwrap();
        s.execute("solid.box", &json!({"length":40,"width":40,"height":1,"corner":[-20,-20,2],"operation":"new","body_name":"Upper"})).unwrap();
        let state = s.model.state();
        let top_at = |name: &str, z: f64| {
            state
                .body(name)
                .unwrap()
                .body
                .face_hits_by_ray([0.0, 0.0, 10.0], [0.0, 0.0, -1.0])
                .unwrap()
                .into_iter()
                .find(|h| (h.point[2] - z).abs() < 1e-6)
                .unwrap()
        };
        let (upper_top, lower_top) = (top_at("Upper", 3.0), top_at("Lower", 1.5));
        let weld = json!({"weld_type":"spot","size":{"d":5},"picks":{
            "point":[{"face":upper_top.point,"body":"Upper","index":upper_top.face}],
            "area":[{"face":lower_top.point,"body":"Lower","index":lower_top.face}]
        }});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldStatuses>()).unwrap();
        let reply = s.execute("weld.status", &json!({})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        let entry = &reply["welds"][0];
        assert_eq!(entry["status"], "built", "{reply}");
        let notices = entry["notices"].as_array().unwrap_or_else(|| panic!("no notices: {reply}"));
        assert!(notices.iter().any(|n| n.as_str().is_some_and(|t| t.contains("0.50 mm") && t.contains("off the sheet before it"))), "{reply}");
        assert_eq!(s.execute("weld.status", &json!({"id":id})).unwrap()["welds"][0]["notices"].as_array().map(Vec::len), Some(notices.len()));
    }
    /// #24180 W19: a built weld's notices the panel words come back as notes, a code and its
    /// numbers: a slot through the base under the web's foot (y from -5 to 5) splits the fillet
    /// into two stretches, 30 in all. The panel reads the same notice from the beads the
    /// evaluation laid, without building the weld again.
    #[test]
    fn weld_status_gives_a_built_weld_s_notes() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":16,"width":10,"height":10,"corner":[-8,-5,-1],"operation":"cut"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side = web.face_hits_by_ray([20.0, 15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([8.0, 15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldStatuses>()).unwrap();
        let reply = s.execute("weld.status", &json!({"id":id})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        let entry = &reply["welds"][0];
        assert_eq!(entry["status"], "built", "{reply}");
        let notes = entry["notes"].as_array().unwrap_or_else(|| panic!("{reply}"));
        let [note] = notes.as_slice() else { panic!("{reply}") };
        assert_eq!(note["code"], "stops_at_gap", "{reply}");
        assert_eq!((note["values"]["joint"].as_f64(), note["values"]["stretches"].as_f64()), (Some(1.0), Some(2.0)), "{reply}");
        assert!(note["values"]["length"].as_f64().is_some_and(|l| (l - 30.0).abs() < 1e-3), "{reply}");
        assert!(s.model.weld_notices(id).is_some_and(|n| n.iter().any(|n| n.told().is_some())), "the panel's read");
    }
    /// #24180 W19 item 2: a hole through the base under the fillet's leg (x from 5 to 9, y from 5
    /// to 13), not crossing the joint: the weld is built over it and its note names the part.
    #[test]
    fn weld_status_names_the_part_with_a_hole_under_the_toe() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":4,"width":8,"height":10,"corner":[5,5,-1],"operation":"cut"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side =
            web.face_hits_by_ray([20.0, -15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top = base.face_hits_by_ray([8.0, -15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":4},"face":"flat","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldStatuses>()).unwrap();
        let reply = s.execute("weld.status", &json!({"id":id})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        let entry = &reply["welds"][0];
        assert_eq!(entry["status"], "built", "{reply}");
        let notes = entry["notes"].as_array().unwrap_or_else(|| panic!("{reply}"));
        let [note] = notes.as_slice() else { panic!("{reply}") };
        assert_eq!(note["code"], "hole_under_toe", "{reply}");
        assert_eq!(note["words"]["part"], "Base", "{reply}");
        assert_eq!(note["values"]["joint"].as_f64(), Some(1.0), "{reply}");
    }
    /// #24180 W21: a concave fillet given by its legs (4.5, concave 0.5) builds the throat 2.68,
    /// under the legs' own 3.18: weld.status tells it, with the band's source, and builds it.
    #[test]
    fn weld_status_tells_a_concave_face_short_of_the_throat() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        s.execute("solid.box", &json!({"length":60,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
        s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
        let state = s.model.state();
        let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
        let side =
            web.face_hits_by_ray([20.0, -15.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
        let top =
            base.face_hits_by_ray([18.0, -15.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
        let weld = json!({"weld_type":"fillet","size":{"z":4.5,"h":0.5},"face":"concave","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}});
        let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldStatuses>()).unwrap();
        let reply = s.execute("weld.status", &json!({"id":id})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        let entry = &reply["welds"][0];
        assert_eq!(entry["status"], "built", "{reply}");
        let notes = entry["notes"].as_array().unwrap_or_else(|| panic!("{reply}"));
        let [note] = notes.as_slice() else { panic!("{reply}") };
        assert_eq!(note["code"], "concavity_past_standard", "{reply}");
        assert_eq!(note["values"]["joint"].as_f64(), Some(1.0), "{reply}");
        assert!(note["values"]["throat"].as_f64().is_some_and(|t| (t - (4.5 / 2.0_f64.sqrt() - 0.5)).abs() < 1e-6), "{reply}");
        assert!(note["values"]["size"].as_f64().is_some_and(|z| (z - 4.5 / 2.0_f64.sqrt()).abs() < 1e-6), "{reply}");
        assert!(note["words"]["source"].as_str().is_some_and(|w| w.contains("ISO 5817")), "{reply}");
    }
    /// T309: a weld's 3D symbol place is set, partly changed and put back by command, as one undo
    /// step each; hostile places and unknown welds are refused.
    #[test]
    fn weld_symbol_place() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let id = s.execute("weld.create", &json!({"weld_type":"fillet","picks":{"line":[{"point":[1,2,3]}]}})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.doc.welds[0].symbol_place, None, "a new weld's symbol sits at the default place");
        let schema = serde_json::to_value(output_schema_for::<WeldSymbolPlaced>()).unwrap();
        let reply = s.execute("weld.symbol.place", &json!({"id":id,"offset":[2,30,-4],"along":0.25})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        let place = s.doc.welds[0].symbol_place.unwrap();
        assert_eq!((place.offset, place.along), (Some([2.0, 30.0, -4.0]), Some(0.25)));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds[0].symbol_place, None, "one undo step");
        s.execute("edit.redo", &json!({})).unwrap();
        // Only what is given changes.
        s.execute("weld.symbol.place", &json!({"id":id,"along":0.75})).unwrap();
        assert_eq!(s.doc.welds[0].symbol_place.unwrap().offset, Some([2.0, 30.0, -4.0]));
        s.execute("weld.symbol.place", &json!({"id":id,"reset":true})).unwrap();
        assert_eq!(s.doc.welds[0].symbol_place, None, "the default place saves nothing");
        for bad in [json!({"id":id,"along":1.5}), json!({"id":id,"offset":[1e7,0,0]}), json!({"id":id + 1000,"along":0.5}), json!({"id":id,"spin":1})]
        {
            assert!(s.execute("weld.symbol.place", &bad).is_err(), "{bad}");
        }
    }
    /// W18: one weld's symbol is hidden and shown again on its own, one undo step each; asking for
    /// what is already so adds none; hidden ids save in the design's visibility list only while it
    /// is not empty; bad lists are refused.
    #[test]
    fn weld_symbol_visibility() {
        let mut s = Session { param_check: ParamCheck::Strict, ..Default::default() };
        let weld = |s: &mut Session| {
            s.execute("weld.create", &json!({"weld_type":"fillet","picks":{"line":[{"point":[1,2,3]}]}})).unwrap()["id"].as_u64().unwrap()
        };
        let (a, b) = (weld(&mut s), weld(&mut s));
        let shown = |s: &Session| s.doc.welds.iter().map(|w| !s.visibility.hidden_weld_symbols.contains(&w.id)).collect::<Vec<_>>();
        let saved = |s: &Session| crate::as_saved(&s.doc, &s.visibility, &s.dimension_values).to_json();
        assert_eq!(shown(&s), [true, true], "a new weld's symbol shows");
        let schema = serde_json::to_value(output_schema_for::<WeldSymbolVisibility>()).unwrap();
        let reply = s.execute("weld.symbol.visibility", &json!({"ids":[b],"visible":false})).unwrap();
        assert!(conforms(&schema, &schema, &reply), "{reply}");
        assert_eq!(reply["changed"], json!([b]));
        assert_eq!(shown(&s), [true, false], "only that weld's symbol hides");
        assert!(saved(&s).contains("hidden_weld_symbols"), "a hidden symbol is saved");
        let undo_depth = s.undo.len();
        let again = s.execute("weld.symbol.visibility", &json!({"ids":[b],"visible":false})).unwrap();
        assert_eq!(again["changed"], json!([]));
        assert_eq!(s.undo.len(), undo_depth, "nothing changed: no undo step");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(shown(&s), [true, true], "one undo step");
        s.execute("weld.symbol.visibility", &json!({"ids":[a, b],"visible":false})).unwrap();
        s.execute("weld.symbol.visibility", &json!({"ids":[a, b],"visible":true})).unwrap();
        assert_eq!(shown(&s), [true, true]);
        assert_eq!(s.visibility.hidden_weld_symbols, Vec::<u64>::new(), "showing both leaves the list empty");
        assert!(!saved(&s).contains("hidden_weld_symbols"), "a shown symbol saves nothing");
        // Show all (the browser's) shows a weld symbol hidden by its row's eye too (CodeRabbit on
        // #29397), counted among what it changed
        s.execute("weld.symbol.visibility", &json!({"ids":[b],"visible":false})).unwrap();
        let all = s.execute("browser.visibility", &json!({"folder":"all","visible":true})).unwrap();
        assert_eq!(shown(&s), [true, true], "{all}");
        assert_eq!(s.visibility.hidden_weld_symbols, Vec::<u64>::new());
        assert!(all["changed"].as_u64().is_some_and(|n| n >= 1), "{all}");
        for bad in [
            json!({"ids":[],"visible":true}),
            json!({"ids":[a, a],"visible":true}),
            json!({"ids":[b + 1000],"visible":true}),
            json!({"ids":[a]}),
            json!({"ids":[a],"visible":true,"spin":1}),
        ] {
            assert!(s.execute("weld.symbol.visibility", &bad).is_err(), "{bad}");
        }
    }
}
use super::types::{LengthExpr, NumberExpr, Point3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Save one weld graphic, without adding timeline features or bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldCreateParams {
    /// Type id: fillet, butt, edge, plug, spot, seam, stud, surfacing or tack.
    pub weld_type: String,
    /// Symbol convention: iso2553_2019_a (default), iso2553_2019_b or aws_a2_4_2020.
    pub symbol_standard: Option<String>,
    /// Butt groove: square, v (default), bevel, u, j, y, hy, x or k.
    pub groove: Option<String>,
    /// Butt penetration: full (default, no s) or partial (requires s).
    pub penetration: Option<String>,
    /// Butt root: as_welded (default), melt_through, backing_run, backing_permanent (backing strip
    /// left in place, ISO 2553 M) or backing_removable (taken off after welding, MR).
    pub root: Option<String>,
    /// Tack placement: pitch (default), count or points. Size n is a positive integer.
    pub tack_mode: Option<String>,
    /// Optional root gap in mm (zero is allowed).
    pub root_gap: Option<LengthExpr>,
    /// Add a fillet to the butt weld. Default: false.
    pub add_fillet: Option<bool>,
    /// Pick groups: line, groove, point, hole, ring, area or backing (the face of a butt weld's
    /// backing strip, with a backing root). Default: empty.
    #[serde(default)]
    pub picks: Option<BTreeMap<String, Vec<WeldPickParams>>>,
    /// Type-specific positive sizes: a,z,z1,z2,h,h2,s,d,w,t,l,e (length expressions), n (unitless positive integer).
    /// h2: a fillet's second half's face height, with different_halves.
    #[serde(default)]
    pub size: Option<BTreeMap<String, LengthExpr>>,
    /// Face: flat, convex or concave. Default: flat for butt/plug, convex otherwise.
    #[serde(default)]
    pub face: Option<String>,
    /// A fillet's second half's face, with different_halves: flat, convex or concave. Default: face.
    #[serde(default)]
    pub face2: Option<String>,
    /// size by leg. Default: false.
    #[serde(default)]
    pub size_by_leg: Option<bool>,
    /// blend toes. Default: false.
    #[serde(default)]
    pub blend_toes: Option<bool>,
    /// sheet picked. Default: false.
    #[serde(default)]
    pub sheet_picked: Option<bool>,
    /// tangent chain. Default: false.
    #[serde(default)]
    pub tangent_chain: Option<bool>,
    /// Optional intermittent elements: count, length_mm and pitch_mm.
    #[serde(default)]
    pub spans: Option<WeldSpansParams>,
    /// both sides. Default: false.
    #[serde(default)]
    pub both_sides: Option<bool>,
    /// staggered. Default: false.
    #[serde(default)]
    pub staggered: Option<bool>,
    /// sharp mitre. Default: false.
    #[serde(default)]
    pub sharp_mitre: Option<bool>,
    /// wrap corners (an edge weld's cap round its path's corners, not following the material).
    /// Default: false.
    #[serde(default)]
    pub wrap_corners: Option<bool>,
    /// merge crossing. Default: true.
    #[serde(default)]
    pub merge_crossing: Option<bool>,
    /// Each half of a fillet's face set on its own (face2, size h2). Default: false.
    #[serde(default)]
    pub different_halves: Option<bool>,
    /// field weld. Default: false.
    #[serde(default)]
    pub field_weld: Option<bool>,
    /// all around. Default: false.
    #[serde(default)]
    pub all_around: Option<bool>,
    /// passes shown. Default: false.
    #[serde(default)]
    pub passes_shown: Option<bool>,
    /// penetration shown. Default: false.
    #[serde(default)]
    pub penetration_shown: Option<bool>,
    /// Semantic side: arrow (default) or other.
    #[serde(default)]
    pub side: Option<String>,
    /// End treatment: square (default), tapered or rounded.
    #[serde(default)]
    pub ends: Option<String>,
    /// Optional ISO 4063 process: 1-3 digits ("135", group "13"), an optional variant ("131-D"), several joined by + for a hybrid ("522+15").
    #[serde(default)]
    pub process: Option<String>,
    /// ISO 6947 main welding position: PA, PB, PC, PD, PE, PF, PG, PH, PJ or PK.
    #[serde(default)]
    pub position: Option<String>,
    /// Quality level: ISO 5817, ISO 10042, ISO 13919-1 or ISO 13919-2, then -B, -C or -D, e.g. "ISO 5817-C".
    #[serde(default)]
    pub quality: Option<String>,
    /// Welding procedure specification reference, one line of at most 64 bytes.
    #[serde(default)]
    pub wps: Option<String>,
    /// Non-destructive testing: methods VT, PT, MT, UT, RT with their extent in per cent, and a note.
    #[serde(default)]
    pub ndt: Option<WeldNdtParams>,
    /// Free text for the symbol's tail, one line of at most 256 bytes.
    #[serde(default)]
    pub tail_text: Option<String>,
    /// Filler metal designation, one line of at most 128 bytes.
    #[serde(default)]
    pub filler: Option<String>,
    /// Pre-heat, post-weld heat treatment and low hydrogen, as the WPS or drawing gives them.
    #[serde(default)]
    pub treatment: Option<WeldTreatmentParams>,
    /// Spot appearance: marks, ball, marks_ball, marks_pin, pin or dent.
    #[serde(default)]
    pub spot_look: Option<String>,
    /// A seam weld's nugget depth: the fraction, over 0 and under 1, of each sheet it reaches
    /// into. Omitted: half. Drawn when spot_look is ball (the nugget alone) or marks_ball.
    #[serde(default)]
    pub nugget_depth: Option<f64>,
    /// Reference plane: sketch.
    #[serde(default)]
    pub reference_plane: Option<String>,
    /// Material density in kg/m³, as a number or unitless expression. Omitted: no mass.
    #[serde(default)]
    pub density: Option<NumberExpr>,
    /// Optional overlap (mm); omitted follows h.
    #[serde(default)]
    pub overlap: Option<LengthExpr>,
    /// Welding symbol built from the settings; validated using the geometry record's rules.
    #[serde(default)]
    #[schemars(with = "Option<SymbolSchema>")]
    pub symbol: Option<solidcraft_feature_weld::symbol_drawing::Weld>,
}

/// Non-destructive testing of one weld.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldNdtParams {
    /// Method (VT, PT, MT, UT, RT) -> extent in per cent of the weld, above 0 and at most 100.
    #[serde(default)]
    pub methods: BTreeMap<String, f64>,
    /// One plain line of at most 256 bytes.
    #[serde(default)]
    pub note: Option<String>,
}

/// A weld's treatment; at least one field set.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldTreatmentParams {
    /// Pre-heat, one plain line of at most 64 bytes, e.g. "min 100 °C".
    #[serde(default)]
    pub preheat: Option<String>,
    /// Post-weld heat treatment, one plain line of at most 128 bytes.
    #[serde(default)]
    pub pwht: Option<String>,
    /// Low-hydrogen consumables and practice required.
    #[serde(default)]
    pub low_hydrogen: bool,
}

/// Intermittent elements; dimensions accept length expressions in mm.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldSpansParams {
    pub count: u32,
    pub length_mm: LengthExpr,
    pub pitch_mm: LengthExpr,
}

/// A fixed point, or an edge/face with a body name and exact topology index.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPickParams {
    /// Fixed point in mm; cannot have body/index or edge/face.
    #[serde(default)]
    pub point: Option<Point3>,
    /// Point on the edge in mm; requires body and index.
    #[serde(default)]
    pub edge: Option<Point3>,
    /// Point on the face in mm; requires body and index.
    #[serde(default)]
    pub face: Option<Point3>,
    /// Model body name for an edge or face. A body/index pair alone means a face in groove/area/backing groups, otherwise an edge.
    #[serde(default)]
    pub body: Option<String>,
    /// Zero-based exact edge/face index.
    #[serde(default)]
    pub index: Option<usize>,
    /// On a spot weld's fixed point: the id it has in the system it came from, kept with the point.
    #[serde(default)]
    pub source: Option<WeldPickSource>,
}

/// Where a spot weld's point came from. The id is used once in its system, and once among the
/// points with no system; a weld that repeats one is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPickSource {
    /// The point's id there: 1 to 256 bytes of text.
    pub id: String,
    /// The originating program or data set, as the user names it; never a file's path.
    #[serde(default)]
    pub system: Option<String>,
}

/// Optional manufacturing symbol, independent of bead geometry.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolSchema {
    pub arrow_side: Option<SymbolSide>,
    pub other_side: Option<SymbolSide>,
    pub all_round: bool,
    pub field: bool,
    pub tail: Option<String>,
}
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolSide {
    pub kind: SymbolKind,
    pub size: Option<SymbolSize>,
    pub length_mm: Option<f64>,
    pub intermittent: Option<Intermittent>,
    pub contour: Option<Contour>,
}
#[derive(JsonSchema)]
#[schemars(rename_all = "snake_case")]
pub enum SymbolKind {
    Fillet,
    SquareButt,
    SingleVButt,
}
#[derive(JsonSchema)]
#[schemars(tag = "kind", content = "mm", rename_all = "snake_case", deny_unknown_fields)]
pub enum SymbolSize {
    Leg(f64),
    Throat(f64),
    DeepPenetrationThroat { total_mm: f64, nominal_mm: f64 },
    ButtPenetration(f64),
}
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct Intermittent {
    pub count: Option<u16>,
    pub pitch_mm: f64,
}
#[derive(JsonSchema)]
#[schemars(rename_all = "snake_case")]
pub enum Contour {
    Flush,
    Convex,
    Concave,
}

/// Identity assigned to the new weld graphic.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldCreated {
    /// Shared document identity.
    pub id: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Remove one saved weld graphic.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldDeleteParams {
    /// Weld identity returned by weld.create.
    pub id: u64,
}
/// Identity of the removed graphic.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldDeleted {
    pub deleted: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Set, clear or read the design's weld symbol standard (#24180 W42).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldDesignStandardParams {
    /// iso2553_2019_a, iso2553_2019_b or aws_a2_4_2020: the standard to set.
    #[serde(default)]
    pub standard: Option<String>,
    /// True: remove the design's standard. Without standard or clear it is only read.
    #[serde(default)]
    pub clear: Option<bool>,
}
/// The design's weld symbol standard after the command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldDesignStandard {
    /// The standard, or null when the design has none.
    pub standard: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Set, clear or read the design's weld sequence (#24180 W55).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldSequenceParams {
    /// Weld identities (from weld.create), each once, first made first. Welds left out have no
    /// place in the sequence; an empty list removes it.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub order: Option<Vec<u64>>,
    /// True: remove the sequence. Without order or clear it is only read.
    #[serde(default)]
    pub clear: Option<bool>,
}
/// The design's weld sequence after the command, in order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSequence {
    pub sequence: Vec<WeldSequenceStep>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// One weld's place in the sequence.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSequenceStep {
    /// 1 for the weld made first.
    pub step: u32,
    /// Weld identity.
    pub id: u64,
    /// What the weld is shown as: its label, else W<number>.
    pub weld: String,
}
/// Edit the manufacturing data of several welds at once (#24180 W65).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldEditParams {
    /// The welds, by the identities weld.create returned, each once; 1 to 1000.
    #[schemars(length(min = 1, max = 1000))]
    pub ids: Vec<u64>,
    /// Fields to set, each as weld.create takes it: process, position, quality, wps, filler,
    /// tail_text, ndt. A null removes the field.
    #[serde(default)]
    pub set: Option<serde_json::Map<String, serde_json::Value>>,
    /// Names of those fields to remove.
    #[serde(default)]
    #[schemars(length(max = 7))]
    pub clear: Vec<String>,
}
/// The welds edited.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldEdited {
    pub edited: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Set, clear or read the design's execution class to EN 1090-2 (#24180 W43).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldExecutionClassParams {
    /// EXC1, EXC2, EXC3 or EXC4: the class to set.
    #[serde(default)]
    pub class: Option<String>,
    /// True: remove the class. Without class or clear the class is only read.
    #[serde(default)]
    pub clear: Option<bool>,
}
/// The design's execution class after the command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldExecutionClass {
    /// EXC1 to EXC4, or null when the design has none.
    pub execution_class: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Measure a fillet weld's size up to a picked edge, face or vertex, once: nothing is saved.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldSizeUpToParams {
    /// The weld as weld.create takes it; its line picks name the joint. Its sizes and symbol are
    /// not read.
    pub weld: WeldToMeasure,
    /// The size measured: z, a, z1 or z2 (fillet welds).
    pub size: String,
    /// The edge, face or fixed point (a vertex) the size goes up to.
    pub target: WeldPickParams,
}
/// weld.create's parameters read for a measure: `size` and `symbol` are dropped before they are
/// checked, so a size half typed in the panel never stops the measure that replaces it.
#[derive(Debug)]
pub struct WeldToMeasure(pub WeldCreateParams);
/// weld.create's schema, its `size` and `symbol` taking any value: they are not read.
impl JsonSchema for WeldToMeasure {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "WeldToMeasure".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut schema = WeldCreateParams::json_schema(generator);
        if let Some(properties) = schema.as_object_mut().and_then(|o| o.get_mut("properties")).and_then(serde_json::Value::as_object_mut) {
            for key in ["size", "symbol"] {
                properties.insert(key.into(), serde_json::json!({"description": "Any value: not read when the size is measured."}));
            }
        }
        schema
    }
}
impl<'de> Deserialize<'de> for WeldToMeasure {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut weld = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
        weld.remove("size");
        weld.remove("symbol");
        WeldCreateParams::deserialize(serde_json::Value::Object(weld)).map(Self).map_err(serde::de::Error::custom)
    }
}
/// The size measured, for the size field.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSizeMeasured {
    /// The size in mm.
    pub value_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Move a weld's symbol in the 3D view: where its arrow lands along the weld's run and where the
/// symbol sits from it. What is left out stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldSymbolPlaceParams {
    /// Weld identity returned by weld.create.
    pub id: u64,
    /// The symbol's elbow from the arrow, mm, in the weld's own frame: along its run, toward the
    /// side the leader comes from, across both; it moves and turns with the parts.
    pub offset: Option<[f64; 3]>,
    /// Where the arrow lands, as a part of the run's length from its start, 0 to 1.
    pub along: Option<f64>,
    /// True: back to the default place (the arrow mid-run, the symbol beside it) before applying
    /// `offset` and `along`.
    pub reset: Option<bool>,
}
/// Where the symbol now sits; a field left out is at its default.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSymbolPlaced {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Show or hide welds' symbols in the 3D view, each on its own (#24180, W18).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldSymbolVisibilityParams {
    /// Weld identities returned by weld.create: 1 to 10000, each once.
    pub ids: Vec<u64>,
    /// True shows their symbols, false hides them.
    pub visible: bool,
}
/// The welds whose symbol changed; one already as asked is left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldSymbolVisibility {
    pub changed: Vec<u64>,
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Where the design's welds stand with their parts as they are now: each found again by its picks'
/// names and built there. Read only: nothing is saved.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldStatusParams {
    /// One weld, by the identity weld.create returned; left out: every weld.
    pub id: Option<u64>,
}
/// Each weld's status, in the design's order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldStatuses {
    pub welds: Vec<WeldStatusEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// One weld's status.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldStatusEntry {
    /// Weld identity.
    pub id: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
    pub status: WeldStatusKind,
    /// Why, in the builder's words: for every status but built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Built: what the weld's builder had to say about it, in the builder's words (a gap bridged,
    /// a leg cut short), empty when it had nothing to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
    /// no_longer_fits: the size that fits, its name among the weld's sizes (d, w, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// no_longer_fits: that size's value, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fits_mm: Option<f64>,
    /// ambiguous: the part whose face was split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// ambiguous: the pieces it was split into (that part's face indices), offered to pick from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<usize>,
    /// built: what the user is told of it (stops_at_gap: the bead stops at a gap in joint `joint`,
    /// a hole, cope or notch, and is built in `stretches` stretches, `length` mm in all;
    /// hole_under_toe: a hole lies under a toe of joint `joint`'s bead in the part `part`, and the
    /// bead is built over it; concavity_past_standard: the concave face takes joint `joint`'s
    /// throat to `throat` mm, under `size` mm, the throat of its legs, outside `source`;
    /// stops_past_fillet_angle: round a tube on a tube joint `joint`'s bead stops where the faces
    /// open past `degrees`, per `source`, and a groove weld is needed beyond;
    /// stops_where_leg_leaves_face: round a tube on a tube joint `joint`'s bead stops where a leg
    /// runs off its face, the faces meeting at `degrees`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<WeldStatusNote>,
    /// For every status but built: true when its bead on show is its last good shape (drawn in the theme's error colour),
    /// kept from when it last built in this session; left out when it shows none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub last_good_shape: bool,
}
/// A note on a built weld: its code, the numbers its words take, and its words, by name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldStatusNote {
    pub code: String,
    pub values: std::collections::BTreeMap<String, f64>,
    /// Words the note names (hole_under_toe: `part`, the part the hole is in;
    /// concavity_past_standard: `source`, the standard's rows).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub words: std::collections::BTreeMap<String, String>,
}
/// Built: where its picks' names are now. no_longer_fits: its picks are found but a size no longer
/// fits. lost: a part, face or edge it was picked on is gone. ambiguous: a face it was picked on is
/// split into pieces. failed: its picks are found but it does not build there. suppressed: a part,
/// face or edge it was picked on is made by a suppressed or rolled back feature. weld.status only
/// reports this: it builds each weld on a copy of the design and keeps no shape.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WeldStatusKind {
    Built,
    NoLongerFits,
    Lost,
    Ambiguous,
    Failed,
    Suppressed,
}
/// The file a weld export writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldExportFormat {
    Csv,
    Json,
}
/// The design's saved welds as a list for quality assurance: what each weld's record holds, nothing
/// measured, built or worked out beyond the sums the list names. Read only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldExportParams {
    /// csv or json; left out: by the path's ending, else json.
    pub format: Option<WeldExportFormat>,
    /// The file to write; left out: the text comes back in the reply.
    pub path: Option<String>,
    /// csv only: start the file with a UTF-8 byte order mark, which Excel needs to read it as UTF-8.
    #[serde(default)]
    pub bom: bool,
    /// Only these welds, by the identity weld.create returned. One that does not exist is refused.
    pub ids: Option<Vec<u64>>,
    /// Only these welds, by their numbers (3 for W3). One that does not exist is refused.
    pub numbers: Option<Vec<u32>>,
    /// Only welds whose process is one of these ISO 4063 texts, exactly as saved (135, 131-D).
    pub process: Option<Vec<String>>,
    /// Only welds of these types (fillet, butt, edge, plug, spot, seam, stud, surfacing, tack).
    pub weld_type: Option<Vec<String>>,
    /// Fill each weld's `status` and `status_reason` as weld.status gives them: each weld is found
    /// again on its parts as they are now and built on a copy of the design, which takes longer.
    /// Left out: those columns stay empty and nothing is built.
    #[serde(default)]
    pub with_status: bool,
    /// Only welds whose weld.status is one of these (built, no_longer_fits, lost, ambiguous,
    /// failed, suppressed); fills the status columns as `with_status` does.
    pub statuses: Option<Vec<WeldStatusKind>>,
}
/// What a weld export wrote.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldExported {
    pub format: WeldExportFormat,
    /// How many welds the list holds.
    pub welds: usize,
    /// How many rows the csv holds beside its header: one for each side of each weld.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<usize>,
    /// The file written, when a path was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The list's text, when no path was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
